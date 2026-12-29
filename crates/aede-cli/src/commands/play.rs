//! Terminal playback through the decoder, DSP and local audio output.

use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use aede_core::model::{Catalog, Id, TitleMatch};
use aede_core::playback::Repeat;
use aede_core::playback::gain_plan::{self, GainPlan, ReadyNormalization};
use aede_core::playback::normalization::Mode as NormalizationMode;
use aede_core::store;
use aede_core::store_lock::StoreLock;
use aede_core::user::{self, EntityRef, LOCAL_USER, Play};
use aede_core::{clock, model::EntityKind, query, tags};
use aede_dsp::{OutputMeter, OutputMeterError, ToneControls, gain_with_headroom_db};

use super::{Res, data_dir};
use crate::args::{Args, DsdOutput, PlaybackPolicy, PlaybackShuffle};

#[path = "play_visualizer.rs"]
mod visualizer;
use visualizer::TerminalVisualizer;

#[path = "play_lyrics.rs"]
mod lyrics;

#[path = "play_timeline.rs"]
mod timeline;

#[path = "play_controls.rs"]
mod controls;
use controls::{Action, Controls, WaitResult};

#[path = "play_output.rs"]
mod output;
use output::LocalOutput;

#[path = "play_session.rs"]
mod session;

#[cfg(any(
    any(
        target_os = "macos",
        target_os = "windows",
        all(target_os = "linux", any(target_env = "gnu", feature = "dop-alsa"))
    ),
    test
))]
#[path = "play_dop.rs"]
mod dop;

#[path = "play_order.rs"]
mod order;
use order::PlaybackOrder;

