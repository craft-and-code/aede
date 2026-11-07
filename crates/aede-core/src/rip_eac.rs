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
    time::UNIX_EPOCH,
};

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
    /// Recognized but unreadable/unsupported original journal; never a clean extraction.
    pub error: Option<String>,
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
fn key(value: impl Hash) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    format!("{:016x}", h.finish())
}
fn stamp(path: &Path) -> Result<String, String> {
    let m = fs::symlink_metadata(path).map_err(|_| "EAC source unavailable")?;
    if !m.is_file() {
        return Err("EAC source must be a regular file".into());
    }
    let modified = m
        .modified()
        .map_err(|e| e.to_string())?
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{}:{}", m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
    };
    #[cfg(not(unix))]
    let identity = format!("{:?}", m.created().ok());
    Ok(key((path, m.len(), modified, identity)))
}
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
        let Ok(canonical) = path.canonicalize() else {
            return false;
        };
        self.roots.iter().any(|p| {
            Path::new(p)
                .canonicalize()
                .is_ok_and(|r| canonical.starts_with(r))
        }) && !self.excluded.iter().any(|p| {
            path.starts_with(p)
                || Path::new(p)
                    .canonicalize()
                    .is_ok_and(|r| canonical.starts_with(r))
        })
    }
    fn discover(&self) -> Result<Vec<(PathBuf, Entry)>, String> {
        let mut found = BTreeMap::new();
        let mut bytes = 0;
        for folder in &self.folders {
            if !self.allowed(folder) {
                continue;
            }
            let entries = match fs::read_dir(folder) {
                Ok(v) => v,
                Err(_) => continue,
            };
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
        data.join("eac").join(format!(
            "{:x}.json",
            md5::Md5::digest(self.reference.as_bytes())
        ))
    }
    fn saved(&self, data: &Path) -> Result<Option<Saved>, String> {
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
        let saved = self.saved(data)?;
        let mut report = Report {
            reference: self.reference.clone(),
            logs: logs.iter().map(|(_, e)| e.clone()).collect(),
            checked_at: None,
            current: false,
        };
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
        let logs = self.discover()?;
        if logs.iter().any(|(_, entry)| entry.error.is_some()) {
            return Err("an EAC journal is unreadable; no complete check was published".into());
        }
        if logs.is_empty() {
            return Err("no EAC journal is available".into());
        }
        let stamps = self.stamps(&logs)?;
        let old = self.saved(data)?;
        let baselines: BTreeMap<_, _> = old
            .as_ref()
            .into_iter()
            .flat_map(|s| &s.report.logs)
            .flat_map(|e| &e.checks)
            .filter_map(|c| Some((c.id.clone()?, c.reference_digest.clone()?)))
            .collect();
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
        for (path, mut entry) in logs.clone() {
            let adjacent = self
                .files
                .iter()
                .any(|(_, p, _)| path.parent() == p.parent());
            let candidates: Vec<_> = self
                .files
                .iter()
                .filter(|(_, p, _)| path.parent() == p.parent() || !adjacent)
                .map(|(id, path, virtual_track)| Candidate {
                    id: id.clone(),
                    path: path.clone(),
                    virtual_track: *virtual_track,
                    baseline: baselines.get(id).cloned(),
                })
                .collect();
            entry.checks = eac::verify(&entry.log, &candidates, cancelled, &mut |n, _| {
                progress(done + n, total)
            })?;
            done += entry
                .log
                .sessions
                .iter()
                .map(|s| s.tracks.len())
                .sum::<usize>();
            report.logs.push(entry);
        }
        if cancelled() || stamps != self.stamps(&logs)? {
            return Err("EAC source changed or check cancelled".into());
        }
        let directory = data.join("eac");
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
        Ok(report)
    }
}
#[cfg(test)]
#[path = "rip_eac_tests.rs"]
mod tests;
