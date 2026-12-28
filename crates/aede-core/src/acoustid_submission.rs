//! Fingerprints a listener chooses to add to AcoustID's public database.
//!
//! Like [`crate::acoustid`], this module opens no socket: it says which tracks may be offered, what
//! would be sent for them and what the service answered. Nothing here starts a submission.
//!
//! # What may be offered
//!
//! Only a track whose own file names a MusicBrainz recording, because a fingerprint without one
//! helps nobody. An AcoustID match is never used as that name: sending back the service's own guess
//! would turn it into evidence. A selection inside a shared image is left out, since a fingerprint
//! describes a whole file.
//!
//! # What is sent
//!
//! The fingerprint, the duration and the recording identifier. File names, paths, tags, notes and
//! listening history are never part of [`fields`].
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::fingerprint::Fingerprint;
use crate::json::Json;
use crate::model::{Catalog, EntityKind, Id};
use crate::sources::{Facts, Sources};
use crate::store::StoreError;
use crate::user::EntityRef;
use crate::{acoustid, musicbrainz};

/// Address receiving submissions.
pub const WEB_SERVICE: &str = "https://api.acoustid.org/v2/submit";

/// Seconds of audio described by a submitted fingerprint, the usual length for AcoustID.
/// The stored fingerprint covers the whole file and is not sent.
pub const FINGERPRINT_SECONDS: u32 = 120;

/// Most tracks accepted in one request.
pub const MAX_BATCH: usize = 10;

const VERSION: f64 = 1.0;

/// A track that may be offered, with the evidence a reader needs to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Track in the catalogue.
    pub track: Id,
    /// MusicBrainz recording named by the file.
    pub recording: String,
    /// Identity of this file's audio and recording in the [`Ledger`].
    pub key: String,
    /// Another recording AcoustID named for this audio. The tag may be wrong.
    pub disagrees: Option<String>,
}

/// The tracks that may be offered and how many are left out, by reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Survey {
    /// Tracks in catalogue order.
    pub candidates: Vec<Candidate>,
    /// Already accepted by the service.
    pub sent: usize,
    /// AcoustID already links this audio to the same recording.
    pub known: usize,
    /// No fingerprint has been computed.
    pub no_fingerprint: usize,
    /// The file names no MusicBrainz recording.
    pub no_recording: usize,
    /// Selected from an image or a file holding several tracks.
    pub shared_source: usize,
}

/// Sort the catalogue into offered and omitted tracks.
pub fn survey(catalog: &Catalog, sources: &Sources, ledger: &Ledger) -> Survey {
    let mut out = Survey::default();
    let mut files = HashSet::new();
    let shared: HashSet<Id> = catalog
        .tracks
        .iter()
        .filter(|track| !files.insert(track.file_id))
        .map(|track| track.file_id)
        .collect();
    let sent = ledger.keys();
    let mut offered = HashSet::new();
    for track in &catalog.tracks {
        let Some(file) = catalog.file(track.file_id) else {
            continue;
        };
        if track.sacd.is_some() || track.image_member.is_some() || shared.contains(&file.id) {
            out.shared_source += 1;
            continue;
        }
        let Some(recording) = track
            .mbid
            .as_deref()
            .map(str::trim)
            .filter(|id| musicbrainz::valid_id(id))
        else {
            out.no_recording += 1;
            continue;
        };
        let Some(fingerprint) = &file.fingerprint else {
            out.no_fingerprint += 1;
            continue;
        };
        let recording = musicbrainz::id_key(recording).into_owned();
        let query = acoustid::query_key(&fingerprint.data, fingerprint.seconds);
        let key = format!("{query}:{recording}");
        if sent.contains(key.as_str()) {
            out.sent += 1;
            continue;
        }
        let heard = heard(catalog, sources, track.id, &query);
        if heard.as_deref() == Some(recording.as_str()) {
            out.known += 1;
            continue;
        }
        // Copies of one file are a single contribution.
        if !offered.insert(key.clone()) {
            continue;
        }
        out.candidates.push(Candidate {
            track: track.id,
            recording,
            key,
            disagrees: heard,
        });
    }
    out
}

/// The recording AcoustID named for exactly this audio, when it was asked.
fn heard(catalog: &Catalog, sources: &Sources, track: Id, query: &str) -> Option<String> {
    let entity = EntityRef::of(catalog, EntityKind::Track, track)?;
    match &sources.get(&entity, acoustid::SOURCE)?.facts {
        Facts::Track(facts) if facts.acoustid_query.as_deref() == Some(query) => facts
            .recording
            .as_deref()
            .map(|id| musicbrainz::id_key(id).into_owned()),
        _ => None,
    }
}

