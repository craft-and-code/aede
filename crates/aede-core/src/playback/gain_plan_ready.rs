//! Playback chooses known gains without decoding the selection in advance.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aede_dsp::{
    PcmFormat,
    loudness::{LoudnessError, LoudnessProgramme},
};

use super::{GainPlan, album_groups, is_requested_scope, measured_plan, metadata_plan};
use crate::conclusions::{self, Conclusions};
use crate::model::Catalog;
use crate::playback::loudness::{self, CachedProgramme, CachedTrack, ProgrammeFile};
use crate::playback::normalization::{self, Mode as NormalizationMode};
use crate::store_lock::StoreLock;
use crate::tags;

/// A completed source measurement, saved outside the audio decoding loop.
pub struct LoudnessUpdate {
    track: Option<(ProgrammeFile, CachedTrack)>,
    programme: Option<CachedProgramme>,
    legacy_seed: Option<Arc<Conclusions>>,
}

impl LoudnessUpdate {
    fn save_prepared(
        &self,
        directory: &Path,
        current: &dyn Fn() -> Result<(), String>,
        admit_publication: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), Box<dyn Error>> {
        self.check_sources(current)?;
        let started = std::time::Instant::now();
        let _lock = loop {
            current()?;
            match StoreLock::try_acquire(directory) {
                Ok(lock) => break lock,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && started.elapsed() < std::time::Duration::from_secs(2) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(error) => return Err(error.into()),
            }
        };
        current()?;
        admit_publication()?;
        self.save_locked(directory)
    }

    /// Merge into the latest store under its writer lock. A source changed
    /// after decoding is rejected instead of publishing a stale measurement.
    pub fn save(&self, directory: &Path) -> Result<(), Box<dyn Error>> {
        self.check_sources(&|| Ok(()))?;
        let _lock = StoreLock::acquire(directory)?;
        self.save_locked(directory)
    }

    fn check_sources(
        &self,
        current: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), Box<dyn Error>> {
        let files = self
            .track
            .as_ref()
            .map(|(file, _)| std::slice::from_ref(file))
            .or_else(|| self.programme.as_ref().map(|item| item.files.as_slice()))
            .unwrap_or_default();
        for file in files {
            current()?;
            if loudness::identity_with_rate(
                Path::new(&file.path),
                file.selection,
                aede_audio::decode::DecodeOptions {
                    assume_alac_layout: file.assume_alac_layout,
                },
                aede_audio::dsd::ListeningRate::from_hz(file.dsd_pcm_rate)?,
            )? != *file
            {
                return Err("audio file changed before its loudness could be cached".into());
            }
        }
        // Historical derived measurements are revalidated again before playback.
        // Source/NAS metadata must not run while the shared writer is held.
        Ok(())
    }

    fn save_locked(&self, directory: &Path) -> Result<(), Box<dyn Error>> {
        let path = conclusions::conclusions_path(directory);
        let mut current = conclusions::load(&path)?
            .unwrap_or_else(|| self.legacy_seed.as_deref().cloned().unwrap_or_default());
        if let Some((file, track)) = &self.track {
            current.loudness_tracks.insert(file.key(), track.clone());
        }
        if let Some(programme) = &self.programme {
            replace_programme(&mut current, programme.clone());
        }
        conclusions::save(&current, &path)?;
        Ok(())
    }
}

fn replace_programme(cache: &mut Conclusions, item: CachedProgramme) {
    cache.loudness_programmes.retain(|cached| {
        cached.listening_stereo != item.listening_stereo
            || cached
                .files
                .iter()
                .map(ProgrammeFile::key)
                .ne(item.files.iter().map(ProgrammeFile::key))
    });
    cache.loudness_programmes.push(item);
}

struct Capture {
    indices: Vec<usize>,
    files: Vec<ProgrammeFile>,
    next: usize,
    meter: Option<LoudnessProgramme>,
}

