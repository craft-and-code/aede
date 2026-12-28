//! Catalogue-scoped orchestration only: EAC interpretation and checks live in Analyse.
use crate::{
    model::{Catalog, Release},
    user::EntityRef,
};
use flaccompagnon_core::eac::{self, Candidate};
use md5::Digest;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
};

/// Local directory for retained rip observations.
pub const DIRECTORY: &str = "eac";

/// Captured catalogue scope, including excluded-from-playback tracks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    reference: String,
    folders: BTreeSet<PathBuf>,
    files: Vec<(String, PathBuf, bool)>,
    roots: Vec<String>,
    excluded: Vec<String>,
}
/// One recognized EAC journal and its independently retained file checks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// Content-bound opaque identity, not a filesystem argument.
    pub id: String,
    /// Adjacent original log filename.
    pub name: String,
    /// Evidence parsed exclusively by FlacCompagnon Analyse.
    pub log: eac::Log,
    /// Explicit current-file observations, absent before verification.
    pub checks: Vec<eac::FileCheck>,
    /// Whole-CD coverage derived from exact original TOC, never rounded catalogue durations.
    #[serde(default)]
    pub coverage: Vec<Coverage>,
    /// Recognized but unreadable/unsupported original journal; never a clean extraction.
    pub error: Option<String>,
}
/// Independent current-file coverage for one original disc/session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Coverage {
    /// Session index.
    pub session: usize,
    /// Number of original TOC tracks, not just extracted tracks.
    pub tracks: usize,
    /// Matched, fully compared original PCM files.
    pub compared: usize,
    /// matched, different, partial, unsupported or unchecked.
    pub status: String,
    /// Original track numbers without a current comparable file.
    pub missing: Vec<u32>,
}
fn coverage(log: &eac::Log, checks: &[eac::FileCheck]) -> Vec<Coverage> {
    log.sessions
        .iter()
        .enumerate()
        .map(|(session, s)| {
            let valid = !s.range
                && !s.toc.is_empty()
                && s.toc.len() <= 99
                && s.toc
                    .iter()
                    .enumerate()
                    .all(|(i, t)| t.number as usize == i + 1 && t.frames().is_some())
                && s.toc
                    .windows(2)
                    .all(|pair| pair[0].end_sector.checked_add(1) == Some(pair[1].start_sector));
            let rows: Vec<_> = checks.iter().filter(|c| c.session == session).collect();
            let compared = rows
                .iter()
                .filter(|c| matches!(c.audio_crc, eac::Status::Match | eac::Status::Mismatch))
                .count();
            let missing = s
                .toc
                .iter()
                .filter(|t| {
                    !rows.iter().any(|c| {
                        c.track == t.number
                            && matches!(c.audio_crc, eac::Status::Match | eac::Status::Mismatch)
                    })
                })
                .map(|t| t.number)
                .collect::<Vec<_>>();
            let status = if !valid {
                "unsupported"
            } else if rows.is_empty() {
                "unchecked"
            } else if !missing.is_empty() || s.tracks.len() != s.toc.len() {
                "partial"
            } else if rows
                .iter()
                .any(|c| !matches!(c.audio_crc, eac::Status::Match))
            {
                "different"
            } else {
                "matched"
            };
            Coverage {
                session,
                tracks: s.toc.len(),
                compared,
                status: status.into(),
                missing,
            }
        })
        .collect()
}
/// Shared album response. An empty journal list should not produce a UI section.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    /// Selected exact catalogue edition.
    pub reference: String,
    /// Recognized EAC journals only.
    pub logs: Vec<Entry>,
    /// Last completed explicit verification time.
    pub checked_at: Option<u64>,
    /// False after any selected file/log changes or becomes unavailable.
    pub current: bool,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    stamps: Vec<String>,
    report: Report,
}
/// Collect only original references, not bulky original log text, for portable backups.
pub(crate) fn references(
    data: &Path,
) -> Result<BTreeMap<String, BTreeMap<String, eac_digest::FileDigest>>, String> {
    let directory = data.join(DIRECTORY);
    let metadata = match fs::symlink_metadata(&directory) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.to_string()),
        Ok(m) => m,
    };
    if !metadata.is_dir() {
        return Err("EAC evidence folder is not an ordinary directory".into());
    }
    let mut result = BTreeMap::<String, BTreeMap<String, eac_digest::FileDigest>>::new();
    for (index, entry) in fs::read_dir(&directory)
        .map_err(|e| e.to_string())?
        .enumerate()
    {
        if index >= 50_000 {
            return Err("too many retained rip observations".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else {
            continue;
        };
        if path.extension().is_none_or(|v| v != "json")
            || stem.len() != 32
            || !stem.bytes().all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        let mut bytes = Vec::new();
        crate::tags::bytes::open_regular(&path)
            .map_err(|e| e.to_string())?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("retained rip observation exceeds 16 MiB".into());
        }
        let saved: Saved =
            serde_json::from_slice(&bytes).map_err(|_| "unreadable retained rip reference")?;
        if saved.version != 1 {
            return Err("unsupported retained rip reference version".into());
        }
        let tracks = result.entry(saved.report.reference).or_default();
        for check in saved.report.logs.into_iter().flat_map(|entry| entry.checks) {
            if let (Some(id), Some(digest)) = (check.id, check.reference_digest) {
                if tracks.get(&id).is_some_and(|held| held != &digest) {
                    return Err("conflicting retained rip references".into());
                }
                tracks.insert(id, digest);
            }
        }
    }
    result.retain(|_, tracks| !tracks.is_empty());
    Ok(result)
}
use flaccompagnon_core::hash as eac_digest;
fn key(value: impl Hash) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    format!("{:016x}", h.finish())
}
use crate::integrity_sources::stamp;
impl Source {
    /// Capture every physical album source, without applying personal playback exclusions.
    pub fn new(catalog: &Catalog, release: &Release) -> Result<Self, String> {
        let mut folders = BTreeSet::new();
        if !release.folder.is_empty() {
            folders.insert(PathBuf::from(&release.folder));
        }
        let mut files = Vec::new();
        for id in &release.track_ids {
            let track = catalog.track(*id).ok_or("missing track")?;
            let file = catalog.file_of_track(track).ok_or("missing file")?;
            let path = PathBuf::from(&file.path);
            if let Some(parent) = path.parent() {
                folders.insert(parent.to_owned());
            }
            let id = EntityRef::of(catalog, crate::model::EntityKind::Track, *id)
                .ok_or("missing track identity")?
                .to_token();
            files.push((
                id,
                path,
                track.image_member.is_some() || track.sacd.is_some(),
            ));
        }
        if folders.len() > 64 || files.len() > 2048 {
            return Err("EAC album exceeds source bounds".into());
        }
        Ok(Self {
            reference: EntityRef::of(catalog, crate::model::EntityKind::Release, release.id)
                .ok_or("missing album identity")?
                .to_token(),
            folders,
            files,
            roots: catalog.roots.clone(),
            excluded: catalog.excluded.clone(),
        })
    }
    fn allowed(&self, path: &Path) -> bool {
        crate::integrity_sources::allowed(path, &self.roots, &self.excluded)
    }
    fn discover(&self) -> Result<Vec<(PathBuf, Entry)>, String> {
        let mut found = BTreeMap::new();
        let mut visited = BTreeSet::new();
        let mut bytes = 0;
        for folder in &self.folders {
            if !self.allowed(folder) {
                continue;
            }
            let canonical = folder.canonicalize().map_err(|e| e.to_string())?;
            if visited.contains(&canonical) {
                continue;
            }
            let entries = match fs::read_dir(folder) {
                Ok(v) => v,
                Err(_) => continue,
            };
            visited.insert(canonical);
            for (n, entry) in entries.enumerate() {
                if n >= 4096 {
                    return Err("EAC folder exceeds 4096 entries".into());
                }
                let entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path();
                if !path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("log"))
                    || !entry.file_type().is_ok_and(|k| k.is_file())
                    || !self.allowed(&path)
                {
                    continue;
                }
                let before = stamp(&path)?;
                let mut file =
                    crate::tags::bytes::open_regular(&path).map_err(|e| e.to_string())?;
                if !file.metadata().map_err(|e| e.to_string())?.is_file() {
                    return Err("EAC log is not regular".into());
                }
                let mut data = Vec::new();
                file.by_ref()
                    .take(4096)
                    .read_to_end(&mut data)
                    .map_err(|e| e.to_string())?;
                if !eac::recognizes(&data) {
                    continue;
                }
                file.by_ref()
                    .take((eac::MAX_LOG_BYTES + 1 - data.len()) as u64)
                    .read_to_end(&mut data)
                    .map_err(|e| e.to_string())?;
                if before != stamp(&path)? {
                    return Err("EAC log changed during reading".into());
                }
                // Ordinary application logs and undecodable unrelated logs do not create a panel.
                let (parsed, error) = match eac::parse(&data) {
                    Ok(v) => (v, None),
                    Err(_) => (
                        Some(eac::Log {
                            version: 1,
                            ripper: eac::Ripper::default(),
                            encoding: "unreadable".into(),
                            text: String::new(),
                            sessions: vec![],
                        }),
                        Some("EAC journal is unreadable or exceeds supported limits".into()),
                    ),
                };
                if let Some(log) = parsed {
                    bytes += data.len();
                    if bytes > 8 * eac::MAX_LOG_BYTES || found.len() >= 8 {
                        return Err("EAC album exceeds eight journals or 8 MiB".into());
                    }
                    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
                    let id = key((&canonical, &data));
                    found.insert(
                        canonical.clone(),
                        (
                            canonical,
                            Entry {
                                id,
                                name: entry.file_name().to_string_lossy().into_owned(),
                                log,
                                checks: vec![],
                                coverage: vec![],
                                error,
                            },
                        ),
                    );
                }
            }
        }
        Ok(found.into_values().collect())
    }
    fn cache(&self, data: &Path) -> PathBuf {
        data.join(DIRECTORY).join(format!(
            "{:x}.json",
            md5::Md5::digest(self.reference.as_bytes())
        ))
    }
    fn baselines(
        &self,
        references: &crate::integrity_store::Store,
    ) -> Result<BTreeMap<String, eac_digest::FileDigest>, String> {
        let mut held = references
            .rip_references
            .get(&self.reference)
            .cloned()
            .unwrap_or_default();
        for (id, path, virtual_track) in &self.files {
            if *virtual_track {
                continue;
            }
            if let Some(digest) = references
                .files
                .get(path.to_string_lossy().as_ref())
                .and_then(|s| s.reference.as_ref())
            {
                if held.get(id).is_some_and(|old| old != digest) {
                    return Err("conflicting file and rip integrity references".into());
                }
                held.entry(id.clone()).or_insert_with(|| digest.clone());
            }
        }
        Ok(held)
    }
    fn saved(
        &self,
        data: &Path,
        references: &crate::integrity_store::Store,
    ) -> Result<Option<Saved>, String> {
        let path = self.cache(data);
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let mut file = crate::tags::bytes::open_regular(&path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("EAC cache exceeds 16 MiB".into());
        }
        let saved: Saved = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if saved.version != 1 || saved.report.reference != self.reference {
            return Ok(None);
        }
        let baselines = self.baselines(references)?;
        for check in saved.report.logs.iter().flat_map(|e| &e.checks) {
            if let (Some(id), Some(digest)) = (&check.id, &check.reference_digest) {
                match baselines.get(id) {
                    Some(current) if current != digest => return Ok(None),
                    None if references.legacy_captured => return Ok(None),
                    _ => {}
                }
            }
        }
        Ok(Some(saved))
    }
    fn stamps(&self, logs: &[(PathBuf, Entry)]) -> Result<Vec<String>, String> {
        let mut stamps = self
            .files
            .iter()
            .map(|(_, p, _)| p)
            .chain(logs.iter().map(|(p, _)| p))
            .map(|p| {
                if self.allowed(p) {
                    stamp(p)
                } else {
                    Err("EAC source outside watched roots".into())
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        stamps.insert(
            0,
            key((&self.reference, &self.files, &self.roots, &self.excluded)),
        );
        Ok(stamps)
    }
    /// Inspect adjacent journals and cached results without decoding audio or changing files.
    pub fn inspect(&self, data: &Path) -> Result<Report, String> {
        let logs = self.discover()?;
        let mut report = Report {
            reference: self.reference.clone(),
            logs: logs.iter().map(|(_, e)| e.clone()).collect(),
            checked_at: None,
            current: false,
        };
        if report.logs.is_empty() {
            return Ok(report);
        }
        let references = crate::integrity_store::load(data)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let saved = self.saved(data, &references)?;
        if let Some(saved) = saved {
            report.current = self.stamps(&logs).is_ok_and(|now| now == saved.stamps)
                && saved
                    .report
                    .logs
                    .iter()
                    .map(|e| &e.id)
                    .eq(report.logs.iter().map(|e| &e.id));
            report.checked_at = saved.report.checked_at;
            for entry in &mut report.logs {
                if let Some(old) = saved.report.logs.iter().find(|e| e.id == entry.id) {
                    entry.checks = old.checks.clone();
                    entry.coverage = old.coverage.clone();
                }
            }
        }
        Ok(report)
    }
    /// Run explicit cancellable checks; atomically retain only a complete unchanged observation.
    /// Prior file fingerprints are kept as baselines, never silently replaced after a mismatch.
    pub fn verify(
        &self,
        data: &Path,
        cancelled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Report, String> {
        if cancelled() {
            return Err("EAC verification cancelled".into());
        }
        let _work = crate::integrity_run::work_lock(data)
            .map_err(|_| "integrity work is busy or unavailable")?;
        let logs = self.discover()?;
        if logs.iter().any(|(_, entry)| entry.error.is_some()) {
            return Err("an EAC journal is unreadable; no complete check was published".into());
        }
        if logs.is_empty() {
            return Err("no EAC journal is available".into());
        }
        let stamps = self.stamps(&logs)?;
        let references = crate::integrity_store::load(data)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let old = self.saved(data, &references)?;
        let retained_baselines = self.baselines(&references)?;
        let mut baselines = retained_baselines.clone();
        let local_baselines: BTreeMap<_, _> = old
            .as_ref()
            .into_iter()
            .flat_map(|s| &s.report.logs)
            .flat_map(|e| &e.checks)
            .filter_map(|c| Some((c.id.clone()?, c.reference_digest.clone()?)))
            .collect();
        for (id, digest) in local_baselines {
            baselines.entry(id).or_insert(digest);
        }
        let total: usize = logs
            .iter()
            .flat_map(|(_, e)| &e.log.sessions)
            .map(|s| s.tracks.len())
            .sum();
        let mut done = 0;
        let mut report = Report {
            reference: self.reference.clone(),
            logs: vec![],
            current: true,
            checked_at: Some(crate::clock::now_seconds()),
        };
        // Discovery returns physical paths for the logs. Match on the same
        // directory identity when a selected track was scanned through an alias.
        let parents = self
            .files
            .iter()
            .map(|(_, path, _)| {
                path.parent()
                    .ok_or("EAC track has no parent folder")?
                    .canonicalize()
                    .map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (path, mut entry) in logs.clone() {
            let parent = path.parent();
            let adjacent = parents
                .iter()
                .any(|folder| Some(folder.as_path()) == parent);
            let candidates: Vec<_> = self
                .files
                .iter()
                .zip(&parents)
                .filter(|(_, folder)| Some(folder.as_path()) == parent || !adjacent)
                .map(|((id, path, virtual_track), _)| Candidate {
                    id: id.clone(),
                    path: path.clone(),
                    virtual_track: *virtual_track,
                    baseline: baselines.get(id).cloned(),
                })
                .collect();
            entry.checks = eac::verify(&entry.log, &candidates, cancelled, &mut |n, _| {
                progress(done + n, total)
            })?;
            entry.coverage = coverage(&entry.log, &entry.checks);
            done += entry
                .log
                .sessions
                .iter()
                .map(|s| s.tracks.len())
                .sum::<usize>();
            report.logs.push(entry);
        }
        if cancelled() {
            return Err("EAC source changed or check cancelled".into());
        }
        let current_logs = self.discover()?;
        if cancelled()
            || !logs
                .iter()
                .map(|(_, entry)| &entry.id)
                .eq(current_logs.iter().map(|(_, entry)| &entry.id))
            || stamps != self.stamps(&current_logs)?
        {
            return Err("EAC source changed or check cancelled".into());
        }
        // References must survive cache eviction and travel with the main backup.
        // The metadata writer lock protects only publication, never audio decoding.
        let guard = crate::integrity_run::lock(data)?;
        if cancelled() {
            return Err("EAC verification cancelled".into());
        }
        let mut references = crate::integrity_store::load(data)
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| references.clone());
        if self.baselines(&references)? != retained_baselines {
            return Err("EAC integrity references changed; retry verification".into());
        }
        let tracks = references
            .rip_references
            .entry(self.reference.clone())
            .or_default();
        for check in report.logs.iter_mut().flat_map(|entry| &mut entry.checks) {
            if let (Some(id), Some(digest)) = (&check.id, &check.reference_digest) {
                let existed = tracks.contains_key(id);
                let held = tracks.entry(id.clone()).or_insert_with(|| digest.clone());
                check.reference_digest = Some(held.clone());
                if let Some(actual) = &check.file_digest
                    && existed
                {
                    check.baseline = if actual == held {
                        eac::Status::Match
                    } else {
                        eac::Status::Mismatch
                    };
                }
            }
        }
        crate::integrity_store::save(&references, data).map_err(|e| e.to_string())?;
        let directory = data.join(DIRECTORY);
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&Saved {
            version: 1,
            stamps,
            report: report.clone(),
        })
        .map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("EAC result exceeds 16 MiB".into());
        }
        crate::atomic_file::write(&self.cache(data), &bytes).map_err(|e| e.to_string())?;
        drop(guard);
        Ok(report)
    }
}
#[cfg(test)]
#[path = "rip_eac_tests.rs"]
mod tests;