pub fn play(args: &Args) -> Res {
    if args.lists_playback_devices()? {
        return output::list_devices();
    }
    let policy = args.playback_policy()?;
    let ramp_ms = args.ramp_ms()?;
    let dsd_rate = args.dsd_pcm_rate()?;
    let decoding = aede_audio::decode::DecodeOptions {
        assume_alac_layout: args.assume_alac_layout()?,
    };
    let options = args.playback_options()?;
    let dsd_output = args.dsd_output()?;
    if dsd_output == DsdOutput::Dop {
        match std::env::var("AEDE_AUDIO_BACKEND") {
            Ok(value) if value == "native" => {}
            Err(std::env::VarError::NotPresent) => {}
            _ => {
                return Err(
                    "DoP requires a native exclusive backend; AEDE_AUDIO_BACKEND must be unset or native"
                        .into(),
                );
            }
        }
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        all(target_os = "linux", any(target_env = "gnu", feature = "dop-alsa"))
    )))]
    if dsd_output == DsdOutput::Dop {
        return Err(
            "DoP output needs CoreAudio, WASAPI or the dop-alsa build feature with libasound"
                .into(),
        );
    }
    if options.lyrics && !crate::ui::is_interactive() {
        return Err(
            "play --lyrics requires terminal output; use track --lyrics for a static listing"
                .into(),
        );
    }
    let mut profile = args
        .playback_value("dsp-profile")?
        .map(|path| aede_audio::playback::PlaybackProfile::load(std::path::Path::new(path)))
        .transpose()?;
    if let Some(id) = args.playback_value("dsp-preset")? {
        profile = Some(aede_audio::playback::PresetStore::shared()?.profile(id)?);
    }
    let requested_normalization = if let Some(profile) = &profile {
        Some(match profile.normalize {
            aede_audio::playback::Normalization::Off => NormalizationMode::Off,
            aede_audio::playback::Normalization::Track => NormalizationMode::Track,
            aede_audio::playback::Normalization::Album => NormalizationMode::Album,
        })
    } else {
        normalization_request(args, policy)?
    };
    let tone = if let Some(profile) = &profile {
        profile.tone()?
    } else {
        tone_controls(args)?
    };
    let mut output = if dsd_output == DsdOutput::Dop {
        None
    } else {
        Some(LocalOutput::new(output::NativeSelection {
            render: Box::new(profile.as_ref().map_or_else(Default::default, |p| p.render)),
            device: args.playback_device()?.map(str::to_owned),
            ramp_ms,
            strict: policy == PlaybackPolicy::BitPerfect,
            without_effects: policy == PlaybackPolicy::WithoutEffects,
        })?)
    };
    let raw = args.positionals.join(" ");
    if raw.trim().is_empty() {
        return Err(
            "give a file, folder, M3U, collection, artist, album or title: aede play <selection>"
                .into(),
        );
    }
    let catalog = store::load(&store::catalog_path(&data_dir(args)))?;
    let selection = resolve(&raw, catalog.as_ref(), Some(args))?;
    if selection.image_members.iter().any(Option::is_some)
        && (dsd_output == DsdOutput::Dop || policy == PlaybackPolicy::BitPerfect)
    {
        return Err("data-image members currently require ordinary native PCM playback".into());
    }
    let album_dsp = if policy == PlaybackPolicy::Dsp {
        if let Some(catalog) = &catalog {
            let data = super::user_data(args, catalog)?;
            user::AlbumDspBindings::new(&data, LOCAL_USER).track_sources(catalog)
        } else {
            Default::default()
        }
    } else {
        Default::default()
    };
    let normalization_mode = selection.normalization_mode(requested_normalization);
    let paths = selection.paths;
    let mut order = PlaybackOrder::new_sources(
        &paths,
        &selection.selections,
        &selection.image_members,
        catalog.as_ref(),
        &options,
    )?;
    let mut normalization = ReadyNormalization::new(
        &paths,
        selection.is_album,
        catalog.as_ref(),
        &data_dir(args),
        normalization_mode,
    )?
    .with_selections(&selection.selections)?
    .with_image_members(&selection.image_members)?
    .with_decode_options(decoding)?
    .with_dsd_rate(dsd_rate)?;
    let controls = Controls::start()?;
    if controls.is_some() {
        println!(
            "Controls: Space pause/resume · n/→ next · p/← previous · [/] seek 10s · r repeat · z shuffle · q/Ctrl-C stop"
        );
    }
    println!("Playback policy: {}", policy.as_str());
    // Repeat may run indefinitely. Slow storage must back-pressure the producer
    // rather than accumulate an unbounded number of private listening events.
    let (history_send, history_receive) = mpsc::sync_channel::<PlaybackRecord>(64);
    let history_args = args.clone();
    let history_worker = std::thread::spawn(move || -> Result<(), String> {
        for item in history_receive {
            match item {
                PlaybackRecord::History(item) => record_play_selected(
                    &history_args,
                    &item.path,
                    item.selection,
                    item.started,
                    item.played_ms,
                    item.completed,
                )
                .map_err(|error| error.to_string())?,
                PlaybackRecord::Loudness(update) => {
                    if let Err(error) = update.save(&data_dir(&history_args)) {
                        eprintln!("Warning: could not cache playback loudness: {error}");
                    }
                }
            }
        }
        Ok(())
    });
    let playback_result = if let Some(output) = output.as_mut() {
        session::play_selection(
            &paths,
            catalog.as_ref(),
            &mut normalization,
            controls.as_ref(),
            output,
            &history_send,
            session::SelectionSettings {
                album_dsp,
                profile,
                normalization_mode,
                tone,
                order: &mut order,
                options,
            },
        )
    } else {
        #[cfg(any(
            target_os = "macos",
            target_os = "windows",
            all(target_os = "linux", any(target_env = "gnu", feature = "dop-alsa"))
        ))]
        {
            dop::play_selection(
                &paths,
                &selection.selections,
                catalog.as_ref(),
                controls.as_ref(),
                &history_send,
                &mut order,
                options,
                args.playback_device()?
                    .ok_or("DoP requires a selected DAC")?,
            )
        }
        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            all(target_os = "linux", any(target_env = "gnu", feature = "dop-alsa"))
        )))]
        {
            Err(
                "DoP output needs CoreAudio, WASAPI or the dop-alsa build feature with libasound"
                    .into(),
            )
        }
    };
    drop(history_send);
    let history_result = history_worker
        .join()
        .unwrap_or_else(|_| Err("listening history worker panicked".into()))
        .map_err(Into::into);
    finish_playback(playback_result, history_result)
}