/// A lazy normalization session shared by CLI and native PCM playback.
///
/// Only the current track (or current album's tags/identities) is inspected.
/// The CLI can measure missing loudness from source PCM already being decoded;
/// the native PCM producer only reuses gains. Explicit native album preparation
/// can measure beforehand through `prepare_album_gain`, outside that producer.
/// An album decision is frozen for the session, never changed midway through it.
pub struct ReadyNormalization<'a> {
    paths: &'a [PathBuf],
    preparation_started: bool,
    decoding: aede_audio::decode::DecodeOptions,
    dsd_rate: aede_audio::dsd::ListeningRate,
    selections: Vec<Option<crate::sacd::Selection>>,
    image_members: Vec<Option<crate::data_image::Entry>>,
    catalog: Option<&'a Catalog>,
    is_album: bool,
    mode: NormalizationMode,
    cache: Conclusions,
    legacy_seed: Option<Arc<Conclusions>>,
    groups: Vec<Vec<usize>>,
    prepared: Vec<bool>,
    prepared_files: Vec<Option<ProgrammeFile>>,
    learnable_album_starts: Vec<bool>,
    plans: Vec<Option<GainPlan>>,
    capture: Option<Capture>,
    capture_enabled: bool,
    listening_stereo: bool,
}

impl<'a> ReadyNormalization<'a> {
    fn complete_album(&self) -> Result<(), Box<dyn Error>> {
        if self.mode != NormalizationMode::Album
            || self.preparation_started
            || self.paths.is_empty()
            || self.paths.len() > 4096
            || self.groups.len() != 1
            || self.groups[0].len() != self.paths.len()
        {
            return Err("complete album preparation requires one exact programme".into());
        }
        Ok(())
    }

    /// Reuse complete listening-programme evidence without decoding or publishing.
    /// Current FlacCompagnon proof, album tags and the matching cache retain the
    /// same precedence as explicit measurement. Missing evidence keeps level unchanged.
    pub fn reuse_album_gain(mut self) -> Result<Option<GainPlan>, Box<dyn Error>> {
        self.complete_album()?;
        self.listening_stereo = true;
        self.without_capture().prepare(0)
    }

    /// Explicitly prepare a complete album before interactive PCM production.
    /// Known programme evidence/tags take priority; otherwise reuse the normal
    /// source decoder and meter, with cancellation between original PCM blocks.
    /// Unlike `prepare`, this opt-in operation may decode the complete programme.
    /// `progress` runs only for source work; cancellation and writer waiting do
    /// not report progress. `admit_publication` rechecks the owner under the
    /// writer lock immediately before saving; it must not decode/read sources.
    pub fn prepare_album_gain(
        &mut self,
        directory: &Path,
        current: impl Fn() -> Result<(), String>,
        progress: impl Fn(),
        admit_publication: impl Fn() -> Result<(), String>,
    ) -> Result<Option<GainPlan>, Box<dyn Error>> {
        self.complete_album()?;
        if !self.capture_enabled {
            return Err("complete album preparation requires capture permission".into());
        }
        current()?;
        progress();
        self.listening_stereo = true;
        let known = self.prepare(0)?;
        current()?;
        if known.is_some() || !self.is_measuring() {
            return Ok(known);
        }
        for index in 0..self.paths.len() {
            current()?;
            let mut track = crate::playback::stream::PcmTrack::open_catalogue_stereo_cancellable(
                &self.paths[index],
                self.source_selection(index),
                self.source_member(index),
                self.decoding,
                self.dsd_rate,
                || current().is_err(),
            )?;
            let original_stereo = track.source_format().channels() <= 2;
            let listening_format = track.format();
            loop {
                current()?;
                let mut meter_failure = None;
                let block = track.read_block_observed(
                    |format, samples| {
                        if original_stereo && meter_failure.is_none() {
                            meter_failure = self.observe_source(format, samples).err();
                        }
                    },
                    |_| Ok::<(), std::convert::Infallible>(()),
                )?;
                if let Some(error) = meter_failure {
                    return Err(error);
                }
                let ended = block.is_none();
                if !original_stereo && let Some(block) = block {
                    self.observe_source(listening_format, block.samples)?;
                }
                current()?;
                progress();
                if ended {
                    break;
                }
            }
            if let Some(update) = self.finish_track(index, true)? {
                current()?;
                let measured = update
                    .programme
                    .as_ref()
                    .and_then(|programme| programme.measurement)
                    .map(|value| measured_plan(value, true, false));
                update.save_prepared(directory, &current, &admit_publication)?;
                current()?;
                return Ok(measured);
            }
        }
        Err("complete album preparation did not finish its programme".into())
    }

