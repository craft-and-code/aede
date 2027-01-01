//! Bounded read-only directory browsing under currently selected library roots.
use md5::{Digest, Md5};
use serde::Serialize;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
mod content;
mod listing;
pub use content::Chunk;
pub use listing::{Entry, Page};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// A refused selector/read is never interpreted as an empty directory.
pub enum Error {
    /// The identity or path is malformed.
    Invalid,
    /// The current filesystem target cannot be read.
    Unavailable,
    /// The operating system explicitly refused this read.
    Denied,
    /// The root or metadata changed during inspection.
    Changed,
    /// The bounded work budget was exhausted.
    Limit,
}
impl Error {
    fn io(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::PermissionDenied {
            Self::Denied
        } else {
            Self::Unavailable
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "Invalid library folder selector",
            Self::Unavailable => "Library folder unavailable",
            Self::Denied => "Library folder access denied",
            Self::Changed => "Library folder changed; refresh",
            Self::Limit => "Library folder inspection limit exceeded",
        })
    }
}
/// Public opaque location; selectors carry no filesystem authority.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    /// Opaque selector for this root or descendant.
    pub id: String,
    /// Currently selected root owning this selector.
    pub root_id: String,
    /// Original display name, never a path argument.
    pub name: String,
}
struct Root {
    original: PathBuf,
    canonical: Option<PathBuf>,
    location: Location,
}
/// One immutable root/exclusion capture, shared by listing and native-target resolution.
pub struct Scope {
    roots: Vec<Root>,
    excluded: Vec<PathBuf>,
}
/// A freshly admitted local target. Hosts must recheck their account and scope before use.
pub struct Resolved {
    /// Freshly admitted canonical target.
    pub path: PathBuf,
    /// Canonical owning library root.
    pub root: PathBuf,
    /// Whether the target is a directory.
    pub directory: bool,
}
fn text(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
        .ok_or(Error::Invalid)
}

fn current_entry<T>(result: std::io::Result<T>) -> Result<Option<T>, Error> {
    match result {
        Ok(entry) => Ok(Some(entry)),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(Error::io(error)),
    }
}

