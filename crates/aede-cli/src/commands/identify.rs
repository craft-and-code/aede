//! `fetch --identify`: ask AcoustID what the fingerprinted files are.
//!
//! The network half of identifying by sound. `aede fingerprint` decodes and
//! computes; this asks and stores. The split is the one `aede extract` and
//! `fetch --covers` already have, for a reason sharper here: decoding is
//! minutes of work over a library and asking is one small request per file, so
//! a network pass that failed halfway would otherwise have to decode
//! everything again to be retried.
//!
//! # It identifies. It does not correct.
//!
//! What comes back is filed **beside** the tags, in the attributed layer, and
//! shown next to them by `aede sources`. This pass never writes tags. The
//! separate administrator tag editor can stage human-chosen proposals through
//! its reviewed writer; a fingerprint match cannot authorize publication.
//!
//! That is not a limitation to apologise for. A fingerprint match is a strong
//! guess and is wrong in ways that are easy to picture — two masterings of one
//! recording fingerprint alike — so a program that rewrote tags on the
//! strength of one would be trading a library nobody has checked for a library
//! nobody *can* check.
//!
//! # A recording, not a release
//!
//! AcoustID answers what is playing. The same performance sits on the album,
//! the compilation and the reissue, so the answer names the track and says
//! nothing about which pressing this file came from — which the tags answer
//! better than any fingerprint could.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::model::{Catalog, EntityKind};
use aede_core::sources::{self, Confidence, Facts, SourceRecord, TrackFacts};
use aede_core::user::{EntityRef, PlaybackSource};
use aede_core::{acoustid, clock};

use crate::ui;

use super::Res;
use super::fetch::{Ask, Refusal, defer, queue, request_with_backoff};

fn private_refusal(why: Refusal, secrets: &[String]) -> Refusal {
    match why {
        Refusal::Unreachable(detail) => {
            Refusal::Unreachable(super::secret_output::redact(detail, secrets))
        }
        Refusal::UnreadableResponse(detail) => {
            Refusal::UnreadableResponse(super::secret_output::redact(detail, secrets))
        }
        Refusal::Failed(detail) => Refusal::Failed(super::secret_output::redact(detail, secrets)),
        other => other,
    }
}

/// A file to ask about, and what to ask with.
struct Target {
    entity: EntityRef,
    path: String,
    source: PlaybackSource,
    fingerprint: aede_core::fingerprint::Fingerprint,
    query: String,
}

/// What the pass would do, and why it would leave the rest alone.
struct Survey {
    targets: Vec<Target>,
    /// Skipped: no fingerprint has been computed for this file.
    no_fingerprint: usize,
    /// Skipped: the service was already asked about it.
    asked: usize,
    /// A physical-file fingerprint does not measure a selected image track.
    shared_source: usize,
}