    /// Load available measurements without reading audio files or their tags.
    pub fn new(
        paths: &'a [PathBuf],
        is_album: bool,
        catalog: Option<&'a Catalog>,
        directory: &Path,
        mode: NormalizationMode,
    ) -> Result<Self, Box<dyn Error>> {
        let loaded = if mode == NormalizationMode::Off {
            Some(Conclusions::default())
        } else {
            conclusions::load(&conclusions::conclusions_path(directory))?
        };
        let legacy_seed = if loaded.is_none() {
            catalog.map(|catalog| Arc::new(Conclusions::from_catalog(catalog)))
        } else {
            None
        };
        let cache = loaded.unwrap_or_else(|| legacy_seed.as_deref().cloned().unwrap_or_default());
        Ok(Self {
            preparation_started: false,
            decoding: aede_audio::decode::DecodeOptions::default(),
            dsd_rate: Default::default(),
            selections: vec![None; paths.len()],
            image_members: vec![None; paths.len()],
            paths,
            catalog,
            is_album,
            mode,
            cache,
            legacy_seed,
            groups: if mode == NormalizationMode::Album {
                album_groups(paths, is_album, catalog, &[], &[])
            } else {
                Vec::new()
            },
            prepared: vec![false; paths.len()],
            prepared_files: vec![None; paths.len()],
            learnable_album_starts: vec![false; paths.len()],
            plans: vec![None; paths.len()],
            capture: None,
            capture_enabled: true,
            listening_stereo: false,
        })
    }

    /// Attach exact sources before preparing any gain or measurement.
    pub fn with_selections(
        mut self,
        selections: &[Option<crate::sacd::Selection>],
    ) -> Result<Self, Box<dyn Error>> {
        if selections.len() != self.paths.len()
            || self.preparation_started
            || self.capture.is_some()
            || selections
                .iter()
                .zip(&self.image_members)
                .any(|(s, m)| s.is_some() && m.is_some())
        {
            return Err("invalid playback source selections".into());
        }
        self.selections = selections.to_vec();
        self.regroup_albums();
        Ok(self)
    }

    /// Capture the source decoding policy before preparing a gain.
    pub fn with_decode_options(
        mut self,
        options: aede_audio::decode::DecodeOptions,
    ) -> Result<Self, Box<dyn Error>> {
        if self.preparation_started || self.capture.is_some() {
            return Err("decoding policy must be selected before preparation".into());
        }
        self.decoding = options;
        Ok(self)
    }
    /// Select the DSD listening clock before any gain or capture is prepared.
    pub fn with_dsd_rate(
        mut self,
        rate: aede_audio::dsd::ListeningRate,
    ) -> Result<Self, Box<dyn Error>> {
        if self.preparation_started || self.capture.is_some() {
            return Err("DSD profile must precede gain preparation".into());
        }
        self.dsd_rate = rate;
        Ok(self)
    }
    /// Captured native DSD listening clock.
    pub fn dsd_rate(&self) -> aede_audio::dsd::ListeningRate {
        self.dsd_rate
    }
    /// The immutable native decoder policy for this session.
    pub fn decode_options(&self) -> aede_audio::decode::DecodeOptions {
        self.decoding
    }
    /// Return the native source coordinates for a queue occurrence.
    pub fn source_selection(&self, index: usize) -> Option<crate::sacd::Selection> {
        self.selections.get(index).copied().flatten()
    }

