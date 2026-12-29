//! Retained file references are user evidence, not a disposable decoder cache.
use crate::{json::Json, store::StoreError};
use flaccompagnon_core::hash::FileDigest;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 64 * 1024 * 1024;
/// A complete original-integer audio identity, never a perceptual fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcmIdentity {
    /// SHA-256 of interleaved source-scaled little-endian i32 samples.
    pub sha256: String,
    /// Original sample rate, channel count and valid precision remain part of equality.
    pub sample_rate: u32,
    /// Ordered channel count.
    pub channels: u16,
    /// Original valid integer precision.
    pub bits: u32,
    /// Complete decoded frame coverage.
    pub frames: u64,
}
/// Last explicit observation; absence of a digest is never a match.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Observation {
    /// Persistent run identity, independent from the process-local task number.
    pub run: u64,
    /// Completion time.
    pub at: u64,
    /// reference, unchanged, changed, missing, unreadable or unavailable.
    pub status: String,
    /// Current complete file fingerprints.
    pub digest: Option<FileDigest>,
    /// Opened source byte count.
    pub bytes: Option<u64>,
    /// Source identity for resumable work; not portable proof.
    pub stamp: Option<String>,
    /// Optional exact PCM comparison, only for the supported original integer decoder.
    pub pcm: Option<PcmIdentity>,
    /// measured, unsupported, error or not_requested; never silently imply PCM was checked.
    #[serde(default = "not_requested")]
    pub pcm_status: String,
    /// A fixed diagnostic code, not an arbitrary operating-system message.
    #[serde(default)]
    pub reason: Option<String>,
}
/// One physical file, even when a catalogue image supplies several virtual tracks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileState {
    /// First complete observation; never replaced by subsequent checks.
    pub reference: Option<FileDigest>,
    /// First reference creation time, not a claim about original-disc accuracy.
    pub reference_at: Option<u64>,
    /// Last explicit check.
    pub last: Observation,
}
/// Bounded run history and resumable checkpoint.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    /// Persistent run identity.
    pub id: u64,
    /// Exact catalogue source selection and requested check mode.
    pub selection: String,
    /// Include optional exact PCM hashing.
    pub audio: bool,
    /// Only establish missing references; existing references are counted as skipped.
    #[serde(default)]
    pub only_missing: bool,
    /// Start time.
    pub started_at: u64,
    /// End time; absent for an interrupted run.
    pub finished_at: Option<u64>,
    /// Last checkpoint's completed physical files.
    pub done: usize,
    /// Captured physical file count.
    pub total: usize,
    /// Whether a user cancelled this checkpointed run.
    pub cancelled: bool,
    /// Counts by observation status at this checkpoint.
    pub counts: BTreeMap<String, usize>,
}
fn not_requested() -> String {
    "not_requested".into()
}
/// Independently versioned, portable integrity evidence.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Store {
    /// All legacy EAC references have been retained, or explicitly superseded by restoration.
    /// Older stores default to false so their remaining legacy references can still migrate.
    #[serde(default)]
    pub legacy_captured: bool,
    /// Physical catalogue paths; restored paths are metadata, never arbitrary read requests.
    pub files: BTreeMap<String, FileState>,
    /// Original EAC references indexed by exact edition and track identities.
    pub rip_references: BTreeMap<String, BTreeMap<String, FileDigest>>,
    /// At most the latest 32 runs. Original file references are not pruned with history.
    pub runs: Vec<Run>,
}
/// Fixed metadata destination inside the Aède data folder.
pub fn path(data: &Path) -> PathBuf {
    data.join("integrity.json")
}
fn valid_digest(value: &FileDigest) -> bool {
    [(&value.sha256, 64), (&value.md5, 32), (&value.crc32, 8)]
        .iter()
        .all(|(s, n)| {
            s.len() == *n
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}
fn valid_text(value: &str) -> bool {
    valid_path_key(value) && !value.chars().any(char::is_control)
}

fn valid_path_key(value: &str) -> bool {
    // Catalogue paths and exact references can retain literal native whitespace.
    value.len() <= 32768 && crate::store::valid_file_path(value)
}
impl Store {
    /// Validate untrusted archives before accepting references or their bounds.
    pub fn validate(&self) -> Result<(), String> {
        if self.files.len() > 200_000 || self.rip_references.len() > 50_000 || self.runs.len() > 32
        {
            return Err("integrity evidence exceeds supported bounds".into());
        }
        for (path, entry) in &self.files {
            if !valid_path_key(path)
                || entry.reference.as_ref().is_some_and(|d| !valid_digest(d))
                || entry.last.digest.as_ref().is_some_and(|d| !valid_digest(d))
                || !matches!(
                    entry.last.status.as_str(),
                    "reference"
                        | "unchanged"
                        | "changed"
                        | "missing"
                        | "unreadable"
                        | "unavailable"
                )
            {
                return Err("invalid file integrity evidence".into());
            }
            let complete = matches!(
                entry.last.status.as_str(),
                "reference" | "unchanged" | "changed"
            );
            if complete != entry.last.digest.is_some()
                || complete != entry.last.stamp.is_some()
                || (complete && entry.reference.is_none())
                || entry.reference.is_none() && entry.reference_at.is_some()
                || entry.last.stamp.as_ref().is_some_and(|s| !valid_text(s))
                || !matches!(
                    entry.last.pcm_status.as_str(),
                    "measured" | "unsupported" | "error" | "not_requested"
                )
                || (entry.last.pcm_status == "measured") != entry.last.pcm.is_some()
                || entry
                    .last
                    .reason
                    .as_ref()
                    .is_some_and(|s| !matches!(s.as_str(), "reference_conflict" | "source_changed"))
                || (matches!(entry.last.status.as_str(), "reference" | "unchanged")
                    && entry.last.digest != entry.reference)
                || (entry.last.status == "changed" && entry.last.digest == entry.reference)
            {
                return Err("incoherent integrity observation".into());
            }
            if let Some(pcm) = &entry.last.pcm
                && (pcm.sha256.len() != 64
                    || !pcm
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    || pcm.sample_rate == 0
                    || !(1..=8).contains(&pcm.channels)
                    || ![16, 24, 32].contains(&pcm.bits))
            {
                return Err("invalid original PCM identity".into());
            }
        }
        for (album, tracks) in &self.rip_references {
            if !valid_path_key(album)
                || tracks.len() > 2048
                || tracks
                    .iter()
                    .any(|(id, d)| !valid_path_key(id) || !valid_digest(d))
            {
                return Err("invalid retained rip reference".into());
            }
        }
        if self.runs.iter().any(|r| {
            !valid_text(&r.selection)
                || r.done > r.total
                || r.total > 200_000
                || r.id > 9_007_199_254_740_991
                || r.counts.keys().any(|s| {
                    !matches!(
                        s.as_str(),
                        "reference"
                            | "unchanged"
                            | "changed"
                            | "missing"
                            | "unreadable"
                            | "unavailable"
                            | "skipped"
                    )
                })
                || r.counts.len() > 7
                || r.counts.values().try_fold(0usize, |n, v| n.checked_add(*v)) != Some(r.done)
        }) {
            return Err("invalid integrity run checkpoint".into());
        }
        Ok(())
    }
    /// Preserve current references while collecting legacy EAC observations for backup/migration.
    pub fn capture(data: &Path) -> Result<Option<Self>, StoreError> {
        let existing = load(data)?;
        let persisted = existing.is_some();
        let mut held = existing.unwrap_or_default();
        if !held.legacy_captured {
            let legacy = crate::rip_eac::references(data)
                .map_err(|e| StoreError::Io(std::io::Error::other(e)))?;
            for (album, tracks) in legacy {
                let destination = held.rip_references.entry(album).or_default();
                for (id, digest) in tracks {
                    if destination
                        .get(&id)
                        .is_some_and(|current| current != &digest)
                    {
                        return Err(StoreError::Invalid("conflicting retained rip reference"));
                    }
                    destination.entry(id).or_insert(digest);
                }
            }
            held.legacy_captured = true;
        }
        held.validate()
            .map_err(|_| StoreError::Invalid("invalid integrity evidence"))?;
        Ok((!held.files.is_empty()
            || !held.rip_references.is_empty()
            || !held.runs.is_empty()
            || persisted)
            .then_some(held))
    }
}
/// Read the bounded ordinary metadata file; corruption never means an empty reference set.
pub fn load(data: &Path) -> Result<Option<Store>, StoreError> {
    let path = path(data);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(m) if !m.is_file() => return Err(StoreError::Invalid("integrity store is not regular")),
        _ => {}
    }
    let mut file = crate::tags::bytes::open_regular(&path)
        .map_err(|e| StoreError::Io(std::io::Error::other(e.to_string())))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(StoreError::Invalid("integrity store exceeds 64 MiB"));
    }
    let value = crate::json::parse_unique_keys(
        std::str::from_utf8(&bytes).map_err(|_| StoreError::Invalid("invalid integrity UTF-8"))?,
    )
    .map_err(StoreError::Parse)?;
    decode(&value).map(Some)
}
/// Serialize references unchanged into an independently versioned document.
pub fn to_json(held: &Store) -> Result<Json, StoreError> {
    crate::json::parse(&encode(held)?).map_err(StoreError::Parse)
}

