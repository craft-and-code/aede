//! `fetch --lyrics`: the words, for tracks that have none.
//!
//! # Never on by default, and that is not a technical decision
//!
//! Lyrics are the **composition's** copyright. Owning a FLAC grants no rights
//! in it — the recording and the song are legally two different objects.
//! Online retrieval therefore requires an explicit user request.
//!
//! So this pass runs only when somebody types `--lyrics`, and it says what it
//! is about to do **before it asks anything** — every run, not once. That is a
//! decision about somebody else's rights, and this program does not get to
//! make it silently on a user's behalf. `docs/design/lyrics.md` has the whole
//! of the reasoning.
//!
//! The typed option is the consent, and it is deliberately not doubled by a
//! prompt on every run: a confirmation asked every time is a confirmation
//! nobody reads, which would leave the caveat *less* read than printing it
//! plainly does. A long run is still agreed to, on the same threshold and for
//! the same reason as the ordinary fetch — that is about the ten minutes, not
//! about the rights.
//!
//! # It never touches a track that already has words
//!
//! The catalog's tags say whether words are inside the audio. Sidecar presence
//! is checked on disk, both at the remembered
//! [`aede_core::model::AudioFile::lyrics_path`] and at the adjacent LRC
//! spellings. A completed download is reused before a rescan; a removed sidecar
//! does not count as existing words. Existing sidecar entries are left alone
//! without a request, including ones whose text is unreadable.
//!
//! There is deliberately **no `--replace`**. Overwriting a lyrics file somebody
//! wrote or corrected is not a thing this command should be able to do by
//! accident, and it is the same refusal `--covers` makes about artwork.
//!
//! # What is written
//!
//! A `.lrc` beside the track, which is the file every player already looks for
//! and the one the scanner already picks up from the walk. It is registered
//! nowhere: the next scan simply discovers it, exactly as it would one put
//! there by hand.
//!
//! **This pass writes sidecars, never audio files or tags.**
//!
//! # A track the service has nothing for is asked about again
//!
//! Said plainly rather than hidden, because it is the one cost of this pass
//! that a reader might not expect. `--covers` records that the archive had
//! nothing, so a second run does not ask twice; here a *successful* answer
//! records itself — the `.lrc` is on the disk and the track is skipped from
//! then on — and only the misses come back. Recording those would mean a store
//! of negative claims about a service that gains entries every day, which is a
//! worse trade than one wasted request on a run somebody typed on purpose.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::lrclib::{self, Found};
use aede_core::lyrics::find_local_sidecar;
use aede_core::lyrics_lookup::{
    Candidate, Query, candidates, has_timed_text, read_better, read_candidate, read_direct,
    read_plain, read_search, validate_search,
};
use aede_core::model::Catalog;
use aede_core::musicbrainz;
use aede_core::user::PlaybackSource;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::Metadata;
use std::path::{Path, PathBuf};

use crate::args::Args;
use crate::ui;

use super::Res;
use super::fetch::{Ask, Refusal, ask_with_backoff, defer, queue};

/// A track to ask about, and where its words would go.
struct Target {
    /// What to ask.
    url: String,
    /// The track, for a line a reader can recognise.
    title: String,
    artist: String,
    album: String,
    duration_ms: u64,
    /// Where the `.lrc` goes: beside the audio, same name.
    sidecar: std::path::PathBuf,
    path: std::path::PathBuf,
    source: PlaybackSource,
    hint: Option<DurationHint>,
}

struct DurationHint {
    recording: Option<String>,
    edition: Option<String>,
    placement: Option<String>,
    disc: u32,
    number: Option<u32>,
}