/// The pass.
pub fn run(
    catalog: &Catalog,
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    held: &mut sources::Sources,
    path: &std::path::Path,
    asked: &super::fetch::Asked,
) -> Res {
    let survey = survey(catalog, held, asked.names, asked.scope, asked.again);
    println!("{}", ui::section("Identify"));
    skipped(&survey);
    if survey.targets.is_empty() {
        super::fetch::print_nothing_to_ask(asked);
        return Ok(());
    }

    // Fetch shares the MusicBrainz throttle across passes, even when this
    // service permits requests more frequently.
    let total_ms =
        survey.targets.len() as u64 * aede_core::musicbrainz::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {}, one request each, about {}",
        ui::plural(survey.targets.len(), "file"),
        ui::long_duration(total_ms)
    );
    println!(
        "  {}",
        ui::dim(
            "what comes back is stored beside your tags and never written into \
             a file: aede sources shows the two side by side"
        )
    );
    if super::fetch::asked_nothing(
        asked,
        &survey
            .targets
            .iter()
            .map(|t| t.path.clone())
            .collect::<Vec<_>>(),
    ) {
        return Ok(());
    }
    // Only a live lookup needs an application key. Fetch reads it once so
    // the pass can also run with a fake transport and independent credentials.
    let key = asked.key.as_deref().ok_or_else(acoustid::no_key)?;
    let user_key = asked.acoustid_user_key.as_deref();
    let secrets: Vec<_> = std::iter::once(key)
        .chain(user_key)
        .map(str::to_owned)
        .collect();

    let (mut named, mut unknown, mut failed) = (0usize, 0usize, 0usize);
    let mut invalid_response = None;
    let mut pending = queue(&survey.targets);
    let mut done = 0usize;
    let total = survey.targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        let Some(before) = std::fs::metadata(&target.path)
            .ok()
            .filter(|metadata| target.source.matches_metadata(metadata))
        else {
            failed += 1;
            done += 1;
            super::fetch::report_failed(
                &target.path,
                &"file changed or is unavailable; run aede scan before identifying it",
            );
            continue;
        };

        let lookup = acoustid::Lookup::new(
            key,
            user_key,
            &target.fingerprint.data,
            target.fingerprint.seconds,
        );
        let answer = match request_with_backoff(|| transport.acoustid_lookup(&lookup), backoff)
            .map_err(|why| private_refusal(why, &secrets))
        {
            Ok(answer) => answer,
            Err(why @ Refusal::AuthorizationRejected(_)) => {
                println!();
                return Err(format!("AcoustID refused: {why}. Check the configured key.").into());
            }
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(why) if defer(&mut pending, target, retried, &why) => {
                continue;
            }
            Err(why) => {
                if let Refusal::UnreadableResponse(reason) = &why {
                    invalid_response.get_or_insert_with(|| reason.clone());
                }
                failed += 1;
                done += 1;
                super::fetch::report_failed(&target.path, &why);
                continue;
            }
        };

        let candidates = match acoustid::checked_candidates(&answer) {
            Ok(candidates) => candidates,
            // An explicit service refusal can apply to the entire batch.
            Err(acoustid::LookupFailure::Provider(refusal)) => {
                println!();
                let refusal = super::secret_output::redact(refusal, &secrets);
                return Err(format!("AcoustID refused: {refusal}").into());
            }
            Err(
                error @ (acoustid::LookupFailure::UserKeyRequired
                | acoustid::LookupFailure::InvalidApplicationKey
                | acoustid::LookupFailure::InvalidUserKey),
            ) => {
                println!();
                return Err(error.to_string().into());
            }
            Err(acoustid::LookupFailure::Malformed(reason)) => {
                invalid_response.get_or_insert_with(|| reason.to_owned());
                failed += 1;
                done += 1;
                super::fetch::report_failed(&target.path, &reason);
                continue;
            }
        };

        if !std::fs::metadata(&target.path).is_ok_and(|after| {
            after.is_file() && aede_core::scan::same_file_snapshot(&before, &after)
        }) {
            failed += 1;
            done += 1;
            super::fetch::report_failed(
                &target.path,
                &"file changed during identification; run aede scan before retrying",
            );
            continue;
        }

        match candidates.into_iter().next() {
            Some(heard) => {
                named += 1;
                store(held, target, Some(heard));
            }
            // Asked, and it does not know — an answer, and the one that stops
            // a second run asking again about a file nobody has submitted.
            None => {
                unknown += 1;
                store(held, target, None);
            }
        }
        sources::save(held, path)?;
        done += 1;
    }
    println!();

    println!(
        "{} {named} identified, {unknown} the service does not know, {failed} failed",
        ui::green("→")
    );
    if named > 0 {
        println!(
            "  {}",
            ui::dim("aede sources shows what it heard beside what your tags say")
        );
    }
    if let Some(reason) = invalid_response {
        return Err(format!("AcoustID returned an invalid answer: {reason}").into());
    }
    Ok(())
}

