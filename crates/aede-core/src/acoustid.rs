//! AcoustID: what a recording is, asked of its sound.
//!
//! Deliberately **no network**, like [`crate::musicbrainz`] and
//! [`crate::coverart`]: this module prepares the lookup and reads the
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

/// The name records from this service carry in `sources.json`.
pub const SOURCE: &str = "acoustid";

/// Base address of the lookup endpoint.
pub const WEB_SERVICE: &str = "https://api.acoustid.org/v2/lookup";

/// The environment variable holding the application key.
///
/// AcoustID requires one and Aède ships none, for a reason worth stating:
/// a key baked into an open-source binary is a key every copy of the program
/// shares. If that key is disabled, lookups stop for all those copies.
/// See [`no_key`] to register an application key.
pub const KEY_VARIABLE: &str = "AEDE_ACOUSTID_KEY";

/// Environment variable holding the account's AcoustID user key.
pub const USER_KEY_VARIABLE: &str = "AEDE_ACOUSTID_USER_KEY";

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
    configured_key(KEY_VARIABLE)
}

/// Read the optional user key from the process environment.
pub fn user_key() -> Option<String> {
    configured_key(USER_KEY_VARIABLE)
}

fn configured_key(variable: &str) -> Option<String> {
    std::env::var(variable)
        .ok()
        .filter(|value| value.len() <= 1024 && !value.chars().any(char::is_control))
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
const META: &str = "recordings releasegroups";

/// An exact fingerprint lookup with credentials kept out of its URL and form body.
pub struct Lookup<'a> {
    application_key: &'a str,
    user_key: Option<&'a str>,
    fingerprint: &'a str,
    duration: String,
}

impl<'a> Lookup<'a> {
    /// Prepare a lookup. Omitting the user key retains the provider's legacy policy.
    pub fn new(
        application_key: &'a str,
        user_key: Option<&'a str>,
        fingerprint: &'a str,
        seconds: u32,
    ) -> Self {
        Self {
            application_key,
            user_key,
            fingerprint,
            duration: seconds.to_string(),
        }
    }

    /// Pass these raw values to the HTTP form encoder.
    pub fn fields(&self) -> [(&str, &str); 3] {
        [
            ("meta", META),
            ("duration", &self.duration),
            ("fingerprint", self.fingerprint),
        ]
    }

    /// Send only to the AcoustID endpoint and never follow a redirect with these headers.
    pub fn headers(&self) -> Vec<(&str, &str)> {
        let mut headers = vec![("Acoustid-App-Key", self.application_key)];
        if let Some(key) = self.user_key {
            headers.push(("Acoustid-User-Key", key));
        }
        headers
    }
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
    checked_candidates(response).unwrap_or_default()
}

/// A refused lookup, distinct from a successful empty result.
#[derive(Debug, PartialEq, Eq)]
pub enum LookupFailure {
    /// AcoustID explicitly refused the request.
    Provider(String),
    /// The provider does not recognize the application key.
    InvalidApplicationKey,
    /// The provider does not recognize the account key.
    InvalidUserKey,
    /// The provider requires a key identifying the listener's account.
    UserKeyRequired,
    /// The response cannot establish a candidate or an absence.
    Malformed(&'static str),
}

impl std::fmt::Display for LookupFailure {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider(message) => output.write_str(message),
            Self::InvalidApplicationKey => output.write_str("AcoustID refused the application key. Check AEDE_ACOUSTID_KEY or the AcoustID application key in Phémios."),
            Self::InvalidUserKey => output.write_str("AcoustID refused the user key. Check the key on https://acoustid.org/api-key and configure AEDE_ACOUSTID_USER_KEY or the AcoustID user key in Phémios."),
            Self::UserKeyRequired => output.write_str("AcoustID requires a user key. Copy it from https://acoustid.org/api-key and configure AEDE_ACOUSTID_USER_KEY or the AcoustID user key in Phémios."),
            Self::Malformed(message) => output.write_str(message),
        }
    }
}