/// Why a track was left out, so the header can say so rather than silently
/// shortening the list.
#[derive(Default)]
struct Skipped {
    /// A selected image track needs a distinct sidecar destination.
    shared_source: usize,
    /// The words are in the file's own tags.
    tagged: usize,
    /// A `.lrc` is already beside it.
    sidecar: usize,
    /// The adjacent lyrics paths could not be checked.
    sidecar_unavailable: usize,
    /// Two audio files would read the same generated LRC.
    shared_destination: usize,
    /// No length, no artist or no title.
    ///
    /// Only the first two are the service's requirement — a live answer to the
    /// artist and title alone came back `200`. The **length** is this program's
    /// insistence: a song has a studio take, a live one and three covers, they
    /// share a title, and without the length the answer would be about
    /// whichever of them the service reached first.
    unaskable: usize,
}

/// The pass.
pub fn run(
    args: &Args,
    catalog: &Catalog,
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    asked: &super::fetch::Asked,
) -> Res {
    let choice = args
        .value("lyrics-choice")
        .map(str::parse::<u64>)
        .transpose()?;
    if choice.is_some()
        && (!asked.names.is_empty()
            || asked.scope.folders().len() != 1
            || !std::path::Path::new(&asked.scope.folders()[0]).is_file())
    {
        return Err("--lyrics-choice requires one exact audio file".into());
    }
    let (targets, skipped) = survey(catalog, asked.names, asked.scope, choice.is_some());
    if choice.is_some() && targets.len() > 1 {
        return Err("multiple tracks share the requested lyrics destination".into());
    }
    if choice.is_some() && targets.is_empty() {
        let why = if skipped.tagged > 0 {
            "lyrics already exist in the selected track's tags; --lyrics-choice cannot replace them"
        } else if skipped.sidecar > 0 {
            "the lyrics destination is already occupied; --lyrics-choice cannot replace it"
        } else if skipped.shared_destination > 0 {
            "several audio files share the selected track's lyrics destination"
        } else if skipped.sidecar_unavailable > 0 {
            "could not inspect the selected track's lyrics destination"
        } else {
            "no eligible track for --lyrics-choice; check the audio source and catalogue metadata"
        };
        return Err(why.into());
    }

    println!("{}", ui::section("Lyrics"));
    // Before the counts, and before anything is asked. A reader deciding
    // whether to run this needs to know what it is they are deciding.
    println!(
        "  {}",
        ui::dim(
            "lyrics are the song's copyright, not the recording's: owning the \
             file grants no rights in the words. This asks LRCLIB and the Better Lyrics public cache, and runs only when you type --lyrics"
        )
    );
    report(&skipped);

    if targets.is_empty() {
        if skipped.shared_destination > 0 {
            println!(
                "  {}",
                ui::dim("no eligible lyrics destination in the selection")
            );
            return Ok(());
        }
        match asked.names.is_empty() && asked.scope.is_empty() {
            true => println!("  {}", ui::dim("no track is missing its words")),
            false => println!(
                "  {}",
                ui::dim(&ui::literal(&format!(
                    "no track missing its words answers to {}",
                    super::fetch::narrowing(asked.names, asked.scope)
                )))
            ),
        }
        return Ok(());
    }

    let wait = targets.len() as u64 * musicbrainz::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {} without words, at least {}",
        ui::plural(targets.len(), "track"),
        ui::long_duration(wait)
    );
    println!(
        "  {}",
        ui::dim(&format!(
            "each answer is written as a .{} beside its track; a track that \
             already has words is never touched, and nothing is ever written \
             into an audio file",
            aede_core::lyrics::EXTENSION
        ))
    );
    // The polite alternative, named where somebody about to spend six hours
    // will read it. LRCLIB publishes its whole database as SQLite dumps for
    // exactly this case, and a program that knew and did not say would be
    // spending a free service's bandwidth on the user's behalf.
    if targets.len() > BULK {
        println!(
            "  {}",
            ui::yellow(&format!(
                "that is {} requests to a free service — for a library this \
                 size the polite way is LRCLIB's published database dump",
                targets.len()
            ))
        );
    }
    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.title.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }
    // A run of ten minutes is something to agree to, not something to
    // discover — the same threshold the ordinary fetch uses, and about the
    // same thing: the time, not the rights. The caveat above is printed
    // whatever the length.
    if targets.len() > super::fetch::CONFIRM_ABOVE
        && !super::confirmed(args, "ask about all of them")?
    {
        println!("  {}", ui::dim("nothing was asked"));
        return Ok(());
    }

    let (mut written, mut none, mut instrumental, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let mut timed = 0usize;
    let mut offered_versions = false;
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        let fetched = (|| -> Result<_, Refusal> {
            let before = current_source(target).map_err(Refusal::Failed)?;
            ensure_sidecar_vacant(&target.sidecar).map_err(Refusal::Failed)?;
            let answer = if let Some(hint) = &target.hint {
                duration(transport, target, hint, backoff).and_then(|duration| {
                    ensure_current_source(target, &before).map_err(Refusal::Failed)?;
                    version_lookup(transport, target, duration, choice.unwrap_or(0), backoff)
                })
            } else {
                lookup(transport, target, backoff).map(Version::Found)
            };
            if !answer.as_ref().is_err_and(Refusal::must_stop) {
                ensure_current_source(target, &before).map_err(Refusal::Failed)?;
            }
            answer.map(|version| (version, before))
        })();
        match fetched {
            Ok((Version::Options(versions), _)) => {
                if choice.is_some() {
                    ensure_sidecar_vacant(&target.sidecar)?;
                    result("choose", &versions);
                    offered_versions = true;
                } else {
                    println!("\n  {}", version_choices(&target.title, versions.len()));
                }
            }
            Ok((Version::Found(Found::Words(words)), before)) => {
                match publish_lyrics(target, &before, &words.text) {
                    Ok(()) => {
                        written += 1;
                        if words.synced {
                            timed += 1;
                        }
                    }
                    Err(why) => {
                        if choice.is_some() {
                            return Err(why.into());
                        }
                        failed += 1;
                        super::fetch::report_failed(&target.title, &why);
                    }
                }
            }
            Ok((Version::Found(Found::Instrumental), _)) => instrumental += 1,
            Ok((Version::Found(Found::Nothing), _)) => none += 1,
            // A track the service does not know is the ordinary case, not a
            // failure: it answers 404, and a library of any size holds plenty
            // it has never seen.
            Err(Refusal::Missing) => none += 1,
            Err(Refusal::RateLimited) => {
                println!();
                return Err(format!(
                    "the service refused {} times in a row, waiting longer each \
                     time; that is a rate limit rather than a hiccup, so nothing \
                     more was asked.\n  it stopped on \"{}\"",
                    backoff.len() + 1,
                    target.title
                )
                .into());
            }
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(other) if defer(&mut pending, target, retried, &other) => {
                continue;
            }
            Err(other) => {
                if choice.is_some() {
                    return Err(other.into());
                }
                failed += 1;
                super::fetch::report_failed(
                    &format!("{} — {}", target.artist, target.title),
                    &other,
                );
            }
        }
        done += 1;
    }
    println!();
    if choice.is_some() && written > 0 {
        result("written", &[]);
    } else if choice.is_some() && instrumental > 0 {
        result("instrumental", &[]);
    } else if choice.is_some() && !offered_versions {
        result("missing", &[]);
    }

    println!("  {} written", ui::plural(written, "lyrics file"));
    if timed > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} of them timed, which a player can follow",
                timed
            ))
        );
    }
    if instrumental > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} — the service says so, and says it once",
                ui::plural(instrumental, "instrumental")
            ))
        );
    }
    if none > 0 {
        // Named, with what it costs, because it is the one thing here a second
        // run repeats. See the note at the top of this file for why nothing is
        // stored about it.
        println!(
            "  {}",
            ui::dim(&format!(
                "{} the service has nothing for; a later run asks again",
                ui::plural(none, "track")
            ))
        );
    }
    if failed > 0 {
        println!("  {}", ui::yellow(&format!("{failed} could not be asked")));
    }
    if written > 0 {
        println!(
            "  {}",
            ui::dim("aede scan attaches them; aede track \"<title>\" --lyrics shows one")
        );
    }
    Ok(())
}

