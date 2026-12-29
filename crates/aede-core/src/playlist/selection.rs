//! Resolve inert playlist entries against catalog identities, without entry I/O.
use crate::model::{Catalog, Id};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

fn normalized(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    #[cfg(windows)]
    {
        // Rebuilding a verbatim path must not reinterpret a slash or dot
        // component as a navigation instruction and select another file.
        let spelling = path.as_os_str().as_encoded_bytes();
        if matches!(path.components().next(), Some(Component::Prefix(prefix)) if prefix.kind().is_verbatim())
            && (spelling.contains(&b'/')
                || spelling
                    .split(|&byte| byte == b'\\')
                    .any(|part| matches!(part, b"." | b"..")))
        {
            return None;
        }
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

#[cfg(windows)]
fn windows_namespace_key(path: &Path) -> Option<PathBuf> {
    use std::ffi::OsStr;
    use std::path::Prefix;

    fn component(name: &OsStr) -> Option<&str> {
        let name = name.to_str()?;
        (!name.contains('/') && crate::copy::names::windows_component_keeps_spelling(name))
            .then_some(name)
    }

    let mut parts = path.components();
    let Component::Prefix(prefix) = parts.next()? else {
        return None;
    };
    if parts.next()? != Component::RootDir {
        return None;
    }
    let mut key =
        match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                PathBuf::from(format!("{}:\\", char::from(drive)))
            }
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => PathBuf::from(
                format!("\\\\{}\\{}\\", component(server)?, component(share)?),
            ),
            _ => return None,
        };
    // Trailing dots/spaces or device names may denote different things outside
    // the verbatim namespace. Never give these paths an ordinary alias.
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        key.push(component(name)?);
    }
    Some(key)
}

/// One current-catalogue path index shared by playback and bounded artwork inspection.
pub struct Index {
    paths: BTreeMap<PathBuf, Option<Id>>,
    #[cfg(windows)]
    namespace_paths: BTreeMap<PathBuf, Option<Id>>,
    references: BTreeMap<String, Option<Id>>,
}
impl Index {
    /// Build without opening audio or following any playlist entry.
    pub fn new(catalog: &Catalog) -> Self {
        let mut paths = BTreeMap::new();
        #[cfg(windows)]
        let mut namespace_paths = BTreeMap::new();
        let mut references = BTreeMap::new();
        for track in &catalog.tracks {
            if let Some(file) = catalog.file(track.file_id) {
                references
                    .entry(track.source_key(&file.path))
                    .and_modify(|id| *id = None)
                    .or_insert(Some(track.id));
                if let Some(path) = normalized(Path::new(&file.path)) {
                    // A plain path cannot select an interval or a member, even
                    // if the backing file contains only one catalogued track.
                    let whole_file =
                        (track.image_member.is_none() && track.sacd.is_none()).then_some(track.id);
                    #[cfg(windows)]
                    if let Some(key) = windows_namespace_key(&path) {
                        namespace_paths
                            .entry(key)
                            .and_modify(|id| *id = None)
                            .or_insert(whole_file);
                    }
                    paths
                        .entry(path)
                        .and_modify(|id| *id = None)
                        .or_insert(whole_file);
                }
            }
        }
        Self {
            paths,
            #[cfg(windows)]
            namespace_paths,
            references,
        }
    }

    fn at_path(&self, path: &Path) -> Option<Id> {
        if let Some(id) = self.paths.get(path) {
            return *id;
        }
        #[cfg(windows)]
        {
            self.namespace_paths
                .get(&windows_namespace_key(path)?)
                .copied()
                .flatten()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
    /// Resolve a stored exact track reference without rescanning the catalogue per occurrence.
    pub fn reference(&self, reference: &crate::user::EntityRef) -> Option<Id> {
        (reference.kind == crate::model::EntityKind::Track)
            .then(|| self.references.get(&reference.key).copied().flatten())
            .flatten()
    }
    /// Preserve order and repetitions and require a unique whole-file track for each path.
    pub fn resolve(&self, content: &str, parent: &Path) -> Result<Vec<Id>, String> {
        if content.len() > 8 * 1024 * 1024 || content.contains('\0') || !parent.is_absolute() {
            return Err("invalid or oversized M3U selection".into());
        }
        let mut tracks = Vec::new();
        for (index, entry) in super::entry_lines(content) {
            if tracks.len() >= 4096 {
                return Err("M3U selection exceeds 4096 tracks".into());
            }
            let Some(entry) = super::local_entry_path(entry) else {
                return Err(format!("M3U line {} is not a catalogued file", index + 1));
            };
            let joined = if entry.is_absolute() {
                entry.to_path_buf()
            } else {
                parent.join(entry)
            };
            let path = normalized(&joined)
                .ok_or_else(|| format!("invalid M3U path on line {}", index + 1))?;
            let track = self.at_path(&path).ok_or_else(|| {
                format!(
                    "M3U line {} has no unique catalogued whole-file track",
                    index + 1
                )
            })?;
            tracks.push(track);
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
