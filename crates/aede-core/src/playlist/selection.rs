//! Resolve inert playlist entries against catalog identities, without entry I/O.
use crate::model::{Catalog, Id};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

fn normalized(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    return None;
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    Some(result)
}

/// One current-catalogue path index shared by playback and bounded artwork inspection.
pub struct Index {
    paths: BTreeMap<PathBuf, Vec<Id>>,
    references: BTreeMap<String, Option<Id>>,
}
impl Index {
    /// Build without opening audio or following any playlist entry.
    pub fn new(catalog: &Catalog) -> Self {
        let mut paths: BTreeMap<PathBuf, Vec<Id>> = BTreeMap::new();
        let mut references = BTreeMap::new();
        for track in &catalog.tracks {
            if let Some(file) = catalog.file(track.file_id) {
                references
                    .entry(track.source_key(&file.path))
                    .and_modify(|id| *id = None)
                    .or_insert(Some(track.id));
                if let Some(path) = normalized(Path::new(&file.path)) {
                    paths.entry(path).or_default().push(track.id);
                }
            }
        }
        Self { paths, references }
    }
    /// Resolve a stored exact track reference without rescanning the catalogue per occurrence.
    pub fn reference(&self, reference: &crate::user::EntityRef) -> Option<Id> {
        (reference.kind == crate::model::EntityKind::Track)
            .then(|| self.references.get(&reference.key).copied().flatten())
            .flatten()
    }
    /// Preserve order and repetitions; refuse unknown, ambiguous, empty or URI entries wholly.
    pub fn resolve(&self, content: &str, parent: &Path) -> Result<Vec<Id>, String> {
        if content.len() > 8 * 1024 * 1024 || content.contains('\0') || !parent.is_absolute() {
            return Err("invalid or oversized M3U selection".into());
        }
        let mut tracks = Vec::new();
        for (index, entry) in super::entry_lines(content) {
            if tracks.len() >= 4096 {
                return Err("M3U selection exceeds 4096 tracks".into());
            }
            // Native paths may contain colons, but URI-shaped entries never become files.
            if entry.contains("://")
                || entry.starts_with("file:")
                || entry.chars().any(|ch| ch.is_control() && ch != '\t')
            {
                return Err(format!("M3U line {} is not a catalogued file", index + 1));
            }
            let path = normalized(&parent.join(entry))
                .ok_or_else(|| format!("invalid M3U path on line {}", index + 1))?;
            match self.paths.get(&path).map(Vec::as_slice) {
                Some([track]) => tracks.push(*track),
                _ => {
                    return Err(format!(
                        "M3U line {} has no unique catalogued track; synchronize the library",
                        index + 1
                    ));
                }
            }
        }
        if tracks.is_empty() {
            return Err("M3U selection is empty".into());
        }
        Ok(tracks)
    }
}
/// Resolve against current catalogue paths without file or network I/O.
pub fn resolve(catalog: &Catalog, content: &str, parent: &Path) -> Result<Vec<Id>, String> {
    Index::new(catalog).resolve(content, parent)
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
