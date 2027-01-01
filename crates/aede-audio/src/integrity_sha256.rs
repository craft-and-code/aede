//! Exact transferred/file bytes; no audio decoding or automatic second source pass.
use super::hex;
pub(super) use aede_integrity::reference;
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
#[cfg(test)]
#[path = "integrity_sha256_tests.rs"]
mod tests;