fn finish_playback<T>(
    playback: Result<T, Box<dyn Error>>,
    history: Res,
) -> Result<T, Box<dyn Error>> {
    match (playback, history) {
        (Err(playback), Err(history)) => {
            Err(format!("{playback}\nListening history failed ({history})").into())
        }
        (playback, history) => playback.and_then(|value| history.map(|()| value)),
    }
}

fn normalization_mode(args: &Args) -> Result<Option<NormalizationMode>, Box<dyn Error>> {
    Ok(args.playback_normalization()?)
}

fn normalization_request(
    args: &Args,
    policy: PlaybackPolicy,
) -> Result<Option<NormalizationMode>, Box<dyn Error>> {
    let requested = normalization_mode(args)?;
    Ok(if policy == PlaybackPolicy::Dsp {
        requested
    } else {
        Some(NormalizationMode::Off)
    })
}

fn tone_controls(args: &Args) -> Result<ToneControls, Box<dyn Error>> {
    Ok(args.playback_tone()?)
}

#[derive(Debug, Default)]
struct CatalogPaths {
    image_members: Vec<Option<aede_core::data_image::Entry>>,
    paths: Vec<PathBuf>,
    selections: Vec<Option<aede_core::sacd::Selection>>,
}
impl From<Vec<PathBuf>> for CatalogPaths {
    fn from(paths: Vec<PathBuf>) -> Self {
        Self {
            image_members: vec![None; paths.len()],
            selections: vec![None; paths.len()],
            paths,
        }
    }
}
impl std::ops::Deref for CatalogPaths {
    type Target = [PathBuf];
    fn deref(&self) -> &[PathBuf] {
        &self.paths
    }
}
impl PartialEq<Vec<PathBuf>> for CatalogPaths {
    fn eq(&self, other: &Vec<PathBuf>) -> bool {
        self.paths == *other
    }
}
impl CatalogPaths {
    fn push(&mut self, catalog: &Catalog, track: &aede_core::model::Track) -> Res {
        let file = catalog
            .file(track.file_id)
            .ok_or("selected track has no audio file")?;
        let entry = catalog.image_entry(track);
        if track.image_member.is_some() && entry.is_none() {
            return Err(
                "selected audio member is missing from the catalog; rescan the source".into(),
            );
        }
        let member = entry
            .map(aede_core::data_image::Entry::for_playback)
            .transpose()?;
        self.paths.push(PathBuf::from(&file.path));
        self.selections.push(track.sacd);
        self.image_members.push(member);
        Ok(())
    }
}

struct PlaybackSelection {
    image_members: Vec<Option<aede_core::data_image::Entry>>,
    paths: Vec<PathBuf>,
    selections: Vec<Option<aede_core::sacd::Selection>>,
    is_album: bool,
}

impl PlaybackSelection {
    fn mixed(paths: impl Into<CatalogPaths>) -> Self {
        let sources = paths.into();
        Self {
            image_members: sources.image_members,
            paths: sources.paths,
            selections: sources.selections,
            is_album: false,
        }
    }

    fn album(paths: impl Into<CatalogPaths>) -> Self {
        let sources = paths.into();
        Self {
            image_members: sources.image_members,
            paths: sources.paths,
            selections: sources.selections,
            is_album: true,
        }
    }

    fn normalization_mode(&self, requested: Option<NormalizationMode>) -> NormalizationMode {
        requested.unwrap_or(if self.is_album {
            NormalizationMode::Album
        } else {
            NormalizationMode::Track
        })
    }
}

struct HistoryItem {
    path: PathBuf,
    selection: Option<aede_core::sacd::Selection>,
    started: u64,
    played_ms: u64,
    completed: bool,
}

enum PlaybackRecord {
    History(HistoryItem),
    Loudness(gain_plan::LoudnessUpdate),
}

