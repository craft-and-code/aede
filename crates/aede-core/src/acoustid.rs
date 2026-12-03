//! AcoustID: what a recording is, asked of its sound.
//!
//! Deliberately **no network**, like [`crate::musicbrainz`] and
//! [`crate::coverart`]: this module builds the address to ask and reads the
//! answer somebody else fetched. Reaching it is the client's job.
//!
//! # What it answers, and what it cannot
//!
//! Shown a fingerprint and a length, AcoustID answers with **recordings** —
//! MusicBrainz recording identifiers, with a score saying how sure it is. A
//! recording is a performance, not a release: the same recording appears on an
//! album, a compilation and a deluxe reissue, so the answer identifies *what
//! is playing* and not *which pressing this file was ripped from*.
//!
//! That is the right answer for the question this feature exists to ask —
//! "what is this untagged file?" — and the wrong one for "which edition do I
//! own", which the tags answer better than any fingerprint could.
//!
//! # The score is kept, and it is not a certainty
//!
//! Everything here arrives as [`crate::sources::Confidence::Matched`], never
//! `Identified`. A fingerprint match is a strong guess about a performance and
//! is wrong in ways that are easy to picture: two masterings of one recording
//! fingerprint alike, a live version and its studio original sometimes do, and
//! a silent or very short track matches a great deal. The score comes back
//! with the record so that a reader can see what they are being told.
//!
//! # It identifies; it never corrects
//!
//! This module never writes tags. Ordinary enrichment retains these claims
//! beside local metadata. The explicit administrator tag editor can present
//! candidates and stage human-chosen proposals through its separate reviewed
//! writer; a fingerprint result cannot authorize publication.

use crate::json::Json;
use crate::url::encode_component;

/// The name records from this service carry in `sources.json`.
pub const SOURCE: &str = "acoustid";

/// Base address of the lookup endpoint.
pub const WEB_SERVICE: &str = "https://api.acoustid.org/v2/lookup";

/// The environment variable holding the application key.
///
/// AcoustID requires one and Aède ships none, for a reason worth stating:
/// a key baked into an open-source binary is a key every copy of the program
/// shares, and the quota with it. Registering takes a minute and the key is
/// free — [`no_key`] says where.
pub const KEY_VARIABLE: &str = "AEDE_ACOUSTID_KEY";

/// The key this machine holds, when it holds one.
///
/// **Read once, at the edge, and carried in.** It used to be read inside the
/// pass, from the process environment — which made the pass untestable by
/// construction: the environment is one variable shared by every thread, and
/// `cargo test` runs tests on threads. Four tests set and unset it around each
/// other, and which one won depended on the interleaving: green on a machine
/// with no key, red on a machine that had one. A value a function reads from
/// the process rather than from its caller cannot be given to it.
///
/// The trimming and the empty check live here rather than at the call site, so
/// that `AEDE_ACOUSTID_KEY=""` and no variable at all mean the same thing
/// wherever the question is asked.
pub fn key() -> Option<String> {
    std::env::var(KEY_VARIABLE)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The minimum recommended wait between two AcoustID requests.
///
/// The service asks for no more than three per second. A 350 ms interval stays
/// under that limit; the CLI currently uses the slower shared MusicBrainz
/// throttle so a combined fetch remains safe for every service it reaches.
pub const REQUEST_INTERVAL: std::time::Duration = std::time::Duration::from_millis(350);

/// What the answer must contain to be worth parsing.
///
/// Without `meta` the service answers with its own track identifiers and
/// nothing else — true, useless, and indistinguishable at a glance from a
/// full answer. `recordings` brings the MusicBrainz identifier, the title and
/// the artists; `releasegroups` brings the album, which is what makes the
/// answer readable next to a tag.
const META: &str = "recordings+releasegroups";

/// Where to ask about one fingerprint.
///
/// The fingerprint is base64 and carries `+` and `/`, both of which mean
/// something else in a query string, so it is escaped — a fingerprint sent raw
/// comes back as "not found" for a file the service knows perfectly well.
pub fn lookup_url(key: &str, fingerprint: &str, seconds: u32) -> String {
    format!(
        "{WEB_SERVICE}?client={}&meta={META}&duration={seconds}&fingerprint={}",
        encode_component(key),
        encode_component(fingerprint)
    )
}

/// Internal cache identity for the exact duration and fingerprint submitted.
///
/// MD5 is used only to avoid retaining a second copy of the long fingerprint;
/// this key does not authenticate data or establish recording identity.
pub fn query_key(fingerprint: &str, seconds: u32) -> String {
    use md5::{Digest, Md5};

    let mut digest = Md5::new();
    digest.update(b"aede-acoustid-query-v1\0");
    digest.update(seconds.to_le_bytes());
    digest.update(fingerprint.as_bytes());
    format!("v1:{:x}", digest.finalize())
}

/// What the service says one file is.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// The MusicBrainz **recording** identifier — a performance, not a release.
    pub recording: String,
    /// How sure the service is, from 0 to 1, as it stated it.
    pub score: f64,
    /// The recording's title, when the answer carries one.
    pub title: Option<String>,
    /// The artists credited, in the order given.
    pub artists: Vec<String>,
    /// A release group the recording appears on, when one is named.
    ///
    /// One of possibly many, and it is not "the album this file came from":
    /// a recording sits on the original, the compilation and the reissue
    /// alike. It is here to make the answer readable, not to be believed
    /// over a tag.
    pub album: Option<String>,
}

