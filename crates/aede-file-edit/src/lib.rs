//! Byte-level publication shared by Aède and Zénodote.
#![forbid(unsafe_code)]

pub mod batch;
pub mod recovery;

use recovery::PreparedRecord;
use sha2::{Digest, Sha256};
use std::borrow::Borrow;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Check the pathname separately from opening it. The caller also checks
/// its library root and keeps the private staging directory alive.
pub fn digest(path: &Path) -> Result<String, String> {
    let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !info.is_file() || path.canonicalize().map_err(|e| e.to_string())? != path {
        return Err("expected a canonical regular file".into());
    }
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    let mut result = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(result, "{byte:02x}").map_err(|e| e.to_string())?;
    }
    Ok(result)
}

fn verify(path: &Path, expected: &str, problem: &str) -> Result<(), String> {
    if digest(path)? != expected {
        return Err(problem.into());
    }
    Ok(())
}

fn directory_path(dir: &Path) -> Result<PathBuf, String> {
    let info = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if !info.is_dir() {
        return Err("backup directory must be a real directory".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if info.mode() & 0o022 != 0 {
            return Err("backup directory is writable by other users".into());
        }
    }
    dir.canonicalize().map_err(|e| e.to_string())
}

pub fn private_directory(dir: &Path) -> Result<PathBuf, String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(e) = builder.create(dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e.to_string());
    }
    directory_path(dir)
}

fn verify_backup(path: &Path, expected: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if info.nlink() != 1 || info.mode() & 0o077 != 0 {
            return Err("original backup must be a private, independent file".into());
        }
    }
    verify(path, expected, "original backup failed verification")
}

/// Check a backup without creating anything. Missing is distinct from
/// damaged, inaccessible or linked, including a dangling symbolic link.
pub fn checked_backup(dir: &Path, expected: &str) -> Result<Option<PathBuf>, String> {
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid backup digest".into());
    }
    if !entry_exists(dir)? {
        return Ok(None);
    }
    let path = directory_path(dir)?.join(expected);
    if !entry_exists(&path)? {
        return Ok(None);
    }
    verify_backup(&path, expected)?;
    Ok(Some(path))
}

fn entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

/// Existing originals must verify too. Never overwrite an earlier backup,
/// including one that appeared while this copy was being prepared.
pub fn backup(source: &Path, expected: &str, dir: &Path) -> Result<PathBuf, String> {
    verify(source, expected, "file changed before publication")?;
    let directory = private_directory(dir)?;
    let original = directory.join(expected);
    if !entry_exists(&original)? {
        let mut copy = tempfile::NamedTempFile::new_in(&directory).map_err(|e| e.to_string())?;
        let mut input = File::open(source).map_err(|e| e.to_string())?;
        io::copy(&mut input, &mut copy).map_err(|e| e.to_string())?;
        copy.as_file().sync_all().map_err(|e| e.to_string())?;
        verify(copy.path(), expected, "original changed during backup")?;
        if let Err(e) = copy.persist_noclobber(&original)
            && e.error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.error.to_string());
        }
    }
    verify_backup(&original, expected)?;
    #[cfg(unix)]
    File::open(&directory)
        .and_then(|d| d.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(original)
}

/// Publish one verified sibling output. The host checks media invariants
/// before calling and records recovery information in the admission callback.
/// No fallible work follows the atomic rename.
pub fn publish(
    source: &Path,
    expected: &str,
    staged: &Path,
    proposed: &str,
    directory: &Path,
    admit: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    publish_inner(source, expected, staged, proposed, directory, |path| {
        admit(path).map(|()| None::<PreparedRecord>)
    })
}

/// Keep the prepared record locked and revalidate it after the last
/// potentially long media checks, immediately before replacement.
/// The host may return a borrowed record to retain it through commit.
pub fn publish_reviewed<R: Borrow<PreparedRecord>>(
    source: &Path,
    expected: &str,
    staged: &Path,
    proposed: &str,
    directory: &Path,
    admit: impl FnOnce(&Path) -> Result<R, String>,
) -> Result<(), String> {
    publish_inner(source, expected, staged, proposed, directory, |path| {
        admit(path).map(Some)
    })
}

fn publish_inner<R: Borrow<PreparedRecord>>(
    source: &Path,
    expected: &str,
    staged: &Path,
    proposed: &str,
    directory: &Path,
    admit: impl FnOnce(&Path) -> Result<Option<R>, String>,
) -> Result<(), String> {
    let permissions = fs::symlink_metadata(source)
        .map_err(|e| e.to_string())?
        .permissions();
    if permissions.readonly() {
        return Err("cannot replace a read-only file".into());
    }
    let original = backup(source, expected, directory)?;
    if original == source || original == staged {
        return Err("backup must be independent of the files being published".into());
    }
    verify(staged, proposed, "staged file changed")?;
    let file = File::options()
        .write(true)
        .open(staged)
        .map_err(|e| e.to_string())?;
    file.set_permissions(permissions.clone())
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    let record = admit(&original)?;
    if checked_backup(directory, expected)?.as_deref() != Some(&original) {
        return Err("original backup changed before replacement".into());
    }
    verify(staged, proposed, "staged file changed")?;
    verify(source, expected, "file changed before replacement")?;
    for path in [source, staged] {
        let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !info.is_file() || info.permissions() != permissions {
            return Err("file permissions changed before replacement".into());
        }
    }
    if let Some(record) = &record {
        record.borrow().verify()?;
    }
    fs::rename(staged, source).map_err(|e| format!("{}: {e}", source.display()))
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