/// Above this many requests, the run names the published database instead.
///
/// A number rather than a judgement call, and a low one: five hundred requests
/// at a request a second is nine minutes, which is the point where somebody
/// would rather have been told there was another way.
const BULK: usize = 500;

fn publish_lyrics(target: &Target, before: &Metadata, text: &str) -> Result<(), String> {
    let (folder, stem) = target
        .path
        .parent()
        .zip(target.path.file_stem())
        .ok_or("could not identify the lyrics destination")?;
    if shared_audio_stems(folder)
        .map_err(|why| format!("could not check {}: {why}", target.sidecar.display()))?
        .contains(stem)
    {
        return Err("several audio files share the lyrics destination".into());
    }
    ensure_current_source(target, before)?;
    write_beside(&target.sidecar, text)
}

fn ensure_sidecar_vacant(path: &Path) -> Result<(), String> {
    if let Some(existing) = find_local_sidecar(path)
        .map_err(|why| format!("could not check {}: {why}", path.display()))?
    {
        return Err(format!(
            "{} appeared while this was running and was left alone",
            existing.display()
        ));
    }
    Ok(())
}

/// Writes beside the track without replacing a sidecar added during lookup.
fn write_beside(path: &Path, text: &str) -> Result<(), String> {
    ensure_sidecar_vacant(path)?;
    // A trailing newline, because this is a text file somebody will open in an
    // editor and every other text file on their disk has one.
    let text = match text.ends_with('\n') {
        true => text.to_string(),
        false => format!("{text}\n"),
    };
    if lrclib::Words::parse(text.clone()).is_none() {
        return Err(
            "downloaded lyrics exceed the complete local reader's budget or contain no words"
                .into(),
        );
    }
    match aede_core::store::write_new_atomic(path, text.as_bytes()) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "{} appeared while this was running and was left alone",
            path.display()
        )),
        Err(why) => Err(format!("could not write {}: {why}", path.display())),
    }
}