fn encode(held: &Store) -> Result<String, StoreError> {
    held.validate()
        .map_err(|_| StoreError::Invalid("invalid integrity evidence"))?;
    let mut value = serde_json::to_value(held)
        .map_err(|_| StoreError::Invalid("invalid integrity evidence"))?;
    value["format_version"] = 1u32.into();
    let bytes = value.to_string();
    if bytes.len() > MAX_BYTES {
        return Err(StoreError::Invalid("integrity evidence exceeds 64 MiB"));
    }
    Ok(bytes)
}
/// Parse a portable reference document and require that it fit the persistent store.
pub fn from_json(value: &Json) -> Result<Store, StoreError> {
    let held = decode(value)?;
    encode(&held)?;
    Ok(held)
}

fn decode(value: &Json) -> Result<Store, StoreError> {
    if value.field_u32("format_version") != Some(1) {
        return Err(StoreError::Invalid(
            "unsupported integrity evidence version",
        ));
    }
    let mut raw: serde_json::Value = serde_json::from_str(&value.to_string_compact())
        .map_err(|_| StoreError::Invalid("invalid integrity evidence"))?;
    raw.as_object_mut()
        .ok_or(StoreError::Invalid("invalid integrity evidence"))?
        .remove("format_version");
    let held: Store = serde_json::from_value(raw)
        .map_err(|_| StoreError::Invalid("invalid integrity evidence"))?;
    held.validate()
        .map_err(|_| StoreError::Invalid("invalid integrity evidence"))?;
    Ok(held)
}
/// Publish only under the caller's short data writer lock.
pub fn save(held: &Store, data: &Path) -> Result<(), StoreError> {
    crate::atomic_file::write(&path(data), encode(held)?.as_bytes())?;
    Ok(())
}

#[cfg(test)]
#[path = "integrity_store_tests.rs"]
mod tests;
