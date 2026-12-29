//! Catalogue-only physical selections and shared source-change evidence.
use crate::{
    integrity_store::Store,
    model::{Catalog, EntityKind},
    user::EntityRef,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
/// Public catalogue identity for one physical file; images are checked once.
#[derive(Clone, Debug, serde::Serialize)]
pub struct File {
    /// Opaque selection identity; never accepted as an arbitrary path.
    pub id: String,
    /// Administrator-visible physical catalogue path.
    pub path: String,
    /// Current local track, when the file still has a placement.
    pub reference: Option<String>,
    /// Track title or original basename.
    pub title: String,
}
/// Deterministic physical selection, retaining missing known sources under active roots.
#[derive(Clone, Debug)]
pub struct Selection {
    /// Ordered physical files, including personally playback-excluded tracks.
    pub files: Vec<File>,
    roots: Vec<String>,
    excluded: Vec<String>,
}
/// Stable opaque token, not a cryptographic file digest.
pub fn key(value: impl Hash) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    format!("{:016x}", h.finish())
}
/// Stronger source-change evidence than coarse catalogue size/mtime.
pub fn stamp(path: &Path) -> Result<String, String> {
    snapshot(path).map(|(stamp, _)| stamp)
}

pub(crate) fn snapshot(path: &Path) -> Result<(String, u64), String> {
    let m = std::fs::symlink_metadata(path).map_err(|_| "source unavailable")?;
    if !m.is_file() {
        return Err("source is not a regular file".into());
    }
    let modified = m
        .modified()
        .map_err(|e| e.to_string())?
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let bytes = m.len();
    Ok((
        key((path, bytes, modified, native_change_evidence(&m))),
        bytes,
    ))
}

/// Native identity and change metadata to supplement size and modification time.
pub fn native_change_evidence(m: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{}:{}", m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
    }
    #[cfg(not(unix))]
    {
        format!("{:?}", m.created().ok())
    }
}
pub(crate) fn allowed(path: &Path, roots: &[String], excluded: &[String]) -> bool {
    let Ok(canonical) = path.canonicalize() else {
        return false;
    };
    roots.iter().any(|p| {
        Path::new(p)
            .canonicalize()
            .is_ok_and(|r| canonical.starts_with(r))
    }) && !excluded.iter().any(|p| {
        path.starts_with(p)
            || Path::new(p)
                .canonicalize()
                .is_ok_and(|r| canonical.starts_with(r))
    })
}
impl Selection {
    /// Capture only catalogue files and earlier references still within watched, included roots.
    pub fn new(catalog: &Catalog, held: &Store) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        let mut tracks = BTreeMap::new();
        for track in &catalog.tracks {
            tracks.entry(track.file_id).or_insert(track);
        }
        for file in &catalog.files {
            let track = tracks.get(&file.id).copied();
            files.insert(
                file.path.clone(),
                File {
                    id: key(&file.path),
                    path: file.path.clone(),
                    reference: track
                        .and_then(|track| EntityRef::of(catalog, EntityKind::Track, track.id))
                        .map(|r| r.to_token()),
                    title: track
                        .map(|t| t.title.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            Path::new(&file.path)
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned()
                        }),
                },
            );
        }
        for path in held.files.keys() {
            if !catalog
                .roots
                .iter()
                .any(|root| Path::new(path).starts_with(root))
                || catalog
                    .excluded
                    .iter()
                    .any(|root| Path::new(path).starts_with(root))
            {
                continue;
            }
            files.entry(path.clone()).or_insert_with(|| File {
                id: key(path),
                path: path.clone(),
                reference: None,
                title: Path::new(path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            });
        }
        if files.len() > 200_000 {
            return Err("integrity selection exceeds 200000 physical files".into());
        }
        let files: Vec<_> = files
            .into_values()
            .filter(|f| {
                !catalog
                    .excluded
                    .iter()
                    .any(|p| Path::new(&f.path).starts_with(p))
            })
            .collect();
        if files.iter().map(|f| &f.id).collect::<BTreeSet<_>>().len() != files.len() {
            return Err("ambiguous integrity file identity".into());
        }
        Ok(Self {
            files,
            roots: catalog.roots.clone(),
            excluded: catalog.excluded.clone(),
        })
    }
    /// An exact source/mode binding for a checkpoint; file changes still require rechecking.
    pub fn revision(&self, audio: bool) -> String {
        key((
            self.files.iter().map(|f| &f.path).collect::<Vec<_>>(),
            &self.roots,
            &self.excluded,
            audio,
            1u32,
        ))
    }
    /// Fixed status for unavailable inputs; no unchecked restored pathname is opened.
    pub fn unavailable(&self, path: &Path) -> Option<&'static str> {
        if allowed(path, &self.roots, &self.excluded) {
            return None;
        }
        let root = self
            .roots
            .iter()
            .filter(|r| path.starts_with(r))
            .max_by_key(|r| r.len());
        let Some(root) = root else {
            return Some("unavailable");
        };
        if !PathBuf::from(root).is_dir() {
            return Some("unavailable");
        }
        Some(match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "missing",
            _ => "unreadable",
        })
    }
}