struct PlaybackSettings {
    normalization_mode: NormalizationMode,
    selected_gain: Option<GainPlan>,
    tone: ToneControls,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PlaybackEnd {
    Natural,
    Stop,
    Next,
    Previous,
    SeekRelative(i64),
}

struct PlaybackClock {
    started: Instant,
    paused_since: Option<Instant>,
    paused_duration: Duration,
    repeat: Repeat,
    shuffle: PlaybackShuffle,
    shuffle_revision: u64,
    smart_available: bool,
    lyrics: Option<lyrics::PlaybackLyrics>,
    timeline: Option<timeline::PlaybackTimeline>,
    visualizer: Option<TerminalVisualizer>,
}

impl PlaybackClock {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            paused_since: None,
            paused_duration: Duration::ZERO,
            repeat: Repeat::Off,
            shuffle: PlaybackShuffle::Off,
            shuffle_revision: 0,
            smart_available: false,
            lyrics: None,
            timeline: None,
            visualizer: None,
        }
    }

    fn reset_elapsed(&mut self) {
        self.started = Instant::now();
        if self.paused_since.is_some() {
            self.paused_since = Some(self.started);
        }
        self.paused_duration = Duration::ZERO;
    }

    fn active_elapsed(&self) -> Duration {
        let now = self.paused_since.unwrap_or_else(Instant::now);
        now.duration_since(self.started)
            .saturating_sub(self.paused_duration)
    }

    fn active_ms(&self) -> u64 {
        u64::try_from(self.active_elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn clear_visualizer(&mut self) {
        if let Some(visualizer) = &mut self.visualizer {
            visualizer.clear();
        }
    }

    fn observe_visualizer(&mut self, samples: &[f64], first_byte: usize, end_byte: usize) {
        let submitted_frames = self
            .timeline
            .as_ref()
            .map_or(0, timeline::PlaybackTimeline::submitted_frames);
        if let Some(visualizer) = &mut self.visualizer {
            let channels = visualizer.channels();
            let first = first_byte / (channels * 8) * channels;
            let end = end_byte / (channels * 8) * channels;
            if end > first
                && let Err(error) = visualizer.observe(&samples[first..end], submitted_frames)
            {
                visualizer.disable();
                eprintln!("visualizer stopped: {error}");
            }
        }
    }

    fn render_display(&mut self, output: &impl PlaybackOutput) -> Res {
        let active_ms = self.active_ms();
        let position = self
            .timeline
            .as_mut()
            .and_then(|timeline| timeline.position(output.consumed_frames(), active_ms));
        if let Some(lyrics) = &mut self.lyrics {
            lyrics.render(position, || {
                if let Some(visualizer) = &mut self.visualizer {
                    visualizer.clear();
                }
            })?;
        }
        if let Some(visualizer) = &mut self.visualizer
            && let Err(error) = visualizer.render(position, self.paused_since.is_some())
        {
            visualizer.disable();
            eprintln!("visualizer stopped: {error}");
        }
        Ok(())
    }

    fn cycle_repeat(&mut self) {
        self.clear_visualizer();
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::One,
            Repeat::One => Repeat::All,
            Repeat::All => Repeat::Off,
        };
        println!(
            "Repeat: {}",
            match self.repeat {
                Repeat::Off => "off",
                Repeat::One => "one",
                Repeat::All => "all",
            }
        );
    }

    fn cycle_shuffle(&mut self) {
        self.clear_visualizer();
        self.shuffle = match self.shuffle {
            PlaybackShuffle::Off => PlaybackShuffle::Random,
            PlaybackShuffle::Random if self.smart_available => PlaybackShuffle::Smart,
            PlaybackShuffle::Random => {
                eprintln!("Smart shuffle unavailable without a scanned catalog");
                PlaybackShuffle::Off
            }
            PlaybackShuffle::Smart => PlaybackShuffle::Off,
        };
        self.shuffle_revision = self.shuffle_revision.wrapping_add(1);
        println!(
            "Shuffle: {} (future entries)",
            match self.shuffle {
                PlaybackShuffle::Off => "off",
                PlaybackShuffle::Random => "random",
                PlaybackShuffle::Smart => "smart",
            }
        );
    }

    fn toggle_pause(&mut self, output: &impl PlaybackOutput) -> Res {
        if let Some(paused_since) = self.paused_since {
            output.resume()?;
            self.paused_duration += paused_since.elapsed();
            self.paused_since = None;
        } else {
            match output.pause() {
                Ok(()) => self.paused_since = Some(Instant::now()),
                Err(error)
                    if error
                        .downcast_ref::<io::Error>()
                        .is_some_and(|error| error.kind() == io::ErrorKind::Unsupported) =>
                {
                    self.clear_visualizer();
                    eprintln!("{error}");
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn control_action(
    controls: Option<&Controls>,
    output: &mut impl PlaybackOutput,
    clock: &mut PlaybackClock,
) -> Result<Option<PlaybackEnd>, Box<dyn Error>> {
    clock.render_display(output)?;
    let Some(controls) = controls else {
        return Ok(None);
    };
    loop {
        let action = if clock.paused_since.is_some() {
            wait_for_pause_action(output, || controls.wait_for(Duration::from_millis(25)))?
        } else {
            controls.poll()?
        };
        match action {
            Some(Action::Pause) => clock.toggle_pause(output)?,
            Some(Action::Stop) => return Ok(Some(PlaybackEnd::Stop)),
            Some(Action::Next) => return Ok(Some(PlaybackEnd::Next)),
            Some(Action::Previous) => return Ok(Some(PlaybackEnd::Previous)),
            Some(Action::SeekRelative(delta)) => return Ok(Some(PlaybackEnd::SeekRelative(delta))),
            Some(Action::CycleRepeat) => clock.cycle_repeat(),
            Some(Action::CycleShuffle) => clock.cycle_shuffle(),
            None if clock.paused_since.is_some() => clock.toggle_pause(output)?,
            None => return Ok(None),
        }
        clock.render_display(output)?;
    }
}

fn wait_for_pause_action(
    output: &mut impl PlaybackOutput,
    mut wait: impl FnMut() -> io::Result<WaitResult>,
) -> Result<Option<Action>, Box<dyn Error>> {
    loop {
        match wait()? {
            WaitResult::Ready(action) => return Ok(action),
            WaitResult::TimedOut => output.check_device()?,
        }
    }
}

trait PlaybackOutput: Write {
    fn requires_exact(&self) -> bool {
        false
    }
    /// Frames handed to the native device callback, when this output can report them.
    fn consumed_frames(&self) -> Option<u64> {
        None
    }
    fn check_device(&mut self) -> Res {
        Ok(())
    }
    /// Accept PCM from its original samples or encoded transport bytes. The
    /// byte offset and return value retain arbitrary partial-write semantics.
    fn write_pcm(
        &mut self,
        _samples: &[f64],
        f64le: &[u8],
        byte_offset: usize,
    ) -> std::io::Result<usize> {
        self.write(&f64le[byte_offset..])
    }

    fn write_exact(
        &mut self,
        _samples: &[i32],
        _canonical32: &[u8],
        _byte_offset: usize,
    ) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "output does not accept exact integer PCM",
        ))
    }

    fn pause(&self) -> Res;
    fn resume(&self) -> Res;
}

impl PlaybackOutput for LocalOutput {
    fn requires_exact(&self) -> bool {
        self.requires_exact()
    }

    fn write_exact(
        &mut self,
        samples: &[i32],
        canonical32: &[u8],
        byte_offset: usize,
    ) -> std::io::Result<usize> {
        self.write_exact(samples, canonical32, byte_offset)
    }
    fn consumed_frames(&self) -> Option<u64> {
        self.consumed_frames()
    }
    fn check_device(&mut self) -> Res {
        self.check_device()
    }
    fn write_pcm(
        &mut self,
        samples: &[f64],
        f64le: &[u8],
        byte_offset: usize,
    ) -> std::io::Result<usize> {
        self.write_pcm(samples, f64le, byte_offset)
    }

    fn pause(&self) -> Res {
        self.pause()
    }
    fn resume(&self) -> Res {
        self.resume()
    }
}

impl PlaybackOutput for Vec<u8> {
    fn pause(&self) -> Res {
        Ok(())
    }
    fn resume(&self) -> Res {
        Ok(())
    }
}

fn resolve(
    raw: &str,
    catalog: Option<&Catalog>,
    args: Option<&Args>,
) -> Result<PlaybackSelection, Box<dyn Error>> {
    let selection = resolve_selection(raw, catalog, args)?;
    if selection.paths.iter().any(|path| path.to_str().is_none()) {
        return Err(
            "audio playback requires UTF-8 source paths to preserve history and cache identity"
                .into(),
        );
    }
    Ok(selection)
}

/// Device playback reuses local selection semantics, including duplicates.
pub(super) fn selected_paths(args: &Args) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let raw = args.positionals.join(" ");
    if raw.trim().is_empty() {
        return Err(
            "give a file, folder, M3U, collection, artist, album or title: aede cast <selection>"
                .into(),
        );
    }
    let catalog = store::load(&store::catalog_path(&data_dir(args)))?;
    let selection = resolve(&raw, catalog.as_ref(), Some(args))?;
    if selection.selections.iter().any(Option::is_some)
        || selection.image_members.iter().any(Option::is_some)
    {
        return Err("network original transport cannot serve selected image tracks; use native PCM playback".into());
    }
    Ok(selection.paths)
}

fn resolve_selection(
    raw: &str,
    catalog: Option<&Catalog>,
    args: Option<&Args>,
) -> Result<PlaybackSelection, Box<dyn Error>> {
    let missing_catalog = "no catalog for name lookup; run aede scan <folder> first";
    if let Some(name) = raw.strip_prefix("collection:") {
        let catalog = catalog.ok_or(missing_catalog)?;
        return collection_paths(
            args.ok_or("collection lookup needs a data folder")?,
            catalog,
            name,
        )
        .map(PlaybackSelection::mixed);
    }
    let path = Path::new(raw);
    if path.is_file() {
        return if is_m3u(path) {
            read_m3u(path).map(PlaybackSelection::mixed)
        } else {
            Ok(PlaybackSelection::mixed(vec![super::canonical(path)]))
        };
    }
    if path.is_dir() {
        let mut paths = Vec::new();
        collect_audio(path, &mut paths)?;
        if paths.is_empty() {
            return Err(format!("no audio files in {}", path.display()).into());
        }
        return Ok(PlaybackSelection::mixed(paths));
    }
    let missing_path = || format!("no file or folder at {}", path.display());
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(missing_path().into());
    }
    let looks_like_path = path.components().count() > 1;
    let catalog = catalog.ok_or_else(|| {
        if looks_like_path {
            missing_path()
        } else {
            missing_catalog.to_owned()
        }
    })?;
    let (artists, artist_match) = catalog.find_artists(raw);
    let (releases, release_match) = catalog.find_releases(raw);
    let (tracks, track_match) = catalog.find_tracks(raw);
    if !artists.is_empty() && artist_match == TitleMatch::Exact {
        return paths_for_artists(catalog, &artists, raw, args).map(PlaybackSelection::mixed);
    }
    if !releases.is_empty() && release_match == TitleMatch::Exact {
        return paths_for_releases(catalog, releases.iter().map(|r| r.id).collect(), raw, args)
            .map(PlaybackSelection::album);
    }
    if !tracks.is_empty() && track_match == TitleMatch::Exact {
        return paths_for_tracks(catalog, &tracks).map(PlaybackSelection::mixed);
    }
    // A name can contain a separator. For an ambiguous relative path, require
    // an exact match so a mistyped path cannot start unrelated audio.
    if !looks_like_path {
        if !artists.is_empty() {
            return paths_for_artists(catalog, &artists, raw, args).map(PlaybackSelection::mixed);
        }
        if !releases.is_empty() {
            return paths_for_releases(catalog, releases.iter().map(|r| r.id).collect(), raw, args)
                .map(PlaybackSelection::album);
        }
        if !tracks.is_empty() {
            return paths_for_tracks(catalog, &tracks).map(PlaybackSelection::mixed);
        }
    }
    if let Some(args) = args {
        let data = super::user_data(args, catalog)?;
        if data.collection(LOCAL_USER, raw).is_some() {
            return collection_paths(args, catalog, raw).map(PlaybackSelection::mixed);
        }
    }
    if looks_like_path {
        return Err(missing_path().into());
    }
    Err(format!("no artist, album, track or collection matches \"{raw}\"").into())
}

