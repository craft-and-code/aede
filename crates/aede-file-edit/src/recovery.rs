//! Durable evidence and process ownership for one reviewed replacement.
use super::{checked_backup, digest, directory_path, private_directory};
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

/// The only two observations that can explain an interrupted rename.
/// A third digest is a conflict, never permission to overwrite a file.
#[derive(Debug, PartialEq, Eq)]
pub enum Observed {
    Original,
    Proposed,
}

pub fn observe(
    source: &Path,
    directory: &Path,
    original: &str,
    proposed: &str,
) -> Result<Observed, String> {
    if original == proposed
        || proposed.len() != 64
        || !proposed.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err("invalid publication digests".into());
    }
    if checked_backup(directory, original)?.is_none() {
        return Err("missing original backup".into());
    }
    let current = digest(source)?;
    if current == original {
        Ok(Observed::Original)
    } else if current == proposed {
        Ok(Observed::Proposed)
    } else {
        Err("file matches neither reviewed digest".into())
    }
}

/// Keep this handle alive across publication, database commit and any
/// compensation. Process exit releases the lock but leaves the evidence.
#[derive(Debug)]
pub struct PreparedRecord {
    file: File,
    path: PathBuf,
    payload: Vec<u8>,
}

const ID_LEN: usize = 32;

fn name(id: &str) -> String {
    format!("prepared-{id}.json")
}

impl PreparedRecord {
    /// Give every attempt a separate identifier, including retries with the
    /// same before/after pair. Hosts supply their own versioned payload.
    pub fn create(
        directory: &Path,
        encode: impl FnOnce(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let directory = private_directory(directory)?;
        let mut temp = tempfile::Builder::new()
            .prefix("")
            .rand_bytes(ID_LEN)
            .tempfile_in(&directory)
            .map_err(|e| e.to_string())?;
        let id = temp
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("invalid record ID")?;
        let target = directory.join(name(id));
        let body = encode(id)?;
        temp.write_all(&body)
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        let file = temp.persist_noclobber(&target).map_err(|e| e.to_string())?;
        file.try_lock().map_err(|e| e.to_string())?;
        #[cfg(unix)]
        File::open(directory)
            .and_then(|d| d.sync_all())
            .map_err(|e| e.to_string())?;
        let record = Self {
            file,
            path: target,
            payload: body,
        };
        record.verify()?;
        Ok(record)
    }

    /// The caller supplies authoritative journal bytes, never a path taken
    /// from a recovery document. None means another process still owns it.
    pub fn claim(directory: &Path, id: &str, expected: &[u8]) -> Result<Option<Self>, String> {
        if id.len() != ID_LEN || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err("invalid record ID".into());
        }
        let path = directory_path(directory)?.join(name(id));
        check_path(&path)?;
        let file = File::open(&path).map_err(|e| e.to_string())?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
        let record = Self {
            file,
            path,
            payload: expected.to_vec(),
        };
        record.verify()?;
        Ok(Some(record))
    }

    /// The exact bytes to bind to the host journal.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// A process lock alone does not stop another writer from changing
    /// the contents or replacing the directory entry behind the handle.
    pub fn verify(&self) -> Result<(), String> {
        let info = check_path(&self.path)?;
        let mut file = &self.file;
        let locked = file.metadata().map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (info.dev(), info.ino()) != (locked.dev(), locked.ino()) {
                return Err("recovery record was replaced".into());
            }
        }
        let expected = self.payload();
        if info.len() != expected.len() as u64 || locked.len() != info.len() {
            return Err("recovery record length changed".into());
        }
        file.rewind().map_err(|e| e.to_string())?;
        let mut buffer = [0; 8192];
        for chunk in expected.chunks(buffer.len()) {
            file.read_exact(&mut buffer[..chunk.len()])
                .map_err(|e| e.to_string())?;
            if chunk != &buffer[..chunk.len()] {
                return Err("recovery record differs from journal".into());
            }
        }
        Ok(())
    }
}

fn check_path(path: &Path) -> Result<fs::Metadata, String> {
    let parent = path.parent().ok_or("missing recovery directory")?;
    let info = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !info.is_file() || directory_path(parent)? != parent {
        return Err("expected a regular recovery record".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if info.nlink() != 1 || info.mode() & 0o077 != 0 {
            return Err("expected a private, independent recovery record".into());
        }
    }
    Ok(info)
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
