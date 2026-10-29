//! DSDIFF 1.5 framed DST, with bounded metadata and exact original-bit CRC.
use std::io::{Read, Seek, SeekFrom};

use super::{DsdError, container};

const MAX_FRAMES: usize = 2_000_000;
const MAX_FRAME_BYTES: u64 = 1024 * 1024;

pub(super) struct Frame {
    offset: u64,
    bytes: usize,
    crc: Option<u32>,
}
pub(super) struct Layout {
    pub frames: Vec<Frame>,
}

pub(super) fn inspect(
    file: &mut (impl Read + Seek),
    start: u64,
    end: u64,
) -> Result<Layout, DsdError> {
    let info = container::chunk(file, start, end)?;
    if info.id != *b"FRTE" || info.size != 6 {
        return Err(DsdError("DST requires an initial FRTE chunk".into()));
    }
    let data = container::bytes::<6>(file, info.body)?;
    let count = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if count == 0 || count > MAX_FRAMES || data[4..] != [0, 75] {
        return Err(DsdError("unsupported DST frame count/rate".into()));
    }
    let mut frames: Vec<Frame> = Vec::new();
    let mut at = info.next;
    let mut crcs = 0;
    let mut pending = false;
    let mut unknown = 0;
    while at < end {
        let item = container::chunk(file, at, end)?;
        match &item.id {
            b"DSTF" => {
                if frames.len() >= count || item.size == 0 || item.size > MAX_FRAME_BYTES {
                    return Err(DsdError("invalid DST frame extent/count".into()));
                }
                frames.push(Frame {
                    offset: item.body,
                    bytes: item.size as usize,
                    crc: None,
                });
                pending = true;
            }
            b"DSTC" if pending && item.size == 4 => {
                let crc = u32::from_be_bytes(container::bytes::<4>(file, item.body)?);
                if let Some(frame) = frames.last_mut() {
                    frame.crc = Some(crc);
                }
                crcs += 1;
                pending = false;
            }
            b"FRTE" | b"DSTC" => return Err(DsdError("invalid DST frame/CRC ordering".into())),
            _ => {
                unknown += 1;
                if unknown > 65_536 {
                    return Err(DsdError("DST unknown chunk count exceeds budget".into()));
                }
            }
        }
        at = item.next;
    }
    if frames.len() != count || (crcs != 0 && crcs != count) {
        return Err(DsdError("incomplete DST frames/CRCs".into()));
    }
    Ok(Layout { frames })
}

pub(super) struct Reader {
    layout: Layout,
    decoder: dst_decoder::decoder::DstDecoder,
    encoded: Vec<u8>,
}
impl Reader {
    pub fn new(layout: Layout, channels: usize, rate: u32) -> Result<Self, DsdError> {
        let decoder = dst_decoder::decoder::DstDecoder::new(channels, rate as usize)
            .map_err(|e| DsdError(format!("DST profile: {e}")))?;
        Ok(Self {
            layout,
            decoder,
            encoded: Vec::new(),
        })
    }
    pub fn frame_bytes(&self) -> usize {
        self.decoder.dsd_frame_bytes()
    }
    pub fn read(
        &mut self,
        file: &mut (impl Read + Seek),
        index: usize,
        output: &mut [u8],
    ) -> Result<(), DsdError> {
        let frame = self
            .layout
            .frames
            .get(index)
            .ok_or_else(|| DsdError("DST frame outside source".into()))?;
        self.encoded.resize(frame.bytes, 0);
        file.seek(SeekFrom::Start(frame.offset))?;
        file.read_exact(&mut self.encoded)?;
        let written = decode(&mut self.decoder, &self.encoded, output)?;
        if written != output.len() {
            return Err(DsdError("DST returned an incomplete original frame".into()));
        }
        if frame.crc.is_some_and(|expected| crc(output) != expected) {
            return Err(DsdError("DST original-bit CRC mismatch".into()));
        }
        Ok(())
    }
}

// Keep third-party panics at the same terminal error boundary as other native
// codecs. The owning RawSource retires its decoder before any publication.
pub(super) fn decode(
    decoder: &mut dst_decoder::decoder::DstDecoder,
    data: &[u8],
    output: &mut [u8],
) -> Result<usize, DsdError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decoder.decode_frame(data, output)
    }))
    .map_err(|_| DsdError("DST decoder failed".into()))?
    .map_err(|e| DsdError(format!("DST frame: {e}")))
}

// DSDIFF 1.5 §3.4.3: x^32 + x^31 + x^4 + 1, initial zero, MSB first,
// no reflection or final complement. This is not the usual Ethernet CRC-32.
fn crc(data: &[u8]) -> u32 {
    let mut value = 0u32;
    for &byte in data {
        value ^= u32::from(byte) << 24;
        for _ in 0..8 {
            value = (value << 1)
                ^ if value & 0x8000_0000 != 0 {
                    0x8000_0011
                } else {
                    0
                };
        }
    }
    value
}

#[cfg(test)]
#[path = "dst_tests.rs"]
mod tests;