fn is_m3u(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("m3u") || ext.eq_ignore_ascii_case("m3u8"))
}

fn read_m3u(path: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let contents = aede_core::playlist::read_text(path)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tracks = Vec::new();
    for (index, entry) in aede_core::playlist::entry_lines(&contents) {
        let Some(named) = aede_core::playlist::local_entry_path(entry) else {
            return Err(format!(
                "{}:{}: unsupported local M3U path: {entry:?}",
                path.display(),
                index + 1
            )
            .into());
        };
        let file = if named.is_absolute() {
            named.to_path_buf()
        } else {
            parent.join(named)
        };
        if !file.is_file() || !tags::is_audio_path(&file) {
            return Err(format!(
                "{}:{}: no playable audio file at {}",
                path.display(),
                index + 1,
                file.display()
            )
            .into());
        }
        tracks.push(super::canonical(&file));
    }
    if tracks.is_empty() {
        return Err(format!("no audio files in M3U {}", path.display()).into());
    }
    Ok(tracks)
}

fn collection_paths(
    args: &Args,
    catalog: &Catalog,
    name: &str,
) -> Result<CatalogPaths, Box<dyn Error>> {
    let data = super::user_data(args, catalog)?;
    let saved = data
        .collection(LOCAL_USER, name)
        .ok_or_else(|| format!("no collection is called \"{name}\""))?;
    aede_core::collections::require_catalogue_only(&saved.expression)?;
    let parsed = query::parse(&saved.expression)?;
    let held = super::sources_held(args)?;
    let context = query::Context::new(catalog, &data, LOCAL_USER).with_sources(&held);
    super::ensure_query_values(&parsed, &context)?;
    let ids = query::run(&parsed, &context);
    let mut paths = CatalogPaths::default();
    for id in ids {
        let track = catalog.track(id).ok_or("collection track is missing")?;
        paths.push(catalog, track)?;
    }
    if paths.is_empty() {
        return Err(format!("collection \"{name}\" has no tracks to play").into());
    }
    Ok(paths)
}

