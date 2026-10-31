//! Exact transferred/file bytes; no audio decoding or automatic second source pass.
use super::{Verdict, hex};
use ring::digest::{Context, SHA256};
/// An epoch identifies the byte range after a seek/reset, not the whole original file.
#[derive(Clone)]
pub struct TransportDigest {
    epoch: u64,
    frames: u64,
    width: usize,
    hash: Context,
}
impl TransportDigest {
    pub fn new(epoch: u64, frame_bytes: usize) -> Result<Self, String> {
        if frame_bytes == 0 || frame_bytes > 256 {
            return Err("Invalid transport frame width.".into());
        }
        Ok(Self {
            epoch,
            frames: 0,
            width: frame_bytes,
            hash: Context::new(&SHA256),
        })
    }
    pub fn push(&mut self, epoch: u64, bytes: &[u8]) -> Result<(), String> {
        if epoch != self.epoch || !bytes.len().is_multiple_of(self.width) {
            return Err("Transport epoch or PCM alignment mismatch.".into());
        }
        let frames = self
            .frames
            .checked_add((bytes.len() / self.width) as u64)
            .ok_or("Transport frame count overflow.")?;
        self.hash.update(bytes);
        self.frames = frames;
        Ok(())
    }
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn digest(&self) -> String {
        hex(self.hash.clone().finish().as_ref())
    }
    pub fn compare(&self, epoch: u64, frames: u64, expected: &str) -> Result<(), String> {
        let expected = reference(expected)?;
        if epoch != self.epoch || frames != self.frames || self.digest() != expected {
            return Err("Transport SHA-256 or coverage mismatch.".into());
        }
        Ok(())
    }
}
pub(super) fn reference(value: &str) -> Result<String, String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("SHA-256 reference must contain 64 hexadecimal digits.".into());
    }
    Ok(value.to_ascii_lowercase())
}
#[derive(Clone, Debug)]
pub struct FileAudit {
    pub bytes: u64,
    pub sha256: String,
    pub expected: Option<String>,
    pub verdict: Verdict,
}
/// Retain one regular source handle; reject source replacement/edits and cancellation before success.
/// A new observed digest is a baseline candidate, never proof that an original rip was healthy.
pub fn audit_file(
    path: &std::path::Path,
    expected: Option<&str>,
    mut admit: impl FnMut() -> Result<(), String>,
) -> Result<FileAudit, String> {
    use std::io::Read;
    admit()?;
    let expected = expected.map(reference).transpose()?;
    let before = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !before.is_file() {
        return Err("Integrity audit requires a regular file.".into());
    }
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let opened = file.metadata().map_err(|e| e.to_string())?;
    fn same(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
        let base = a.is_file()
            && b.is_file()
            && a.len() == b.len()
            && a.modified().ok() == b.modified().ok();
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
    if !same(&before, &opened) {
        return Err("Integrity source changed before reading.".into());
    }
    let mut hash = Context::new(&SHA256);
    let mut buffer = [0; 65536];
    let mut bytes = 0u64;
    loop {
        admit()?;
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes = bytes
            .checked_add(count as u64)
            .ok_or("File size overflow.")?;
        hash.update(&buffer[..count]);
    }
    admit()?;
    if bytes != opened.len()
        || !same(&opened, &file.metadata().map_err(|e| e.to_string())?)
        || !same(
            &opened,
            &std::fs::symlink_metadata(path).map_err(|e| e.to_string())?,
        )
    {
        return Err("Integrity source changed while reading.".into());
    }
    let sha256 = hex(hash.finish().as_ref());
    let verdict = expected
        .as_ref()
        .map_or(Verdict::MissingReference, |value| {
            if *value == sha256 {
                Verdict::Verified
            } else {
                Verdict::Failed
            }
        });
    Ok(FileAudit {
        bytes,
        sha256,
        expected,
        verdict,
    })
}
#[cfg(test)]
#[path = "integrity_sha256_tests.rs"]
mod tests;