    /// Capture each image member's own tags before any gain is prepared.
    pub fn with_image_members(
        mut self,
        members: &[Option<crate::data_image::Entry>],
    ) -> Result<Self, Box<dyn Error>> {
        if members.len() != self.paths.len()
            || self.preparation_started
            || self.capture.is_some()
            || members
                .iter()
                .zip(&self.selections)
                .any(|(m, s)| m.is_some() && s.is_some())
        {
            return Err("invalid data-image playback selections".into());
        }
        self.image_members = members.to_vec();
        self.regroup_albums();
        Ok(self)
    }

    fn regroup_albums(&mut self) {
        if self.mode == NormalizationMode::Album {
            self.groups = album_groups(
                self.paths,
                self.is_album,
                self.catalog,
                &self.selections,
                &self.image_members,
            );
        }
    }

    /// Exact encoded member for this occurrence, independent of the host path.
    pub fn source_member(&self, index: usize) -> Option<&crate::data_image::Entry> {
        self.image_members.get(index).and_then(Option::as_ref)
    }

    fn validate_member_source(&self, index: usize) -> Result<(), Box<dyn Error>> {
        if self.source_member(index).is_none() {
            return Ok(());
        }
        let path = &self.paths[index];
        if let Some(catalog) = self.catalog
            && let Some(file) = catalog
                .files
                .iter()
                .find(|file| Path::new(&file.path) == path)
        {
            let metadata = std::fs::metadata(path)?;
            let identity = crate::user::PlaybackSource {
                size: file.size,
                mtime: file.mtime,
                mtime_ns: catalog.file_mtime_subseconds.get(&file.path).copied(),
            };
            if !identity.matches_metadata(&metadata) {
                return Err("image changed before member normalization; scan again".into());
            }
        }
        Ok(())
    }

    /// Reuse known gains without measuring or publishing new source loudness.
    ///
    /// Native PCM transport selects this policy because it does not observe
    /// source samples or publish complete-track measurements. Missing track
    /// gains retain the existing fallback policy; missing album gain retains
    /// one unchanged level. No meter or capture is prepared for unknown values.
    /// Calling this after preparation discards any pending optional capture.
    pub fn without_capture(mut self) -> Self {
        self.capture_enabled = false;
        self.capture = None;
        self.learnable_album_starts.fill(false);
        self
    }