fn playing_labels(paths: &[PathBuf], catalog: Option<&Catalog>) -> Vec<String> {
    let selected: std::collections::HashSet<_> = paths.iter().map(PathBuf::as_path).collect();
    let mut albums = std::collections::HashMap::new();
    if let Some(catalog) = catalog {
        for track in &catalog.tracks {
            if let Some(file) = catalog.file(track.file_id)
                && selected.contains(Path::new(&file.path))
                && let Some(release) = track.release_id.and_then(|id| catalog.release(id))
            {
                albums
                    .entry(Path::new(&file.path))
                    .or_insert(release.title.as_str());
            }
        }
    }
    paths
        .iter()
        .map(|path| playing_label(path, albums.get(path.as_path()).copied()))
        .collect()
}

fn playing_labels_selected(
    paths: &[PathBuf],
    selections: &[Option<aede_core::sacd::Selection>],
    catalog: Option<&Catalog>,
) -> Vec<String> {
    let mut labels = playing_labels(paths, catalog);
    if let Some(catalog) = catalog {
        let tracks = catalog
            .tracks
            .iter()
            .filter_map(|track| {
                Some((
                    (catalog.file(track.file_id)?.path.as_str(), track.sacd?),
                    track,
                ))
            })
            .collect::<std::collections::HashMap<_, _>>();
        for (index, path) in paths.iter().enumerate() {
            if let Some(selection) = selections.get(index).copied().flatten()
                && let Some(track) = path.to_str().and_then(|p| tracks.get(&(p, selection)))
            {
                let album = track
                    .release_id
                    .and_then(|id| catalog.release(id))
                    .map_or("Unknown album", |r| r.title.as_str());
                labels[index] = crate::ui::literal(&format!("{album} — {}", track.title))
                    .replace(['\n', '\t'], " ");
            }
        }
    }
    labels
}