impl Scope {
    /// Capture roots without traversing them. Offline roots remain visible.
    pub fn new(roots: &[String], excluded: &[String]) -> Result<Self, Error> {
        if roots.len() > 4096 || excluded.len() > 4096 {
            return Err(Error::Limit);
        }
        let mut result = Self {
            roots: Vec::new(),
            excluded: Vec::new(),
        };
        for value in excluded {
            let p = PathBuf::from(value);
            if !p.is_absolute() {
                return Err(Error::Invalid);
            }
            result.excluded.push(p.canonicalize().unwrap_or(p));
        }
        for value in roots {
            let original = PathBuf::from(value);
            if !original.is_absolute() {
                return Err(Error::Invalid);
            }
            text(&original)?;
            let id = format!("folder-{:x}", Md5::digest(value.as_bytes()));
            if result.roots.iter().any(|r| r.location.id == id) {
                continue;
            }
            let name = original
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(value)
                .to_owned();
            result.roots.push(Root {
                canonical: original.canonicalize().ok(),
                original,
                location: Location {
                    id: id.clone(),
                    root_id: id,
                    name,
                },
            });
        }
        Ok(result)
    }
    /// Root labels contain no recursive inspection or discovered private data.
    pub fn roots(&self) -> Vec<Location> {
        self.roots.iter().map(|r| r.location.clone()).collect()
    }
    /// Match a watched root by its configured or canonical spelling, including nested roots.
    pub fn is_watched_root(&self, path: &Path) -> bool {
        self.roots
            .iter()
            .any(|root| root.original == path || root.canonical.as_deref() == Some(path))
    }
    fn root(&self, id: &str) -> Result<(&Root, PathBuf), Error> {
        let root = self
            .roots
            .iter()
            .find(|r| r.location.id == id)
            .ok_or(Error::Invalid)?;
        let canonical = root.original.canonicalize().map_err(Error::io)?;
        if root.canonical.as_ref() != Some(&canonical) {
            return Err(Error::Changed);
        }
        if !canonical.is_dir() || self.denied(&canonical) {
            return Err(Error::Unavailable);
        }
        Ok((root, canonical))
    }
    fn denied(&self, path: &Path) -> bool {
        self.excluded.iter().any(|e| path.starts_with(e))
    }
    fn relative(&self, id: &str) -> Result<(String, String), Error> {
        if id.len() > 8192 {
            return Err(Error::Invalid);
        }
        let (root, encoded) = id.split_once('.').unwrap_or((id, ""));
        if (id.contains('.') && encoded.is_empty()) || encoded.len() % 2 != 0 {
            return Err(Error::Invalid);
        }
        let bytes = encoded
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| {
                let digit = |c: u8| match c {
                    b'0'..=b'9' => Ok(c - b'0'),
                    b'a'..=b'f' => Ok(c - b'a' + 10),
                    _ => Err(Error::Invalid),
                };
                Ok(digit(v[0])? * 16 + digit(v[1])?)
            })
            .collect::<Result<Vec<u8>, Error>>()?;
        let relative = String::from_utf8(bytes).map_err(|_| Error::Invalid)?;
        if relative.len() > 4096
            || (cfg!(windows) && relative.contains(['\\', ':']))
            || relative.chars().any(char::is_control)
            || (!relative.is_empty()
                && relative
                    .split('/')
                    .any(|v| v.is_empty() || v == "." || v == ".."))
        {
            return Err(Error::Invalid);
        }
        Ok((root.to_owned(), relative))
    }
    /// Resolve a selector through current roots, refusing every child symlink and exclusion.
    pub fn resolve(&self, id: &str) -> Result<Resolved, Error> {
        self.resolve_entry(id)?.ok_or(Error::Unavailable)
    }

    /// Confirm that a current selector still identifies a regular file.
    pub fn contains_file(&self, id: &str) -> Result<bool, Error> {
        Ok(self
            .resolve_entry(id)?
            .is_some_and(|target| !target.directory))
    }

    fn resolve_entry(&self, id: &str) -> Result<Option<Resolved>, Error> {
        let (root_id, relative) = self.relative(id)?;
        let (_, root) = self.root(&root_id)?;
        let mut path = root.clone();
        for component in Path::new(&relative).components() {
            let Component::Normal(name) = component else {
                return Err(Error::Invalid);
            };
            path.push(name);
            let Some(meta) = current_entry(fs::symlink_metadata(&path))? else {
                return Ok(None);
            };
            if meta.file_type().is_symlink() || self.denied(&path) {
                return Err(Error::Unavailable);
            }
        }
        if self.denied(&path) {
            return Err(Error::Unavailable);
        }
        let Some(canonical) = current_entry(path.canonicalize())? else {
            return Ok(None);
        };
        if canonical != path || !canonical.starts_with(&root) {
            return Err(Error::Changed);
        }
        let Some(meta) = current_entry(fs::metadata(&path))? else {
            return Ok(None);
        };
        if !meta.is_dir() && !meta.is_file() {
            return Err(Error::Unavailable);
        }
        Ok(Some(Resolved {
            path,
            root,
            directory: meta.is_dir(),
        }))
    }
    fn location(&self, root_id: &str, relative: &str, name: String) -> Location {
        let id = if relative.is_empty() {
            root_id.to_owned()
        } else {
            format!(
                "{root_id}.{}",
                relative
                    .as_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            )
        };
        Location {
            id,
            root_id: root_id.to_owned(),
            name,
        }
    }
    /// Map a native catalogue spelling to an owned selector without opening files.
    /// Prefer the most specific watched root, including explicitly configured aliases.
    pub fn selector_for_path(&self, path: &Path) -> Result<Option<(String, PathBuf)>, Error> {
        let mut matched: Option<(usize, &Root, &Path, &Path)> = None;
        for root in &self.roots {
            let Some(canonical) = &root.canonical else {
                continue;
            };
            for prefix in [root.original.as_path(), canonical.as_path()] {
                if let Ok(relative) = path.strip_prefix(prefix) {
                    let depth = relative.components().count();
                    if matched.as_ref().is_none_or(|(best, ..)| depth < *best) {
                        matched = Some((depth, root, canonical, relative));
                    }
                }
            }
        }
        let Some((_, root, canonical, relative)) = matched else {
            return Ok(None);
        };
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(Error::Invalid);
        }
        let target = canonical.join(relative);
        if self.denied(&target) {
            return Ok(None);
        }
        let relative = relative
            .components()
            .map(|c| c.as_os_str().to_str().ok_or(Error::Invalid))
            .collect::<Result<Vec<_>, _>>()?
            .join("/");
        let selector = self
            .location(&root.location.id, &relative, String::new())
            .id;
        Ok(Some((selector, target)))
    }
    /// Recheck selected aliases after a blocking read, before publishing its result.
    pub fn confirm(&self) -> Result<(), Error> {
        for r in &self.roots {
            if r.original.canonicalize().ok() != r.canonical {
                return Err(Error::Changed);
            }
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "../folders_tests.rs"]
mod tests;