    /// Choose an already available gain for the current track or album.
    /// Missing source measurements are captured later through `observe_source`.
    pub fn prepare(&mut self, index: usize) -> Result<Option<GainPlan>, Box<dyn Error>> {
        let path = self
            .paths
            .get(index)
            .ok_or("playback track index is out of range")?;
        self.preparation_started = true;
        if self
            .capture
            .as_ref()
            .is_some_and(|capture| capture.indices.get(capture.next) != Some(&index))
        {
            self.capture = None;
        }
        if self.mode == NormalizationMode::Off {
            return Ok(None);
        }
        if let Some(member) = self.source_member(index) {
            self.validate_member_source(index)?;
            if self.mode == NormalizationMode::Track {
                // Whole-image analyses and measurements cannot describe a member.
                // Reuse only this encoded file's own ReplayGain/R128 tags.
                let gain = normalization::select_raw(
                    &member.tags,
                    self.mode,
                    normalization::DEFAULT_TARGET_LUFS,
                )?;
                self.capture = None;
                return Ok(gain.map(metadata_plan));
            }
        }
        if self.mode == NormalizationMode::Album {
            if self.prepared[index] {
                // ponytail: the frozen programme needs O(n) identity reads per opening;
                // batch source stamps if very large programmes need fewer filesystem calls.
                let indices = self
                    .groups
                    .iter()
                    .find(|group| group.contains(&index))
                    .ok_or("playback album group is missing")?;
                for &source in indices {
                    if let Some(file) = &self.prepared_files[source]
                        && loudness::identity_with_rate(
                            &self.paths[source],
                            self.source_selection(source),
                            self.decoding,
                            self.dsd_rate,
                        )? != *file
                    {
                        return Err("audio programme changed after normalization was prepared; restart playback".into());
                    }
                }
            }
            if !self.prepared[index] {
                self.prepare_album(index)?;
            } else if self.capture.is_none() && self.learnable_album_starts[index] {
                let indices = self
                    .groups
                    .iter()
                    .find(|group| group.first() == Some(&index))
                    .ok_or("playback album group is missing")?
                    .clone();
                let files = indices
                    .iter()
                    .map(|&index| {
                        loudness::identity_with_rate(
                            &self.paths[index],
                            self.source_selection(index),
                            self.decoding,
                            self.dsd_rate,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                // Restart learning only from the album's beginning; its gain
                // decision remains frozen even after a complete measurement.
                self.capture = Some(Capture {
                    indices,
                    files,
                    next: 0,
                    meter: Some(LoudnessProgramme::new()),
                });
            }
            return Ok(self.plans[index]);
        }
        let file = loudness::identity_with_rate(
            path,
            self.source_selection(index),
            self.decoding,
            self.dsd_rate,
        )?;
        let raw = tags::read(path)?;
        let metadata =
            normalization::select_raw(&raw, self.mode, normalization::DEFAULT_TARGET_LUFS)?;
        if let Some(gain) = metadata.filter(|gain| is_requested_scope(gain.source, self.mode)) {
            self.capture = None;
            return Ok(Some(metadata_plan(gain)));
        }
        let imported = loudness::from_flaccompagnon(&self.cache.analyses, &file).or_else(|| {
            self.catalog
                .and_then(|catalog| loudness::from_flaccompagnon(&catalog.analyses, &file))
        });
        if let Some(measurement) = imported {
            self.capture = None;
            return Ok(Some(measured_plan(measurement, false, true)));
        }
        if let Some(cached) = self
            .cache
            .loudness_tracks
            .get(&file.key())
            .filter(|cached| cached.matches(&file))
        {
            self.capture = None;
            return Ok(cached
                .measurement
                .map(|value| measured_plan(value, false, false))
                .or_else(|| metadata.map(metadata_plan)));
        }
        if self.capture_enabled {
            self.capture = Some(Capture {
                indices: vec![index],
                files: vec![file],
                next: 0,
                meter: Some(LoudnessProgramme::new()),
            });
        }
        Ok(metadata.map(metadata_plan))
    }

    fn prepare_album(&mut self, index: usize) -> Result<(), Box<dyn Error>> {
        let indices = self
            .groups
            .iter()
            .find(|group| group.contains(&index))
            .ok_or("playback album group is missing")?
            .clone();
        let contains_members = indices
            .iter()
            .any(|&index| self.source_member(index).is_some());
        // A whole-file programme/report cannot establish any member's album loudness.
        for &index in &indices {
            self.validate_member_source(index)?;
        }
        let files = indices
            .iter()
            .map(|&index| {
                loudness::identity_with_rate(
                    &self.paths[index],
                    self.source_selection(index),
                    self.decoding,
                    self.dsd_rate,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        for &i in &indices {
            self.plans[i] = None;
        }
        if !contains_members {
            let imported = super::super::album_report::preferred(&self.cache.analyses, &files)
                .or_else(|| {
                    self.catalog
                        .and_then(|c| super::super::album_report::preferred(&c.analyses, &files))
                });
            if let Some(value) = imported {
                for &i in &indices {
                    self.plans[i] = value.map(|value| measured_plan(value, true, true));
                }
                // Re-admit imported source identities on every source opening and seek.
                return Ok(());
            }
        }
        let metadata = indices
            .iter()
            .map(|&index| {
                let gain = if let Some(member) = self.source_member(index) {
                    normalization::select_raw(
                        &member.tags,
                        self.mode,
                        normalization::DEFAULT_TARGET_LUFS,
                    )
                } else {
                    let raw = tags::read(&self.paths[index])?;
                    normalization::select_raw(&raw, self.mode, normalization::DEFAULT_TARGET_LUFS)
                };
                gain.map_err(|error| Box::new(error) as Box<dyn Error>)
            })
            .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
        for (&source, file) in indices.iter().zip(&files) {
            self.prepared_files[source] = Some(file.clone());
        }
        if metadata
            .iter()
            .all(|gain| gain.is_some_and(|gain| is_requested_scope(gain.source, self.mode)))
        {
            for (&index, gain) in indices.iter().zip(metadata) {
                self.plans[index] = gain.map(metadata_plan);
            }
        } else if !contains_members
            && let Some(cached) = self.cache.loudness_programmes.iter().find(|cached| {
                cached.files == files && cached.listening_stereo == self.listening_stereo
            })
        {
            let plan = cached
                .measurement
                .map(|value| measured_plan(value, true, false));
            for &index in &indices {
                self.plans[index] = plan;
            }
        } else if !contains_members
            && self.capture_enabled
            && let Some(&first) = indices.first()
        {
            // Incomplete album metadata must not turn album mode into a series
            // of per-track adjustments. Learn one programme for a later play.
            self.learnable_album_starts[first] = true;
            if first == index {
                self.capture = Some(Capture {
                    indices: indices.clone(),
                    files,
                    next: 0,
                    meter: Some(LoudnessProgramme::new()),
                });
            }
        }
        for index in indices {
            self.prepared[index] = true;
        }
        Ok(())
    }

    /// Whether an active meter is capturing source PCM for a later decision.
    pub fn is_measuring(&self) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|capture| capture.meter.is_some())
    }

    /// Observe original mono/stereo PCM or an explicitly adapted listening stereo
    /// programme before gain, rate conversion and effects. A listening peak never
    /// establishes the peak of original surround channels.
    /// Unsupported layouts retain an unavailable result only after a complete
    /// decode. Other meter failures abandon the optional capture.
    pub fn observe_source(
        &mut self,
        format: PcmFormat,
        samples: &[f64],
    ) -> Result<(), Box<dyn Error>> {
        if let Some(capture) = &mut self.capture
            && let Some(meter) = &mut capture.meter
            && let Err(error) = meter.push(format, samples)
        {
            if matches!(error, LoudnessError::UnsupportedLayout) {
                capture.meter = None;
            } else {
                self.capture = None;
            }
            return Err(error.into());
        }
        Ok(())
    }

    /// Publish only fully decoded tracks/programmes with unchanged sources.
    pub fn finish_track(
        &mut self,
        index: usize,
        complete: bool,
    ) -> Result<Option<LoudnessUpdate>, Box<dyn Error>> {
        let Some(mut capture) = self.capture.take() else {
            return Ok(None);
        };
        if !complete || capture.indices.get(capture.next) != Some(&index) {
            return Ok(None);
        }
        let file = &capture.files[capture.next];
        if loudness::identity_with_rate(
            Path::new(&file.path),
            file.selection,
            aede_audio::decode::DecodeOptions {
                assume_alac_layout: file.assume_alac_layout,
            },
            aede_audio::dsd::ListeningRate::from_hz(file.dsd_pcm_rate)?,
        )? != *file
        {
            return Err("audio file changed while its loudness was measured".into());
        }
        capture.next += 1;
        if capture.next < capture.indices.len() {
            self.capture = Some(capture);
            return Ok(None);
        }
        let measurement = capture
            .meter
            .as_ref()
            .map(LoudnessProgramme::measurement)
            .transpose()?
            .flatten();
        let mut update = LoudnessUpdate {
            track: None,
            programme: None,
            legacy_seed: self.legacy_seed.clone(),
        };
        if self.mode == NormalizationMode::Track {
            let file = capture.files.remove(0);
            let cached = CachedTrack {
                size: file.size,
                mtime: file.mtime,
                mtime_subseconds: file.mtime_subseconds,
                file_revision: file.file_revision.clone(),
                measurement,
            };
            self.cache
                .loudness_tracks
                .insert(file.key(), cached.clone());
            update.track = Some((file, cached));
        } else {
            if let Some(&first) = capture.indices.first() {
                self.learnable_album_starts[first] = false;
            }
            let cached = CachedProgramme {
                listening_stereo: self.listening_stereo,
                files: capture.files,
                measurement,
            };
            replace_programme(&mut self.cache, cached.clone());
            update.programme = Some(cached);
        }
        Ok(Some(update))
    }
}

#[cfg(test)]
#[path = "gain_plan_ready_tests.rs"]
mod tests;