fn playing_label(path: &Path, album: Option<&str>) -> String {
    let album = album
        .filter(|title| !title.is_empty())
        .or_else(|| {
            path.parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
        })
        .unwrap_or("Unknown album");
    let title = path.file_stem().unwrap_or_default().to_string_lossy();
    crate::ui::literal(&format!("{album} — {title}")).replace(['\n', '\t'], " ")
}

fn paths_for_artists(
    catalog: &Catalog,
    artists: &[&aede_core::model::Artist],
    raw: &str,
    args: Option<&Args>,
) -> Result<CatalogPaths, Box<dyn Error>> {
    if artists.len() > 1 {
        return Err(format!("\"{raw}\" matches several artists; use a fuller name").into());
    }
    if let Some(artist) = artists.first() {
        let ids = catalog.releases_as_album_artist(artist.id);
        return paths_for_releases(catalog, ids, raw, args);
    }
    Err(format!("no artist matches \"{raw}\"").into())
}

fn paths_for_tracks(
    catalog: &Catalog,
    tracks: &[&aede_core::model::Track],
) -> Result<CatalogPaths, Box<dyn Error>> {
    let mut entries = tracks.to_vec();
    entries.sort_by_key(|track| {
        (
            catalog.file(track.file_id).map(|f| f.path.as_str()),
            track.sacd.map(|s| (s.area, s.track)),
        )
    });
    let mut paths = CatalogPaths::default();
    for track in entries {
        paths.push(catalog, track)?;
    }
    if paths.is_empty() {
        return Err("matching tracks have no audio files".into());
    }
    Ok(paths)
}