/// The tracks worth asking about, and what was left out.
///
/// A track is worth asking about when it has **no words already** and can be
/// asked about at all: the service matches on artist, title, album and length,
/// so a track missing any of them cannot be looked up — and saying that is
/// better than sending a request that cannot match.
fn survey(
    catalog: &Catalog,
    wanted: &[String],
    scope: &super::fetch::Scope,
    versions: bool,
) -> (Vec<Target>, Skipped) {
    let mut targets = Vec::new();
    let mut skipped = Skipped::default();
    let mut shared_stems = BTreeMap::new();
    for track in &catalog.tracks {
        let Some(file) = catalog.file(track.file_id) else {
            continue;
        };
        // Out of the folders asked about: not skipped, not counted, not here
        // at all. The counts below explain the tracks this run *could* have
        // asked about, and a track on another shelf was never one of them.
        if !scope.has_track(track.id) {
            continue;
        }
        // The main credit, which is what the service matches on. `credits_on`
        // is the one place a track's artists are worked out, and going round
        // it would be a second answer to the same question.
        let artist = super::main_track_artist(catalog, track.id).unwrap_or_default();
        let album = track
            .release_id
            .and_then(|id| catalog.release(id))
            .map(|release| release.title.as_str())
            .unwrap_or_default();
        if !super::fetch::reaches(wanted, &[track.title.as_str(), artist.as_str(), album]) {
            continue;
        }
        if track.sacd.is_some() || track.image_member.is_some() {
            skipped.shared_source += 1;
            continue;
        }
        // In the file's own tags: the words are there, and this pass has
        // nothing to add.
        if file
            .first_tag("lyrics")
            .is_some_and(|text| !aede_core::lyrics::parse(text).is_empty())
        {
            skipped.tagged += 1;
            continue;
        }
        let path = std::path::Path::new(&file.path);
        // The remembered path may have disappeared since scanning. Check both
        // it and a newly acquired sidecar without opening or replacing either.
        if file
            .lyrics_path
            .as_ref()
            .is_some_and(|path| std::fs::symlink_metadata(path).is_ok())
        {
            skipped.sidecar += 1;
            continue;
        }
        let sidecar = match find_local_sidecar(path) {
            Ok(None) => aede_core::lyrics::sidecar_of(path),
            Ok(Some(_)) => {
                skipped.sidecar += 1;
                continue;
            }
            Err(_) => {
                skipped.sidecar_unavailable += 1;
                continue;
            }
        };
        // The album may be missing and the question still be a good one — it
        // is simply left out of the address. The length may not: see
        // [`Skipped::unaskable`].
        if artist.trim().is_empty() || track.title.trim().is_empty() {
            skipped.unaskable += 1;
            continue;
        }
        let Some((folder, stem)) = path.parent().zip(path.file_stem()) else {
            skipped.sidecar_unavailable += 1;
            continue;
        };
        match shared_stems
            .entry(folder)
            .or_insert_with(|| shared_audio_stems(folder))
        {
            Ok(stems) if stems.contains(stem) => {
                skipped.shared_destination += 1;
                continue;
            }
            Err(_) => {
                skipped.sidecar_unavailable += 1;
                continue;
            }
            Ok(_) => {}
        }
        let duration = track.duration_ms.unwrap_or(0);
        if duration < 1000
            && !std::fs::symlink_metadata(&file.path).is_ok_and(|metadata| {
                PlaybackSource::from_catalog(catalog, file).matches_metadata(&metadata)
            })
        {
            skipped.unaskable += 1;
            continue;
        }
        targets.push(Target {
            // Seconds, which is what the service matches on.
            url: lrclib::get_url(&artist, &track.title, album, duration / 1000),
            title: track.title.clone(),
            artist,
            album: album.to_owned(),
            duration_ms: if duration >= 1000 { duration } else { 0 },
            sidecar,
            path: file.path.clone().into(),
            source: PlaybackSource::from_catalog(catalog, file),
            hint: (versions || duration < 1000).then(|| {
                let mbid = |key| {
                    file.first_tag(key)
                        .filter(|id| musicbrainz::valid_id(id))
                        .map(str::to_owned)
                };
                DurationHint {
                    recording: track.mbid.clone().filter(|id| musicbrainz::valid_id(id)),
                    edition: mbid("musicbrainz_albumid").or_else(|| {
                        track
                            .release_id
                            .and_then(|id| catalog.release(id))?
                            .mbid
                            .clone()
                            .filter(|id| musicbrainz::valid_id(id))
                    }),
                    placement: mbid("musicbrainz_trackid"),
                    disc: track.disc_no.unwrap_or(1),
                    number: track.track_no,
                }
            }),
        });
    }
    (targets, skipped)
}

