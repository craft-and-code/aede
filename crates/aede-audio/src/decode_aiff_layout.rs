//! Read source-established AIFF speaker roles before the count-only demuxer.
use super::DecodeError;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use symphonia::core::audio::Channels;

fn invalid() -> DecodeError {
    DecodeError("invalid or unsupported AIFF channel layout".into())
}

pub(super) fn inspect(file: &mut File) -> Result<Option<Channels>, DecodeError> {
    let result = inspect_inner(file);
    file.seek(SeekFrom::Start(0))
        .map_err(|e| DecodeError(e.to_string()))?;
    result
}
fn inspect_inner(file: &mut File) -> Result<Option<Channels>, DecodeError> {
    let mut header = [0; 12];
    file.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
    if file.read_exact(&mut header).is_err()
        || &header[..4] != b"FORM"
        || !matches!(&header[8..], b"AIFF" | b"AIFC")
    {
        return Ok(None);
    }
    let length = u64::from(u32::from_be_bytes(
        header[4..8].try_into().map_err(|_| invalid())?,
    )) + 8;
    if length < 12 || length > file.metadata().map_err(|_| invalid())?.len() {
        return Err(invalid());
    }
    let mut at = 12;
    let mut count = None;
    let mut layout = None;
    let mut chunks = 0;
    while at < length {
        chunks += 1;
        if chunks > 65536 || length - at < 8 {
            return Err(invalid());
        }
        file.seek(SeekFrom::Start(at)).map_err(|_| invalid())?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).map_err(|_| invalid())?;
        let size = u64::from(u32::from_be_bytes(
            chunk[4..].try_into().map_err(|_| invalid())?,
        ));
        let end = at
            .checked_add(8 + size + (size & 1))
            .filter(|end| *end <= length)
            .ok_or_else(invalid)?;
        match &chunk[..4] {
            b"COMM" => {
                if count.is_some() || size < 18 {
                    return Err(invalid());
                }
                let mut bytes = [0; 2];
                file.read_exact(&mut bytes).map_err(|_| invalid())?;
                count = Some(u16::from_be_bytes(bytes));
            }
            b"CHAN" => {
                if layout.is_some() || size != 12 {
                    return Err(invalid());
                }
                let mut bytes = [0; 12];
                file.read_exact(&mut bytes).map_err(|_| invalid())?;
                let word =
                    |i| u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                layout = Some((word(0), word(4), word(8)));
            }
            _ => {}
        }
        at = end;
    }
    let count = count.ok_or_else(invalid)?;
    // These Apple CHAN tags describe PCM already in ascending mask order.
    // Other tags may require a permutation; never relabel their samples.
    let mask = match layout {
        Some((0x10000, mask, 0)) => mask,
        Some((tag, 0, 0)) if tag & 65535 == u32::from(count) => match (tag >> 16, count) {
            (100, 1) => 4,
            (101, 2) => 3,
            (108, 4) => 0x33,
            (113, 3) => 7,
            (121, 6) => 0x3f,
            (126, 8) => 0xff,
            _ => return Err(invalid()),
        },
        None if count == 1 => 4,
        None if count == 2 => 3,
        _ => return Err(invalid()),
    };
    let mask = Channels::from_bits(mask)
        .filter(|m| m.count() == usize::from(count) && (1..=8).contains(&count))
        .ok_or_else(invalid)?;
    Ok(Some(mask))
}
