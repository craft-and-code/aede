use std::fs::{File, Metadata, symlink_metadata};
use std::io::{Read, Seek};
use std::path::Path;

use super::{Verdict, reference};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub struct FileAudit {
    pub bytes: u64,
    pub sha256: String,
    pub expected: Option<String>,
    pub verdict: Verdict,
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    let base =
        a.is_file() && b.is_file() && a.len() == b.len() && a.modified().ok() == b.modified().ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        base && a.dev() == b.dev()
            && a.ino() == b.ino()
            && a.ctime() == b.ctime()
            && a.ctime_nsec() == b.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        base && a.created().ok() == b.created().ok()
    }
}

/// One regular file and its original path, held across format and digest checks.
pub struct Source<'a> {
    path: &'a Path,
    file: File,
    opened: Metadata,
}

impl<'a> Source<'a> {
    pub fn open(path: &'a Path) -> Result<Self, String> {
        let before = symlink_metadata(path).map_err(|e| e.to_string())?;
        if !before.is_file() {
            return Err("Integrity audit requires a regular file.".into());
        }
        let file = File::open(path).map_err(|e| e.to_string())?;
        let opened = file.metadata().map_err(|e| e.to_string())?;
        if !same(&before, &opened) {
            return Err("Integrity source changed before reading.".into());
        }
        Ok(Self { path, file, opened })
    }

    pub fn metadata(&self) -> &Metadata {
        &self.opened
    }
    pub fn reader(&mut self) -> &mut File {
        &mut self.file
    }

    /// Check the open handle and the path again before using observations.
    pub fn validate(&self) -> Result<(), String> {
        if !same(
            &self.opened,
            &self.file.metadata().map_err(|e| e.to_string())?,
        ) || !same(
            &self.opened,
            &symlink_metadata(self.path).map_err(|e| e.to_string())?,
        ) {
            return Err("Integrity source changed while reading.".into());
        }
        Ok(())
    }

    /// Hash from byte zero, regardless of earlier reads on the same handle.
    pub fn audit(
        &mut self,
        expected: Option<&str>,
        admit: impl FnMut() -> Result<(), String>,
    ) -> Result<FileAudit, String> {
        let expected = expected.map(reference).transpose()?;
        self.compare(expected, admit)
    }

    fn compare(
        &mut self,
        expected: Option<String>,
        mut admit: impl FnMut() -> Result<(), String>,
    ) -> Result<FileAudit, String> {
        self.file.rewind().map_err(|e| e.to_string())?;
        // A writer may keep appending faster than we can hash. One extra
        // byte proves growth without waiting for the writer to reach EOF.
        let length = self.opened.len();
        let mut input = (&self.file).take(length.saturating_add(1));
        let mut hash = Sha256::new();
        let mut buffer = [0; 65536];
        let mut bytes = 0u64;
        loop {
            admit()?;
            let count = input.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            bytes = bytes
                .checked_add(count as u64)
                .ok_or("File size overflow.")?;
            hash.update(&buffer[..count]);
        }
        admit()?;
        if bytes != length {
            return Err("Integrity source changed while reading.".into());
        }
        self.validate()?;
        let sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let verdict = match expected.as_deref() {
            None => Verdict::MissingReference,
            Some(value) if value == sha256 => Verdict::Verified,
            Some(_) => Verdict::Failed,
        };
        Ok(FileAudit {
            bytes,
            sha256,
            expected,
            verdict,
        })
    }
}

/// A first observation is a candidate reference, never proof of a healthy file.
pub fn audit_file(
    path: &Path,
    expected: Option<&str>,
    mut admit: impl FnMut() -> Result<(), String>,
) -> Result<FileAudit, String> {
    admit()?;
    let expected = expected.map(reference).transpose()?;
    Source::open(path)?.compare(expected, admit)
}