/// Files what the service answered, including when the answer was nothing.
///
/// `Matched`, never `Identified`, and that is not a formality: the file was
/// recognised by how it sounds, not named by an identifier its tags carried.
/// The confidence carries the score so that everything downstream can see how
/// good a guess it was.
fn store(held: &mut sources::Sources, target: &Target, heard: Option<acoustid::Heard>) {
    // The service states a fraction; a percentage is what a reader compares
    // and what stores without a float in it.
    let per_cent = heard
        .as_ref()
        .map(|h| (h.score.clamp(0.0, 1.0) * 100.0).round() as u8);
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: acoustid::SOURCE.to_string(),
        source_id: heard.as_ref().map(|h| h.recording.clone()),
        fetched_at: clock::now_seconds(),
        confidence: Confidence::matched(per_cent.unwrap_or(0)),
        facts: Facts::Track(TrackFacts {
            acoustid_query: Some(target.query.clone()),
            recording: heard.as_ref().map(|h| h.recording.clone()),
            score: per_cent,
            title: heard.as_ref().and_then(|h| h.title.clone()),
            artists: heard
                .as_ref()
                .map(|h| h.artists.clone())
                .unwrap_or_default(),
            album: heard.as_ref().and_then(|h| h.album.clone()),
            works: Vec::new(),
            ..Default::default()
        }),
    });
}

/// Sorts every file into one of the three.
fn survey(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    again: bool,
) -> Survey {
    let mut out = Survey {
        targets: Vec::new(),
        no_fingerprint: 0,
        asked: 0,
        shared_source: 0,
    };
    for track in &catalog.tracks {
        let Some(file) = catalog.file(track.file_id) else {
            continue;
        };
        if !scope.has_track(track.id) {
            continue;
        }
        if !wanted.is_empty() {
            let artist = super::main_track_artist(catalog, track.id).unwrap_or_default();
            let album = track
                .release_id
                .and_then(|id| catalog.release(id))
                .map(|release| release.title.as_str())
                .unwrap_or_default();
            if !super::fetch::reaches(wanted, &[&track.title, &file.path, &artist, album]) {
                continue;
            }
        }
        if track.sacd.is_some() || track.image_member.is_some() {
            out.shared_source += 1;
            continue;
        }
        let Some(fingerprint) = file.fingerprint.clone() else {
            out.no_fingerprint += 1;
            continue;
        };
        let Some(entity) = EntityRef::of(catalog, EntityKind::Track, track.id) else {
            continue;
        };
        let query = acoustid::query_key(&fingerprint.data, fingerprint.seconds);
        if !again
            && held.get(&entity, acoustid::SOURCE).is_some_and(|record| {
                matches!(&record.facts, Facts::Track(facts) if facts.acoustid_query.as_deref() == Some(query.as_str()))
            })
        {
            out.asked += 1;
            continue;
        }
        out.targets.push(Target {
            entity,
            path: file.path.clone(),
            source: PlaybackSource::from_catalog(catalog, file),
            fingerprint,
            query,
        });
    }
    out
}

/// Says what was left alone and why, whether or not there is work to do.
///
/// The line that matters is the first: a reader who runs this before
/// fingerprinting anything is told exactly which command comes first, on the
/// line where this one gives up.
fn skipped(survey: &Survey) {
    super::print_skipped_counts(
        &[(
            survey.shared_source,
            "needs its own acoustic measurement; a whole-file fingerprint cannot identify it",
            "need their own acoustic measurements; a whole-file fingerprint cannot identify them",
        )],
        "virtual track",
    );
    super::print_skipped_counts(
        &[
            (
                survey.no_fingerprint,
                "has no fingerprint yet: aede fingerprint computes one",
                "have no fingerprint yet: aede fingerprint computes them",
            ),
            (
                survey.asked,
                "was asked about already: --full asks again",
                "were asked about already: --full asks again",
            ),
        ],
        "file",
    );
}

/// How many files an `--identify` pass would ask about, if it ran now.
pub fn waiting(catalog: &Catalog, held: &sources::Sources) -> usize {
    survey(catalog, held, &[], &super::fetch::EVERYTHING, false)
        .targets
        .len()
}

#[cfg(test)]
#[path = "identify_tests.rs"]
mod tests;
