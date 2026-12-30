//! Metadata-only identities for scan exclusions and unavailable followed aliases.

use aede_roots::resolve_path_identity;
use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

pub(super) struct Exclusions {
    folders: BTreeSet<PathBuf>,
    /// Share parent resolution across followed entries and retained files.
    directories: HashMap<PathBuf, Option<PathBuf>>,
}

impl Exclusions {
    pub(super) fn new(folders: &[PathBuf]) -> Self {
        Self {
            folders: aede_roots::exclusion_paths(folders),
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
