//! Reading of FLAC files: STREAMINFO block (properties) and VORBIS_COMMENT
//! block (tags).
//!
//! Reference: <https://xiph.org/flac/format.html>

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use super::bytes::{Cursor, bitrate_kbps, read_at};
use super::{RawTags, TagError};

const BLOCK_STREAMINFO: u8 = 0;
const BLOCK_VORBIS_COMMENT: u8 = 4;
const BLOCK_PICTURE: u8 = 6;

/// Reads the tags and the audio properties of an open FLAC file.
///
/// `file_size` serves to estimate the bitrate from the length of the audio
/// data, which the format never states. An ID3v2 tag placed ahead of the
/// `fLaC` signature by an old encoder is skipped; if no signature turns up
/// there either, the call fails with [`TagError::UnrecognizedFormat`].
pub fn read(file: &mut File, file_size: u64) -> Result<RawTags, TagError> {
    let mut tags = RawTags::default();
    tags.properties.container = "flac".into();
    tags.properties.codec = "flac".into();
    tags.properties.lossless = true;

    // Some encoders place an ID3v2 tag before the fLaC signature.
    let start = super::id3::skip_id3v2(file)?;

    let header = read_at(file, start, 4)?;
    if &header[..4] != b"fLaC" {
        return Err(TagError::UnrecognizedFormat);
    }

    let mut offset = start + 4;
    let audio_start = loop {
        if offset + 4 > file_size {
            return Err(TagError::Malformed("unterminated FLAC metadata"));
        }
        let first = offset == start + 4;
        let head = read_at(file, offset, 4)?;
        let is_last = head[0] & 0x80 != 0;
        let block_type = head[0] & 0x7F;
        let length = ((head[1] as u64) << 16) | ((head[2] as u64) << 8) | head[3] as u64;
        offset += 4;

        if offset + length > file_size {
            return Err(TagError::Malformed("truncated FLAC metadata block"));
        }
        if first && block_type != BLOCK_STREAMINFO {
            return Err(TagError::Malformed("missing initial FLAC STREAMINFO"));
        }

        match block_type {
            BLOCK_STREAMINFO => {
                if !first {
                    return Err(TagError::Malformed("duplicate FLAC STREAMINFO"));
                }
                if length != 34 {
                    return Err(TagError::Malformed("invalid FLAC STREAMINFO length"));
                }
                let body = read_at(file, offset, 34)?;
                read_streaminfo(&body, &mut tags)?;
            }
            BLOCK_VORBIS_COMMENT => {
                // Guard: an oversized comment block is suspect.
                let capped = length.min(8 * 1024 * 1024) as usize;
                let body = read_at(file, offset, capped)?;
                parse_vorbis_comment(&body, &mut tags);
            }
            BLOCK_PICTURE if !tags.has_embedded_art => {
                tags.has_embedded_art = picture_has_data(file, offset, length)?;
            }
            _ => {}
        }

        offset += length;
        if is_last {
            break offset;
        }
    };

    // Keep native comments first, then retain legacy ID3 fields and values.
    if start > 0 {
        super::id3::read_id3v2(file, &mut tags)?;
    }

    // Actual bitrate: size of the audio alone, excluding metadata.
    if let Some(ms) = tags.properties.duration_ms
        && file_size > audio_start
    {
        tags.properties.bitrate_kbps = bitrate_kbps(file_size - audio_start, ms);
    }

    Ok(tags)
}