/// The best thing the service said, or nothing.
///
/// **Highest score wins, and a result with no recording is not an answer.**
/// The service replies with its own track identifiers even when it knows
/// nothing else about them, and a caller that took the first result would file
/// a record naming a track nobody can look up.
///
/// Ties are broken by the recording identifier so that two runs over an
/// unchanged file answer the same thing — a match that changes between runs
/// cannot be compared with the one stored last time.
/// Malformed statuses and absent, non-finite or out-of-range scores cannot
/// identify a recording. No service failure is returned as a match.
pub fn best(response: &Json) -> Option<Heard> {
    candidates(response).into_iter().next()
}

/// All distinct recording candidates with usable MusicBrainz UUIDs, ranked by score and identity.
/// The caller must retain user choice: one fingerprint does not identify an edition.
pub fn candidates(response: &Json) -> Vec<Heard> {
    if response.get("status").and_then(Json::as_str) != Some("ok") {
        return Vec::new();
    }
    let mut found = std::collections::BTreeMap::<String, Heard>::new();
    for result in response
        .get("results")
        .and_then(Json::as_arr)
        .into_iter()
        .flatten()
    {
        let Some(score) = result
            .field_f64("score")
            .filter(|s| s.is_finite() && (0.0..=1.0).contains(s))
        else {
            continue;
        };
        for recording in result
            .get("recordings")
            .and_then(Json::as_arr)
            .into_iter()
            .flatten()
        {
            let Some(id) = recording
                .field_str("id")
                .filter(|id| crate::musicbrainz::valid_id(id))
            else {
                continue;
            };
            let key = id.to_ascii_lowercase();
            if found.get(&key).is_some_and(|old| old.score >= score) {
                continue;
            }
            found.insert(
                key,
                Heard {
                    recording: id,
                    score,
                    title: recording.field_str("title").filter(|s| !s.is_empty()),
                    artists: recording
                        .get("artists")
                        .and_then(Json::as_arr)
                        .into_iter()
                        .flatten()
                        .filter_map(|a| a.field_str("name").filter(|s| !s.is_empty()))
                        .collect(),
                    album: recording
                        .get("releasegroups")
                        .and_then(Json::as_arr)
                        .and_then(|g| g.first())
                        .and_then(|g| g.field_str("title")),
                },
            );
        }
    }
    let mut values: Vec<_> = found.into_values().collect();
    // Stable score sorting retains the canonical UUID order supplied by the map.
    values.sort_by(|a, b| b.score.total_cmp(&a.score));
    values
}

/// `true` when the service reported a failure rather than an empty answer.
///
/// `status` is `ok` or `error`, and an error carries a message worth showing —
/// a bad key answers `200 OK` with `"status": "error"`, which a client
/// reading only the HTTP code would file as "this file is unknown" for every
/// file in the library.
/// Only `ok` with a result array is a successful lookup; an empty array is a
/// genuine miss, while a missing or malformed array is a failed answer.
/// Recording metadata is optional, but a present recording table must contain
/// valid MusicBrainz recording UUIDs. An unreadable table is not a negative identification.
pub fn refused(response: &Json) -> Option<String> {
    match response.field_str("status").as_deref() {
        Some("ok") => {
            let Some(results) = response.get("results").and_then(Json::as_arr) else {
                return Some("the service returned no valid results array".to_string());
            };
            if results.iter().any(|result| {
                result
                    .get("id")
                    .and_then(Json::as_str)
                    .is_none_or(|id| id.trim().is_empty())
                    || result
                        .field_f64("score")
                        .is_none_or(|score| !score.is_finite() || !(0.0..=1.0).contains(&score))
            }) {
                Some(
                    "the service returned a result without a valid track identifier or score"
                        .to_string(),
                )
            } else if results.iter().any(|result| {
                result.get("recordings").is_some_and(|recordings| {
                    recordings.as_arr().is_none_or(|recordings| {
                        recordings.iter().any(|recording| {
                            recording
                                .get("id")
                                .and_then(Json::as_str)
                                .is_none_or(|id| !crate::musicbrainz::valid_id(id))
                        })
                    })
                })
            }) {
                Some("the service returned invalid recording metadata".to_string())
            } else {
                None
            }
        }
        _ => Some(
            response
                .get("error")
                .and_then(|e| e.field_str("message"))
                .unwrap_or_else(|| "the service did not say it was ok".to_string()),
        ),
    }
}

/// What to tell somebody who has no application key.
///
/// The address is given, and so is the reason there is no key in the program:
/// a reader who is told to "set AEDE_ACOUSTID_KEY" and nothing else has been
/// handed a chore with no explanation.
pub fn no_key() -> String {
    format!(
        "\
Identifying by sound needs an AcoustID application key, and none is set.

AcoustID is free and asks every program using it to register, so that a
misbehaving one can be stopped without stopping everyone. Aède ships no key
of its own on purpose: a key inside an open-source program is a key every
copy shares, and the quota with it.

  1. Register at https://acoustid.org/new-application
  2. export {KEY_VARIABLE}=<the key it gives you>

Nothing else in Aède needs it."
    )
}

#[cfg(test)]
#[path = "acoustid_tests.rs"]
mod tests;