fn paths_for_releases(
    catalog: &Catalog,
    ids: Vec<Id>,
    name: &str,
    args: Option<&Args>,
) -> Result<CatalogPaths, Box<dyn Error>> {
    let data = args
        .map(|args| super::user_data(args, catalog))
        .transpose()?;
    let policy = data
        .as_ref()
        .map(|data| user::AlbumSelection::new(data, LOCAL_USER));
    let ids = catalog.playback_release_order(ids);
    let mut paths = CatalogPaths::default();
    for id in ids {
        if let Some(release) = catalog.release(id) {
            for track_id in &release.track_ids {
                let track = catalog.track(*track_id).ok_or("release track is missing")?;
                let reference = EntityRef::of(catalog, EntityKind::Track, track.id)
                    .ok_or("release track reference is missing")?;
                if policy
                    .as_ref()
                    .is_none_or(|policy| policy.includes(&reference, None))
                {
                    paths.push(catalog, track)?;
                }
            }
        }
    }
    if paths.is_empty() {
        return Err(format!("no playable tracks for \"{name}\"").into());
    }
    Ok(paths)
}

fn collect_audio(folder: &Path, paths: &mut Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
    let mut entries = fs::read_dir(folder)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect_audio(&path, paths)?;
        } else if kind.is_file() && tags::is_audio_path(&path) {
            paths.push(super::canonical(&path));
        }
    }
    Ok(())
}

#[cfg(test)]
fn record_play(args: &Args, path: &Path, started: u64, played_ms: u64, completed: bool) -> Res {
    record_play_selected(args, path, None, started, played_ms, completed)
}

fn record_play_selected(
    args: &Args,
    path: &Path,
    selection: Option<aede_core::sacd::Selection>,
    started: u64,
    played_ms: u64,
    completed: bool,
) -> Res {
    if played_ms == 0 {
        return Ok(());
    }
    let key = path
        .to_str()
        .ok_or("audio history requires a UTF-8 source path")?;
    let directory = data_dir(args);
    let _lock = StoreLock::acquire(&directory)?;
    let user_path = user::user_path(&directory);
    let mut data = user::load(&user_path)?.unwrap_or_default();
    data.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.to_string(),
        track: EntityRef::new(
            EntityKind::Track,
            selection.map_or_else(|| key.to_owned(), |s| s.key(key)),
        ),
        at: started,
        ms_played: played_ms,
        completed,
    });
    user::save(&data, &user_path)?;
    Ok(())
}

fn peak_db(peak: f64) -> String {
    if peak == 0.0 {
        "−∞".to_string()
    } else {
        format!("{:+.2}", 20.0 * peak.log10())
    }
}

#[cfg(test)]
#[path = "play_tests.rs"]
mod tests;