// Check the length fields and the URI marker without loading the image.
pub(super) fn picture_has_data(
    reader: &mut (impl Read + Seek),
    offset: u64,
    length: u64,
) -> Result<bool, TagError> {
    let Some(available) = length.checked_sub(32) else {
        return Ok(false);
    };
    fn size_at(reader: &mut (impl Read + Seek), position: u64) -> Result<u64, TagError> {
        let mut bytes = [0; 4];
        reader.seek(SeekFrom::Start(position))?;
        reader.read_exact(&mut bytes)?;
        Ok(u64::from(u32::from_be_bytes(bytes)))
    }
    let mime_len = size_at(reader, offset + 4)?;
    let Some(available) = available.checked_sub(mime_len) else {
        return Ok(false);
    };
    if mime_len == 3 {
        let mut mime = [0; 3];
        reader.read_exact(&mut mime)?;
        if &mime == b"-->" {
            return Ok(false);
        }
    }
    let description_len = size_at(reader, offset + 8 + mime_len)?;
    let Some(available) = available.checked_sub(description_len) else {
        return Ok(false);
    };
    let data_len = size_at(reader, offset + 28 + mime_len + description_len)?;
    Ok(data_len != 0 && data_len <= available)
}

/// STREAMINFO: 34 bytes including a 64-bit field that packs sample rate
/// (20 b), channels (3 b), bit depth (5 b) and the total number of samples
/// (36 b).
pub(super) fn read_streaminfo(body: &[u8], tags: &mut RawTags) -> Result<(), TagError> {
    let mut c = Cursor::new(body);
    c.skip(2 + 2 + 3 + 3); // blocksize min/max, framesize min/max
    let packed = c
        .u64_be()
        .ok_or(TagError::Malformed("STREAMINFO too short"))?;

    let sample_rate = (packed >> 44) as u32 & 0x0F_FFFF;
    let channels = ((packed >> 41) & 0x07) as u16 + 1;
    let bit_depth = ((packed >> 36) & 0x1F) as u16 + 1;
    let total_samples = packed & 0x0F_FFFF_FFFF;

    if sample_rate == 0 {
        return Err(TagError::Malformed("zero sample rate"));
    }
    tags.properties.sample_rate = Some(sample_rate);
    tags.properties.channels = Some(channels);
    tags.properties.bit_depth = Some(bit_depth);
    if total_samples > 0 {
        tags.properties.duration_ms = Some(total_samples * 1000 / sample_rate as u64);
    }
    Ok(())
}

/// Vorbis comment block, shared by FLAC, Ogg Vorbis and Opus.
///
/// Format: `vendor_len` (u32 LE) + vendor, then `count` (u32 LE) followed by
/// that many entries of `len` (u32 LE) + `KEY=value` in UTF-8.
pub(crate) fn parse_vorbis_comment(body: &[u8], tags: &mut RawTags) {
    tags.finish_positional_pairs();
    for_each_vorbis_comment(body, |key, value| {
        if key.eq_ignore_ascii_case("metadata_block_picture") {
            if !tags.has_embedded_art {
                tags.has_embedded_art = comment_picture(value).is_some();
            }
        } else {
            tags.insert(key, value);
        }
    });
}

pub(super) fn for_each_vorbis_comment(body: &[u8], mut visit: impl FnMut(&str, &str)) {
    let mut c = Cursor::new(body);
    let Some(vendor_len) = c.u32_le() else { return };
    c.skip(vendor_len as usize);
    let Some(count) = c.u32_le() else { return };

    // An absurd count signals a corrupted block: stop cleanly.
    let count = count.min(10_000);
    for _ in 0..count {
        let Some(len) = c.u32_le() else { return };
        if len as usize > c.remaining() {
            return;
        }
        let Some(entry) = c.utf8(len as usize) else {
            return;
        };
        if let Some((key, value)) = entry.split_once('=') {
            visit(key, value);
        }
    }
}

pub(super) fn comment_picture(value: &str) -> Option<lofty::picture::Picture> {
    let (picture, _) = lofty::picture::Picture::from_flac_bytes(
        value.as_bytes(),
        true,
        lofty::config::ParsingMode::Strict,
    )
    .ok()?;
    crate::artwork::is_embedded_picture(&picture).then_some(picture)
}

#[cfg(test)]
#[path = "flac_tests.rs"]
mod tests;
