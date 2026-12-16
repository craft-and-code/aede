//! Metadata-only identities for scan exclusions and unavailable followed aliases.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

const MAX_LINKS: usize = 40;
const MAX_COMPONENTS: usize = 4096;

pub(super) struct Exclusions<'a> {
    folders: &'a [PathBuf],
    /// Share parent resolution across followed entries and retained files.
    directories: HashMap<PathBuf, Option<PathBuf>>,
}

impl<'a> Exclusions<'a> {
    pub(super) fn new(folders: &'a [PathBuf]) -> Self {
        Self {
            folders,
            directories: HashMap::new(),
        }
    }

    pub(super) fn contains_file(&mut self, file: &str) -> bool {
        if self.folders.is_empty() {
            return false;
        }
        if self.contains_spelling(Path::new(file)) {
            return true;
        }
        let Some(identity) = self.parent_identity(Path::new(file)) else {
            // A vanished link cannot establish which old files were excluded.
            return false;
        };
        if self
            .folders
            .iter()
            .any(|folder| identity.starts_with(folder))
        {
            return true;
        }
        resolve_entry(identity).is_some_and(|identity| {
            self.folders
                .iter()
                .any(|folder| identity.starts_with(folder))
        })
    }

    pub(super) fn contains_spelling(&self, path: &Path) -> bool {
        if self.folders.is_empty() || path.components().any(|part| part == Component::ParentDir) {
            return false;
        }
        let spelling = path.to_string_lossy();
        self.folders
            .iter()
            .any(|folder| crate::text::is_under(&spelling, &folder.to_string_lossy()))
    }

    pub(super) fn file_identity(&mut self, file: &Path) -> Option<PathBuf> {
        resolve_entry(self.parent_identity(file)?)
    }

    fn parent_identity(&mut self, file: &Path) -> Option<PathBuf> {
        let (Some(directory), Some(name)) = (file.parent(), file.file_name()) else {
            return None;
        };
        self.directories
            .entry(directory.to_path_buf())
            .or_insert_with(|| resolve_path_identity(directory).ok())
            .as_ref()
            .map(|directory| directory.join(name))
    }
}

fn resolve_entry(identity: PathBuf) -> Option<PathBuf> {
    match std::fs::symlink_metadata(&identity) {
        Ok(metadata) if metadata.file_type().is_symlink() => resolve_path_identity(&identity).ok(),
        Ok(_) => Some(identity),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(identity),
        Err(_) => None,
    }
}

/// Resolve existing aliases before preserving a missing suffix.
/// A parent component may only traverse a verified directory.
/// The returned path keeps its native spelling.
pub fn resolve_path_identity(path: &Path) -> io::Result<PathBuf> {
    // Some platform canonicalizers erase file/.. or missing/.. if the final target exists.
    // Inspect those ancestors before allowing a parent component to change identity.
    if !path.components().any(|part| part == Component::ParentDir)
        && let Ok(resolved) = path.canonicalize()
    {
        return Ok(resolved);
    }
    let mut pending = absolute_components(path)?;
    let mut resolved = PathBuf::new();
    let mut missing = false;
    let mut links = 0;
    let mut components = 0;
    while let Some(part) = pending.pop_front() {
        components += 1;
        if components > MAX_COMPONENTS {
            return Err(io::Error::other("too many path components"));
        }
        match Path::new(&part).components().next() {
            Some(Component::Prefix(_) | Component::RootDir) => resolved.push(&part),
            Some(Component::CurDir) => {}
            Some(Component::ParentDir) => {
                // An absent component could previously have been a link. Its
                // parent cannot be inferred by flattening the spelling.
                if missing {
                    return Err(io::Error::other("parent of an absent component is unknown"));
                }
                resolved.pop();
            }
            Some(Component::Normal(_)) => {
                if missing {
                    resolved.push(&part);
                    continue;
                }
                resolved.push(&part);
                match fs::symlink_metadata(&resolved) {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        links += 1;
                        if links > MAX_LINKS {
                            return Err(io::Error::other("too many symbolic links"));
                        }
                        let target = fs::read_link(&resolved)?;
                        if target.is_absolute() {
                            resolved.clear();
                        } else {
                            resolved.pop();
                        }
                        for part in target.components().rev() {
                            pending.push_front(part.as_os_str().to_owned());
                        }
                    }
                    Ok(metadata) if !metadata.is_dir() && !pending.is_empty() => {
                        return Err(io::Error::other("path ancestor is not a directory"));
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        resolved.pop();
                        // Preserve the platform's canonical spelling of every
                        // existing ancestor before appending missing names.
                        resolved = resolved.canonicalize()?;
                        resolved.push(&part);
                        missing = true;
                    }
                    Err(error) => return Err(error),
                }
            }
            None => {}
        }
    }
    if missing {
        Ok(resolved)
    } else {
        resolved.canonicalize()
    }
}

fn absolute_components(path: &Path) -> io::Result<VecDeque<OsString>> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty root path",
        ));
    }
    let mut parts = path.components();
    if path.is_absolute() {
        return Ok(parts.map(|part| part.as_os_str().to_owned()).collect());
    }
    // Resolve only the base, never the unvalidated tail: Windows absolute/join
    // can erase `..`. Prefix-only resolution retains per-drive/root-relative semantics.
    let base = match parts.clone().next() {
        Some(Component::Prefix(prefix)) => {
            parts.next();
            std::path::absolute(prefix.as_os_str())?
        }
        Some(Component::RootDir) => {
            parts.next();
            std::path::absolute(std::path::MAIN_SEPARATOR_STR)?
        }
        _ => std::env::current_dir()?,
    };
    Ok(base
        .components()
        .map(|part| part.as_os_str().to_owned())
        .chain(parts.map(|part| part.as_os_str().to_owned()))
        .collect())
}
