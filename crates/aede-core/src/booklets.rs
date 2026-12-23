//! Read-only discovery of named PDF booklets inside confirmed library folders.
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
#[path = "booklets_album.rs"]
mod album;
pub use album::AlbumSource;
#[path = "album_videos.rs"]
mod videos;
pub use videos::{Video, VideoChunk};

/// Largest PDF transferred by one explicit open operation.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// One adjacent document; its opaque identity changes with its source evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Booklet {
    /// Opaque resource identity, never an authorized filesystem argument.
    pub id: String,
    /// Original filename for display.
    pub name: String,
    /// Encoded source size.
    pub bytes: u64,
    path: PathBuf,
}
/// Unavailable, changed, out-of-scope or excessive documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The folder is unavailable or outside the watched library.
    Unavailable,
    /// The selected document or source identity changed.
    Changed,
    /// The bounded listing or PDF read limit was exceeded.
    TooLarge,
    /// The named document lacks a PDF signature.
    InvalidPdf,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "booklet unavailable",
            Self::Changed => "booklet changed; refresh the album",
            Self::TooLarge => "booklet exceeds the supported size or folder budget",
            Self::InvalidPdf => "booklet is not a PDF document",
        })
    }
}
impl std::error::Error for Error {}
/// Match Digital Booklet PDF filenames case-insensitively, including common separators.
pub fn is_booklet(name: &str) -> bool {
    if name.starts_with('.') {
        return false;
    }
    let Some(stem) = name
        .get(..name.len().saturating_sub(4))
        .filter(|_| name.to_ascii_lowercase().ends_with(".pdf"))
    else {
        return false;
    };
    stem.replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
        .contains("digital booklet")
}
fn allowed(folder: &Path, roots: &[String], excluded: &[String]) -> Result<PathBuf, Error> {
    let canonical = folder.canonicalize().map_err(|_| Error::Unavailable)?;
    let rooted = roots
        .iter()
        .filter_map(|p| Path::new(p).canonicalize().ok())
        .any(|p| canonical.starts_with(p));
    let hidden = excluded.iter().any(|p| {
        folder.starts_with(p)
            || canonical.starts_with(p)
            || Path::new(p)
                .canonicalize()
                .is_ok_and(|p| canonical.starts_with(p))
    });
    if !rooted || hidden {
        return Err(Error::Unavailable);
    }
    Ok(canonical)
}
fn entry(path: PathBuf) -> Result<Booklet, Error> {
    let meta = fs::symlink_metadata(&path).map_err(|_| Error::Unavailable)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(Error::Unavailable);
    }
    stamp(path, &meta)
}
fn stamp(path: PathBuf, meta: &fs::Metadata) -> Result<Booklet, Error> {
    let modified = meta.modified().map_err(|_| Error::Unavailable)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Error::Unavailable)?
        .to_owned();
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    meta.len().hash(&mut hash);
    match modified.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.hash(&mut hash),
        Err(before) => {
            // Distinguish dates on opposite sides of the epoch while keeping
            // the existing identities for dates at or after it.
            hash.write_u8(1);
            before.duration().hash(&mut hash);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.dev().hash(&mut hash);
        meta.ino().hash(&mut hash);
        // In-place edits can retain the size, inode and last modification time.
        meta.ctime().hash(&mut hash);
        meta.ctime_nsec().hash(&mut hash);
    }
    Ok(Booklet {
        id: format!("{:016x}", hash.finish()),
        name,
        bytes: meta.len(),
        path,
    })
}
/// List only named, regular adjacent files; no recursive library walk or PDF read.
pub fn discover(
    folder: &Path,
    roots: &[String],
    excluded: &[String],
) -> Result<Vec<Booklet>, Error> {
    discover_named(folder, roots, excluded, is_booklet, |_| true)
}

fn discover_named(
    folder: &Path,
    roots: &[String],
    excluded: &[String],
    accepts: impl Fn(&str) -> bool,
    selected: impl Fn(&Booklet) -> bool,
) -> Result<Vec<Booklet>, Error> {
    let folder = allowed(folder, roots, excluded)?;
    // Entries from this walk have canonical parents. Apply file-level rules
    // in the same namespace when a rule was stored through a directory alias.
    let physical_exclusions: Vec<_> = excluded
        .iter()
        .filter_map(|path| Path::new(path).canonicalize().ok())
        .filter(|path| path.starts_with(&folder))
        .collect();
    let mut result = Vec::new();
    for (count, item) in fs::read_dir(folder)
        .map_err(|_| Error::Unavailable)?
        .enumerate()
    {
        if count >= 4096 {
            return Err(Error::TooLarge);
        }
        let item = item.map_err(|_| Error::Unavailable)?;
        if item.file_name().to_str().is_some_and(&accepts) {
            let path = item.path();
            if excluded.iter().any(|excluded| path.starts_with(excluded))
                || physical_exclusions
                    .iter()
                    .any(|excluded| path.starts_with(excluded))
            {
                continue;
            }
            let Ok(found) = entry(path) else {
                continue;
            };
            if !selected(&found) {
                continue;
            }
            result.push(found);
            if result.len() > 32 {
                return Err(Error::TooLarge);
            }
        }
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}
/// Read one rediscovered booklet, verifying identity, limits and its PDF signature.
/// The caller confirms catalogue visibility and authorization before publication.
pub fn read(
    folder: &Path,
    roots: &[String],
    excluded: &[String],
    id: &str,
) -> Result<Vec<u8>, Error> {
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Unavailable);
    }
    let selected = discover_named(folder, roots, excluded, is_booklet, |item| item.id == id)?
        .pop()
        .ok_or(Error::Changed)?;
    read_selected(folder, roots, excluded, selected)
}

fn read_selected(
    folder: &Path,
    roots: &[String],
    excluded: &[String],
    selected: Booklet,
) -> Result<Vec<u8>, Error> {
    if selected.bytes > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let mut file = fs::File::open(&selected.path).map_err(|_| Error::Unavailable)?;
    let opened = file.metadata().map_err(|_| Error::Unavailable)?;
    if !opened.is_file()
        || stamp(selected.path.clone(), &opened)? != selected
        || entry(selected.path.clone())? != selected
    {
        return Err(Error::Changed);
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Unavailable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    if bytes.len() as u64 != selected.bytes || entry(selected.path.clone())? != selected {
        return Err(Error::Changed);
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(Error::InvalidPdf);
    }
    if stamp(
        selected.path.clone(),
        &file.metadata().map_err(|_| Error::Changed)?,
    )? != selected
        || Some(allowed(folder, roots, excluded)?.as_path()) != selected.path.parent()
    {
        return Err(Error::Changed);
    }
    Ok(bytes)
}
#[cfg(test)]
#[path = "booklets_test_support.rs"]
mod test_support;
#[cfg(test)]
#[path = "booklets_tests.rs"]
mod tests;
