//! Bounded original-bit SACD track export as seekable uncompressed DSDIFF.
use super::{DsdError, Info, RawSource, sacd::Selection};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    time::SystemTime,
};

/// Exact DFF length for a channel count and whole-byte source length.
pub fn size(channels: usize, samples: u64) -> Result<u64, DsdError> {
    if !(1..=6).contains(&channels) || samples == 0 || !samples.is_multiple_of(8) {
        return Err(DsdError("unsupported DFF export dimensions".into()));
    }
    samples
        .checked_div(8)
        .and_then(|n| n.checked_mul(channels as u64))
        .and_then(|n| n.checked_add(108 + 4 * channels as u64))
        .ok_or_else(|| DsdError("DFF export size overflow".into()))
}
fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend(id);
    out.extend((body.len() as u64).to_be_bytes());
    out.extend(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
}
fn header(info: Info) -> Result<Vec<u8>, DsdError> {
    let ids: &[&[u8; 4]] = match (info.channels, info.channel_mask) {
        (1, 4) => &[b"C   "],
        (1, 1) => &[b"SLFT"],
        (2, 3) => &[b"SLFT", b"SRGT"],
        (3, 7) => &[b"MLFT", b"MRGT", b"C   "],
        (4, 0x603) => &[b"MLFT", b"MRGT", b"LS  ", b"RS  "],
        (5, 0x607) => &[b"MLFT", b"MRGT", b"C   ", b"LS  ", b"RS  "],
        (6, 0x60f) => &[b"MLFT", b"MRGT", b"C   ", b"LFE ", b"LS  ", b"RS  "],
        _ => return Err(DsdError("unsupported DFF export speaker layout".into())),
    };
    let length = size(info.channels, info.samples)?;
    let mut out = Vec::new();
    out.extend(b"FRM8");
    out.extend((length - 12).to_be_bytes());
    out.extend(b"DSD ");
    chunk(&mut out, b"FVER", &0x01050000u32.to_be_bytes());
    let mut prop = b"SND ".to_vec();
    chunk(&mut prop, b"FS  ", &info.sample_rate.to_be_bytes());
    let mut channels = (info.channels as u16).to_be_bytes().to_vec();
    for id in ids {
        channels.extend_from_slice(*id);
    }
    chunk(&mut prop, b"CHNL", &channels);
    chunk(&mut prop, b"CMPR", b"DSD \0");
    chunk(&mut out, b"PROP", &prop);
    out.extend(b"DSD ");
    out.extend((length - out.len() as u64 - 8).to_be_bytes());
    Ok(out)
}
#[derive(PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
}
fn stamp(file: &File) -> io::Result<Stamp> {
    let m = file.metadata()?;
    if !m.is_file() {
        return Err(io::Error::other(
            "SACD export source must be a regular file",
        ));
    }
    Ok(Stamp {
        bytes: m.len(),
        modified: m.modified()?,
    })
}
/// A selected native source exposed as a complete DFF, without a temporary image.
pub struct Reader {
    source: RawSource,
    check: File,
    stamp: Stamp,
    header: Vec<u8>,
    length: u64,
    position: u64,
    pending: Vec<u8>,
    offset: usize,
    failed: bool,
}
impl Reader {
    /// Validate the cached TOC coordinates on this retained source descriptor.
    pub fn new(file: File, selection: Selection) -> Result<Self, DsdError> {
        let original = stamp(&file)?;
        let check = file.try_clone()?;
        let source = RawSource::from_sacd_selection(file, selection)?;
        let info = source.info();
        let header = header(info)?;
        let length = size(info.channels, info.samples)?;
        let value = Self {
            source,
            check,
            stamp: original,
            header,
            length,
            position: 0,
            pending: Vec::new(),
            offset: 0,
            failed: false,
        };
        value.current()?;
        Ok(value)
    }
    /// Exact generated length, independent of the physical ISO size.
    pub fn len(&self) -> u64 {
        self.length
    }
    /// Native tracks always have a positive original length.
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
    /// Original DSD facts; the exported container is DFF and uncompressed.
    pub fn info(&self) -> Info {
        self.source.info()
    }
    fn current(&self) -> io::Result<()> {
        if self.failed || stamp(&self.check)? != self.stamp {
            Err(io::Error::other(
                "SACD export source changed or reader retired",
            ))
        } else {
            Ok(())
        }
    }
    fn read_inner(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.current()?;
        if out.is_empty() || self.position >= self.length {
            return Ok(0);
        }
        if self.position < self.header.len() as u64 {
            let at = self.position as usize;
            let n = out.len().min(self.header.len() - at);
            out[..n].copy_from_slice(&self.header[at..at + n]);
            self.position += n as u64;
            return Ok(n);
        }
        if self.offset == self.pending.len() {
            let block = self
                .source
                .next_chunk(|| Ok(()))
                .map_err(io::Error::other)?
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "incomplete selected SACD track",
                    )
                })?;
            self.pending = block.bytes;
            for byte in &mut self.pending {
                *byte = byte.reverse_bits();
            }
            self.offset = 0;
        }
        let n = out
            .len()
            .min(self.pending.len() - self.offset)
            .min((self.length - self.position).min(out.len() as u64) as usize);
        out[..n].copy_from_slice(&self.pending[self.offset..self.offset + n]);
        self.offset += n;
        self.position += n as u64;
        self.current()?;
        Ok(n)
    }
}
impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let result = self.read_inner(out);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
impl Reader {
    fn seek_inner(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.current()?;
        let position = match from {
            SeekFrom::Start(v) => Some(v),
            SeekFrom::Current(v) => self.position.checked_add_signed(v),
            SeekFrom::End(v) => self.length.checked_add_signed(v),
        }
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid DFF export position")
        })?;
        let byte = position
            .saturating_sub(self.header.len() as u64)
            .min(self.length - self.header.len() as u64);
        let channels = self.source.info().channels as u64;
        self.source
            .seek(byte / channels * 8)
            .map_err(io::Error::other)?;
        self.pending.clear();
        self.offset = 0;
        let skipped = (byte % channels) as usize;
        if skipped > 0 {
            let block = self
                .source
                .next_chunk(|| Ok(()))
                .map_err(io::Error::other)?
                .ok_or_else(|| io::Error::other("incomplete SACD seek"))?;
            self.pending = block.bytes.into_iter().map(u8::reverse_bits).collect();
            self.offset = skipped;
        }
        self.position = position;
        self.current()?;
        Ok(position)
    }
}
impl Seek for Reader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let result = self.seek_inner(from);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
#[cfg(test)]
#[path = "sacd_export_tests.rs"]
mod tests;