/// Everything sent about the chosen files: duration, fingerprint and recording for each.
pub fn fields(items: &[(String, Fingerprint)]) -> Vec<(String, String)> {
    let mut fields = vec![
        ("format".into(), "json".into()),
        ("clientversion".into(), env!("CARGO_PKG_VERSION").into()),
    ];
    for (at, (recording, fingerprint)) in items.iter().enumerate() {
        fields.push((format!("duration.{at}"), fingerprint.seconds.to_string()));
        fields.push((format!("fingerprint.{at}"), fingerprint.data.clone()));
        fields.push((format!("mbid.{at}"), recording.clone()));
    }
    fields
}

/// Why nothing in a request was accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The application key is unknown to the service.
    ApplicationKey,
    /// The user key is missing, wrong or no longer valid.
    UserKey,
    /// Too many requests; the same tracks can be sent later.
    TooManyRequests,
    /// Another refusal, in the service's own words.
    Provider(String),
    /// The answer does not say what happened to the tracks.
    Malformed,
}

/// The submission number given to each of `count` tracks; `None` where the service named none.
/// A number means that the service took the track in, not that it has processed it.
pub fn accepted(status: u16, answer: &Json, count: usize) -> Result<Vec<Option<u64>>, Refusal> {
    if status == 429 {
        return Err(Refusal::TooManyRequests);
    }
    if status != 200 || answer.get("status").and_then(Json::as_str) != Some("ok") {
        return Err(refusal(answer));
    }
    let rows = answer
        .get("submissions")
        .and_then(Json::as_arr)
        .ok_or(Refusal::Malformed)?;
    let mut numbers = vec![None; count];
    for row in rows {
        let id = whole(row, "id").ok_or(Refusal::Malformed)?;
        // A single submission may be answered without its index.
        let at = match row.get("index") {
            None | Some(Json::Null) if count == 1 => 0,
            Some(Json::Str(text)) => text.parse().map_err(|_| Refusal::Malformed)?,
            _ => whole(row, "index")
                .and_then(|at| usize::try_from(at).ok())
                .ok_or(Refusal::Malformed)?,
        };
        *numbers.get_mut(at).ok_or(Refusal::Malformed)? = Some(id);
    }
    Ok(numbers)
}

/// What an AcoustID error answer means for the keys in use.
pub fn refusal(answer: &Json) -> Refusal {
    let Some(error) = answer.get("error") else {
        return Refusal::Malformed;
    };
    match whole(error, "code") {
        Some(4) => Refusal::ApplicationKey,
        // 21 is the documented answer to a lookup without a user key.
        Some(6 | 21) => Refusal::UserKey,
        Some(14) => Refusal::TooManyRequests,
        _ => error
            .field_str("message")
            .map_or(Refusal::Malformed, Refusal::Provider),
    }
}

fn whole(row: &Json, field: &str) -> Option<u64> {
    row.field_f64(field)
        .filter(|value| value.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(value))
        .map(|value| value as u64)
}

/// One accepted submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// See [`Candidate::key`].
    pub key: String,
    /// Number given by the service.
    pub submission: u64,
    /// When it was accepted, in seconds since the Unix epoch.
    pub at: u64,
}

/// What this installation has already contributed, so that nothing is sent twice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ledger {
    /// Accepted submissions, oldest first.
    pub sent: Vec<Sent>,
}

/// The ledger's place in a data directory.
pub fn ledger_path(data_dir: &Path) -> PathBuf {
    data_dir.join("acoustid-submissions.json")
}

impl Ledger {
    /// Keys already accepted.
    pub fn keys(&self) -> HashSet<&str> {
        self.sent.iter().map(|row| row.key.as_str()).collect()
    }

    /// Read the ledger. A missing file is empty; an unreadable one is an error, never replaced.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        let text = match crate::store::read_text(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        let invalid = || StoreError::Invalid("invalid AcoustID submission ledger");
        let value = crate::json::parse(&text).map_err(StoreError::Parse)?;
        if value.field_f64("version") != Some(VERSION) {
            return Err(invalid());
        }
        let rows = value
            .get("sent")
            .and_then(Json::as_arr)
            .ok_or_else(invalid)?;
        let sent = rows
            .iter()
            .map(|row| {
                Some(Sent {
                    key: row.field_str("key")?,
                    submission: whole(row, "submission")?,
                    at: whole(row, "at")?,
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(invalid)?;
        Ok(Self { sent })
    }

    /// Replace the ledger file completely.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let rows = self
            .sent
            .iter()
            .map(|row| {
                let mut value = Json::obj();
                value.set("key", row.key.as_str().into());
                value.set("submission", Json::Num(row.submission as f64));
                value.set("at", Json::Num(row.at as f64));
                value
            })
            .collect();
        let mut value = Json::obj();
        value.set("version", Json::Num(VERSION));
        value.set("sent", Json::Arr(rows));
        crate::atomic_file::write(path, value.to_string_compact().as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "acoustid_submission_tests.rs"]
mod tests;
