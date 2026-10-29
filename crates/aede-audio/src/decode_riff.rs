//! Validate regular-file WAVE extents before a reader can turn truncation into EOF.
use super::DecodeError;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};

fn invalid() -> DecodeError {
    DecodeError("invalid or truncated RIFF/WAVE extent".into())
}

pub(super) fn validate(file: &mut File, start: u64) -> Result<(), DecodeError> {
    let result = inspect(file, start);
    file.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
    result
}

fn inspect(file: &mut File, start: u64) -> Result<(), DecodeError> {
    file.seek(SeekFrom::Start(start)).map_err(|_| invalid())?;
    let mut header = [0; 12];
    match file.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
        Err(_) => return Err(invalid()),
    }
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Ok(());
    }
    let size = 8 + u64::from(u32::from_le_bytes([
        header[4], header[5], header[6], header[7],
    ]));
    let end = start.checked_add(size).ok_or_else(invalid)?;
    if size < 12 || end > file.metadata().map_err(|_| invalid())?.len() {
        return Err(invalid());
    }
    let mut at = start + 12;
    let mut chunks = 0;
    let mut stride = None;
    while at < end {
        chunks += 1;
        if chunks > 65536 || end - at < 8 {
            return Err(invalid());
        }
        file.seek(SeekFrom::Start(at)).map_err(|_| invalid())?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).map_err(|_| invalid())?;
        let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
        // RIFF pads odd chunks to a word boundary, outside the declared payload.
        let next = at
            .checked_add(8 + size + (size & 1))
            .filter(|n| *n <= end)
            .ok_or_else(invalid)?;
        if &chunk[..4] == b"fmt " {
            stride = pcm_stride(file, size)?;
        } else if &chunk[..4] == b"data" && stride.is_some_and(|n| !size.is_multiple_of(n)) {
            // The pinned packetizer rounds partial blocks down to ordinary EOF.
            return Err(invalid());
        }
        at = next;
    }
    Ok(())
}

fn pcm_stride(file: &mut File, size: u64) -> Result<Option<u64>, DecodeError> {
    if size < 16 {
        return Err(invalid());
    }
    let mut fmt = [0; 40];
    file.read_exact(&mut fmt[..16]).map_err(|_| invalid())?;
    let tag = u16::from_le_bytes([fmt[0], fmt[1]]);
    let pcm = match tag {
        1 | 3 => true,
        0xfffe if size >= 40 => {
            file.read_exact(&mut fmt[16..]).map_err(|_| invalid())?;
            if matches!(&fmt[24..28], [1, 0, 0, 0] | [3, 0, 0, 0])
                && fmt[28..40] == [0x21, 7, 0xd3, 0x11, 0x86, 0x44, 0xc8, 0xc1, 0xca, 0, 0, 0]
            {
                // B-format coefficients need a spatial decoder, not speaker masks.
                return Err(DecodeError(
                    "Ambisonic WAVE requires spatial decoding".into(),
                ));
            }
            matches!(&fmt[24..28], [1, 0, 0, 0] | [3, 0, 0, 0])
                && fmt[28..40] == [0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]
        }
        _ => false,
    };
    if !pcm {
        return Ok(None);
    }
    let channels = u64::from(u16::from_le_bytes([fmt[2], fmt[3]]));
    let mask = u32::from_le_bytes([fmt[20], fmt[21], fmt[22], fmt[23]]);
    if channels > 2 && mask == 0 {
        return Err(DecodeError(
            "multichannel WAVE PCM requires explicit speaker positions".into(),
        ));
    }
    if mask != 0 && (u64::from(mask.count_ones()) != channels || mask & !0x3ffff != 0) {
        return Err(DecodeError(
            "WAVE speaker mask disagrees with its channel count or named positions".into(),
        ));
    }
    let bits = u64::from(u16::from_le_bytes([fmt[14], fmt[15]]));
    let stride = channels * bits.div_ceil(8);
    if stride == 0 || stride != u64::from(u16::from_le_bytes([fmt[12], fmt[13]])) {
        return Err(invalid());
    }
    Ok(Some(stride))
}