/// Read a complete AcoustID response before publishing any evidence from it.
pub fn checked_candidates(response: &Json) -> Result<Vec<Heard>, LookupFailure> {
    match response.get("status").and_then(Json::as_str) {
        Some("ok") => {}
        Some("error") => {
            match response
                .get("error")
                .and_then(|error| error.field_u32("code"))
            {
                Some(4) => return Err(LookupFailure::InvalidApplicationKey),
                Some(6) => return Err(LookupFailure::InvalidUserKey),
                Some(21) => return Err(LookupFailure::UserKeyRequired),
                _ => {}
            }
            return Err(LookupFailure::Provider(
                response
                    .get("error")
                    .and_then(|error| error.field_str("message"))
                    .unwrap_or_else(|| "the service reported an error".into()),
            ));
        }
        _ => {
            return Err(LookupFailure::Malformed(
                "the service did not say it was ok",
            ));
        }
    };
    let results =
        response
            .get("results")
            .and_then(Json::as_arr)
            .ok_or(LookupFailure::Malformed(
                "the service returned no valid results array",
            ))?;
    let mut found = std::collections::BTreeMap::<String, Heard>::new();
    for result in results {
        let invalid_result = LookupFailure::Malformed(
            "the service returned a result without a valid track identifier or score",
        );
        if result
            .get("id")
            .and_then(Json::as_str)
            .is_none_or(|id| id.trim().is_empty())
        {
            return Err(invalid_result);
        }
        let score = result
            .field_f64("score")
            .filter(|s| s.is_finite() && (0.0..=1.0).contains(s))
            .ok_or(invalid_result)?;
        let recordings = match result.get("recordings") {
            None => &[],
            Some(value) => value.as_arr().ok_or(INVALID_RECORDING)?,
        };
        for recording in recordings {
            let id = recording
                .get("id")
                .and_then(Json::as_str)
                .filter(|id| crate::musicbrainz::valid_id(id))
                .ok_or(INVALID_RECORDING)?;
            let candidate = Heard {
                recording: id.to_owned(),
                score,
                title: optional_text(recording, "title")?.map(str::to_owned),
                artists: names_in(recording, "artists", "name")?
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                album: names_in(recording, "releasegroups", "title")?
                    .first()
                    .map(|title| (*title).to_owned()),
            };
            let key = crate::musicbrainz::id_key(id).into_owned();
            if found.get(&key).is_none_or(|previous| {
                candidate
                    .score
                    .total_cmp(&previous.score)
                    .then_with(|| metadata_fields(&candidate).cmp(&metadata_fields(previous)))
                    .then_with(|| candidate.title.cmp(&previous.title))
                    .then_with(|| candidate.artists.cmp(&previous.artists))
                    .then_with(|| candidate.album.cmp(&previous.album))
                    .then_with(|| candidate.recording.cmp(&previous.recording))
                    .is_gt()
            }) {
                found.insert(key, candidate);
            }
        }
    }
    let mut values: Vec<_> = found.into_values().collect();
    // Stable score sorting retains the canonical UUID order supplied by the map.
    values.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(values)
}

const INVALID_RECORDING: LookupFailure =
    LookupFailure::Malformed("the service returned invalid recording metadata");

fn optional_text<'a>(row: &'a Json, field: &str) -> Result<Option<&'a str>, LookupFailure> {
    let Some(value) = row.get(field).filter(|value| !matches!(value, Json::Null)) else {
        return Ok(None);
    };
    let text = value.as_str().ok_or(INVALID_RECORDING)?;
    Ok((!text.trim().is_empty()).then_some(text))
}

fn names_in<'a>(
    recording: &'a Json,
    table: &str,
    field: &str,
) -> Result<Vec<&'a str>, LookupFailure> {
    let rows = match recording.get(table) {
        None | Some(Json::Null) => &[],
        Some(value) => value.as_arr().ok_or(INVALID_RECORDING)?,
    };
    let mut names = Vec::new();
    for row in rows {
        if !matches!(row, Json::Obj(_)) {
            return Err(INVALID_RECORDING);
        }
        names.extend(optional_text(row, field)?);
    }
    Ok(names)
}

fn metadata_fields(answer: &Heard) -> usize {
    usize::from(answer.title.is_some())
        + usize::from(!answer.artists.is_empty())
        + usize::from(answer.album.is_some())
}

/// The failure message for a refused or malformed lookup.
/// Use [`checked_candidates`] to distinguish failures when reading candidates.
pub fn refused(response: &Json) -> Option<String> {
    checked_candidates(response)
        .err()
        .map(|failure| failure.to_string())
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
copy shares. Disabling it would stop lookups for all those copies.

  1. Register at https://acoustid.org/new-application
  2. export {KEY_VARIABLE}=<the key it gives you>

Nothing else in Aède needs it."
    )
}

#[cfg(test)]
#[path = "acoustid_tests.rs"]
mod tests;
