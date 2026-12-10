//! Small binary reading utilities, shared by every parser.
//!
//! Everything is fallible and bounded: a truncated file must produce an error,
//! never a panic. No `unwrap` and no direct indexing here.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use super::TagError;

/// Opens an ordinary audio source, refusing static special paths before they
/// can block waiting for a FIFO writer. Links to regular files remain valid.
/// The descriptor is checked too; concurrent ancestor/path replacement is
/// not prevented by this metadata/open sequence.
pub(crate) fn open_regular(path: &std::path::Path) -> Result<File, TagError> {
    fn ensure_regular(metadata: std::fs::Metadata) -> Result<(), TagError> {
        if metadata.is_file() {
            Ok(())
        } else {
            Err(TagError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "audio source must be a regular file",
            )))
        }
    }
    ensure_regular(std::fs::metadata(path)?)?;
    let file = File::open(path)?;
    ensure_regular(file.metadata()?)?;
    Ok(file)
}

/// Read-only cursor over a byte buffer.
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Cursor { data, pos: 0 }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn skip(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.data.len());
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.remaining() < n {
            return None;
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Some(slice)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    pub fn u16_be(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))
    }

    pub fn u32_be(&mut self) -> Option<u32> {
        self.take(4)
            .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    pub fn u64_be(&mut self) -> Option<u64> {
        self.take(8)
            .map(|s| u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }

    pub fn u16_le(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]]))
    }

    pub fn u32_le(&mut self) -> Option<u32> {
        self.take(4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    /// Reads `n` bytes and interprets them as UTF-8, replacing invalid
    /// sequences rather than failing: a slightly damaged name is better than a
    /// skipped file.
    pub fn utf8(&mut self, n: usize) -> Option<String> {
        self.take(n)
            .map(|s| String::from_utf8_lossy(s).into_owned())
    }
}

/// Reads exactly `len` bytes at offset `offset`.
pub fn read_at(file: &mut File, offset: u64, len: usize) -> Result<Vec<u8>, TagError> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Reads up to `len` bytes at offset `offset`, without failing if the file is
/// shorter.
pub fn read_at_most(file: &mut File, offset: u64, len: usize) -> Result<Vec<u8>, TagError> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    let mut total = 0;
    while total < len {
        match file.read(&mut buf[total..])? {
            0 => break,
            n => total += n,
        }
    }
    buf.truncate(total);
    Ok(buf)
}

/// ID3v2 "syncsafe" integer: 4 bytes carrying 7 useful bits each.
pub fn syncsafe(bytes: &[u8]) -> u32 {
    let mut value = 0u32;
    for &b in bytes.iter().take(4) {
        value = (value << 7) | (b & 0x7F) as u32;
    }
    value
}

/// Converts stream ticks or samples to milliseconds, without an overflowing
/// intermediate product. An unrepresentable duration or zero rate is unknown.
pub(super) fn duration_ms(units: u64, rate: u32) -> Option<u64> {
    let milliseconds = (u128::from(units) * 1000).checked_div(u128::from(rate))?;
    u64::try_from(milliseconds).ok()
}

/// Average encoded bitrate in kbit/s, if it fits the catalogue field.
pub(super) fn bitrate_kbps(bytes: u64, milliseconds: u64) -> Option<u32> {
    let bitrate = (u128::from(bytes) * 8).checked_div(u128::from(milliseconds))?;
    u32::try_from(bitrate).ok()
}

/// Converts an 80-bit "extended" float (used by AIFF) into an `f64`.
pub fn extended80_to_f64(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 10 {
        return None;
    }
    let sign = if bytes[0] & 0x80 != 0 { -1.0 } else { 1.0 };
    let exponent = (((bytes[0] & 0x7F) as i32) << 8) | bytes[1] as i32;
    let mut mantissa = 0u64;
    for &b in &bytes[2..10] {
        mantissa = (mantissa << 8) | b as u64;
    }
    if exponent == 0 && mantissa == 0 {
        return Some(0.0);
    }
    if exponent == 0x7FFF {
        return None; // infinity or NaN: unusable value
    }
    Some(sign * (mantissa as f64) * 2f64.powi(exponent - 16383 - 63))
}

#[cfg(test)]
#[path = "bytes_tests.rs"]
mod tests;