/// Inspect the directory even for an indexed single-track catalogue read.
fn shared_audio_stems(folder: &Path) -> std::io::Result<BTreeSet<OsString>> {
    let mut by_spelling = BTreeMap::<String, Vec<PathBuf>>::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = PathBuf::from(entry.file_name());
        if aede_core::tags::is_audio_path(&name)
            && entry.file_type()?.is_file()
            && let Some(stem) = name.file_stem()
        {
            by_spelling
                .entry(stem.to_string_lossy().to_lowercase())
                .or_default()
                .push(name);
        }
    }

    let mut shared = BTreeSet::new();
    for names in by_spelling.values().filter(|names| names.len() > 1) {
        for (index, name) in names.iter().enumerate() {
            let Some(stem) = name.file_stem() else {
                continue;
            };
            for other in &names[..index] {
                let Some((other_stem, other_extension)) = other.file_stem().zip(other.extension())
                else {
                    continue;
                };
                if stem == other_stem {
                    shared.insert(stem.to_os_string());
                    continue;
                }
                // Ask the actual volume whether this spelling reaches the other
                // audio file, without creating an LRC or assuming OS-wide casing.
                let alias = name.with_extension(other_extension);
                if names.contains(&alias) {
                    continue;
                }
                match std::fs::symlink_metadata(folder.join(alias)) {
                    Ok(metadata) if metadata.is_file() => {
                        shared.insert(stem.to_os_string());
                        shared.insert(other_stem.to_os_string());
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
        }
    }
    Ok(shared)
}

fn version_choices(title: &str, count: usize) -> String {
    format!(
        "{} — {count} compatible versions; no lyrics file written",
        ui::literal(title)
    )
}

const SOURCE_CHANGED: &str = "audio source changed; rescan before retrieving lyrics";

fn current_source(target: &Target) -> Result<Metadata, String> {
    std::fs::symlink_metadata(&target.path)
        .ok()
        .filter(|metadata| target.source.matches_metadata(metadata))
        .ok_or_else(|| SOURCE_CHANGED.into())
}

fn ensure_current_source(target: &Target, before: &Metadata) -> Result<(), String> {
    let after = current_source(target)?;
    aede_core::scan::same_file_snapshot(before, &after)
        .then_some(())
        .ok_or_else(|| SOURCE_CHANGED.into())
}

fn duration(
    transport: &mut dyn Ask,
    target: &Target,
    hint: &DurationHint,
    backoff: &[std::time::Duration],
) -> Result<u64, Refusal> {
    let before = current_source(target).map_err(Refusal::Failed)?;
    if target.duration_ms > 0 {
        return Ok(target.duration_ms);
    }
    if let Some(ms) = aede_core::tags::read(&target.path)
        .ok()
        .and_then(|tags| tags.properties.duration_ms)
        .filter(|ms| *ms >= 1000)
    {
        ensure_current_source(target, &before).map_err(Refusal::Failed)?;
        return Ok(ms);
    }
    let mut service = |url: &str| match ask_with_backoff(transport, url, backoff) {
        Ok(response) => Ok(Some(response)),
        Err(error) if error.must_stop() => Err(error),
        Err(_) => Ok(None),
    };
    if let Some(edition) = hint.edition.as_deref()
        && (hint.placement.is_some() || (hint.recording.is_some() && hint.number.is_some()))
        && let Some(response) = service(&format!(
            "{}/release/{edition}?inc=recordings&fmt=json",
            musicbrainz::WEB_SERVICE
        ))?
        && let Some(ms) = musicbrainz::edition_track_length(
            &response,
            edition,
            hint.placement.as_deref(),
            hint.recording.as_deref(),
            hint.disc,
            hint.number,
        )
    {
        return Ok(ms);
    }
    if let Some(recording) = hint.recording.as_deref()
        && let Some(response) = service(&format!(
            "{}/recording/{recording}?fmt=json",
            musicbrainz::WEB_SERVICE
        ))?
        && let Some(ms) = musicbrainz::recording_length(&response, recording)
    {
        return Ok(ms);
    }
    Ok(0)
}

enum Version {
    Found(Found),
    Options(Vec<Candidate>),
}

fn direct_duration_is_supported(duration_ms: u64) -> bool {
    // LRCLIB bounds the whole seconds encoded in the request, not milliseconds.
    (1..=3600).contains(&(duration_ms / 1000))
}

fn checked_search_response(
    response: aede_core::json::Json,
) -> Result<aede_core::json::Json, Refusal> {
    validate_search(&response).map_err(Refusal::Failed)?;
    Ok(response)
}

fn version_lookup(
    transport: &mut dyn Ask,
    target: &Target,
    duration_ms: u64,
    choice: u64,
    backoff: &[std::time::Duration],
) -> Result<Version, Refusal> {
    let query = Query {
        artist: &target.artist,
        title: &target.title,
        album: &target.album,
        duration_ms,
    };
    if choice != 0 {
        let answer = match ask_with_backoff(
            transport,
            &format!("{}/get/{choice}", lrclib::WEB_SERVICE),
            backoff,
        ) {
            Ok(value) => Some(value),
            Err(Refusal::Missing) => None,
            Err(error) => return Err(error),
        };
        let version = answer
            .as_ref()
            .and_then(|answer| read_candidate(answer, &query))
            .filter(|version| version.id == choice)
            .ok_or_else(|| {
                Refusal::Failed("lyrics version is no longer compatible; search again".into())
            })?;
        return Ok(Version::Found(Found::Words(attributed(
            version.words,
            "LRCLIB",
        )?)));
    }
    let mut versions = match ask_with_backoff(transport, &query.search_url(), backoff)
        .and_then(checked_search_response)
    {
        Ok(answer) => candidates(&answer, &query),
        Err(Refusal::Missing) => Vec::new(),
        Err(error) => return Err(error),
    };
    if duration_ms > 0 && versions.len() == 1 {
        let selected = versions.remove(0);
        return Ok(Version::Found(Found::Words(attributed(
            selected.words,
            "LRCLIB",
        )?)));
    }
    if !versions.is_empty() {
        return Ok(Version::Options(versions));
    }
    if duration_ms == 0 {
        return Ok(Version::Found(Found::Nothing));
    }
    let initial = if direct_duration_is_supported(duration_ms) {
        ask_with_backoff(
            transport,
            &lrclib::get_url(
                &target.artist,
                &target.title,
                &target.album,
                duration_ms / 1000,
            ),
            backoff,
        )
    } else {
        Err(Refusal::Missing)
    };
    let fallback = match initial {
        Ok(value) => {
            let direct = read_direct(&value, &query).map_err(Refusal::Failed)?;
            match direct {
                Found::Instrumental => return Ok(Version::Found(Found::Instrumental)),
                Found::Words(words) if has_timed_text(&words) => {
                    return Ok(Version::Found(Found::Words(attributed(words, "LRCLIB")?)));
                }
                Found::Words(words) => Found::Words(words),
                Found::Nothing => read_plain(&value, &query).map_or(Found::Nothing, Found::Words),
            }
        }
        Err(Refusal::Missing) => Found::Nothing,
        Err(error) => return Err(error),
    };
    match ask_with_backoff(transport, &query.better_url(), backoff) {
        Ok(value) => {
            if let Some(words) = read_better(&value, &query)
                .and_then(|words| attributed(words, "Better Lyrics / Kugou").ok())
            {
                return Ok(Version::Found(Found::Words(words)));
            }
        }
        Err(error) if error.must_stop() => return Err(error),
        Err(_) => {}
    }
    let fallback = match fallback {
        Found::Words(words) if words.synced => Found::Words(attributed(words, "LRCLIB")?),
        fallback => fallback,
    };
    Ok(Version::Found(fallback))
}

fn attributed(words: lrclib::Words, provider: &str) -> Result<lrclib::Words, Refusal> {
    let text = words.text.strip_prefix('\u{feff}').unwrap_or(&words.text);
    lrclib::Words::parse(format!("[by:Aède via {provider}]\n{text}"))
        .ok_or_else(|| Refusal::Failed("lyrics exceed the readable sidecar size".into()))
}

fn result(status: &str, versions: &[Candidate]) {
    println!(
        "\nAEDE_LYRICS_RESULT {}",
        result_payload(status, versions).to_string_compact()
    );
}

fn result_payload(status: &str, versions: &[Candidate]) -> aede_core::json::Json {
    use aede_core::json::Json;
    let mut payload = Json::obj();
    payload.set("status", Json::Str(status.into()));
    payload.set(
        "versions",
        Json::Arr(
            versions
                .iter()
                .map(|version| {
                    let mut row = Json::obj();
                    row.set("id", Json::Num(version.id as f64));
                    row.set(
                        "album",
                        Json::Str(version.album.chars().take(160).collect()),
                    );
                    row.set("duration_secs", Json::Num(version.duration_secs as f64));
                    if let Some(cue) = aede_core::lyrics::parse(&version.words.text)
                        .iter()
                        .filter(|line| !line.text.trim().is_empty())
                        .filter_map(|line| line.at_ms)
                        .min()
                    {
                        row.set("first_cue_ms", Json::Num(cue as f64));
                    }
                    row
                })
                .collect(),
        ),
    );
    payload
}

/// Try exact LRCLIB, its compatible timed alternatives, then Better Lyrics' anonymous cache.
/// Rate limits stop the pass; unavailable optional caches leave a valid plain answer intact.
fn lookup(
    transport: &mut dyn Ask,
    target: &Target,
    backoff: &[std::time::Duration],
) -> Result<Found, Refusal> {
    let query = Query {
        artist: &target.artist,
        title: &target.title,
        album: &target.album,
        duration_ms: target.duration_ms,
    };
    let direct = if direct_duration_is_supported(target.duration_ms) {
        ask_with_backoff(transport, &target.url, backoff)
    } else {
        Err(Refusal::Missing)
    };
    let initial = match direct {
        Ok(value) => read_direct(&value, &query).map_err(Refusal::Failed)?,
        Err(Refusal::Missing) => Found::Nothing,
        Err(e) => return Err(e),
    };
    if initial == Found::Instrumental
        || matches!(&initial, Found::Words(words) if has_timed_text(words))
    {
        return Ok(initial);
    }
    let mut search_failure = None;
    for (url, better) in [(query.search_url(), false), (query.better_url(), true)] {
        let response = ask_with_backoff(transport, &url, backoff).and_then(|answer| {
            if better {
                Ok(answer)
            } else {
                checked_search_response(answer)
            }
        });
        match response {
            Ok(answer) => {
                let words = if better {
                    read_better(&answer, &query)
                } else {
                    read_search(&answer, &query)
                };
                if let Some(words) = words {
                    let provider = if better {
                        "Better Lyrics / Kugou"
                    } else {
                        "LRCLIB"
                    };
                    if let Ok(words) = attributed(words, provider) {
                        return Ok(Found::Words(words));
                    }
                }
            }
            Err(error) if error.must_stop() => return Err(error),
            Err(error) if !better && error != Refusal::Missing => search_failure = Some(error),
            Err(_) => {}
        }
    }
    if initial == Found::Nothing
        && let Some(error) = search_failure
    {
        return Err(error);
    }
    Ok(initial)
}

/// Says what was left out and why.
///
/// A filter the reader cannot see is a trap: a run that asked about nine tracks
/// on a library of four hundred owes an explanation, and "the other three
/// hundred and ninety-one already have their words" is a good one.
fn report(skipped: &Skipped) {
    // **Participles, not verbs.** `ui::plural` agrees the noun and cannot agree
    // what follows it, so "1 track already have a lyrics file beside them" is
    // what a hard-coded verb produces — and it shipped, in the first run of
    // this pass. A phrase that reads correctly at one and at many is the fix,
    // not a second branch per line.
    for (count, why) in [
        (
            skipped.shared_source,
            "inside a shared disc image without an individual lyrics destination",
        ),
        (skipped.tagged, "already carrying the words in the tags"),
        (skipped.sidecar, "already with a lyrics file alongside"),
        (
            skipped.sidecar_unavailable,
            "whose lyrics destination could not be checked",
        ),
        (
            skipped.shared_destination,
            "sharing a lyrics destination with another audio file",
        ),
        (
            skipped.unaskable,
            "with no artist, title or current audio source to ask about",
        ),
    ] {
        if count > 0 {
            println!(
                "  {}",
                ui::dim(&format!("{} {why}", ui::plural(count, "track")))
            );
        }
    }
}

#[cfg(test)]
#[path = "lyrics_tests.rs"]
mod tests;
