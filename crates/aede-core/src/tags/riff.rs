//! WAV (RIFF) and AIFF (IFF).
//!
//! Two very similar chunk containers, one little-endian, the other
//! big-endian. Both can carry a full ID3v2 chunk on top of their own fields,
//! which are historically poor.

use std::fs::File;

use super::bytes::{Cursor, extended80_to_f64, read_at, read_at_most};
use super::{RawTags, TagError};

/// Maximum size of a metadata chunk loaded into memory.
const MAX_META_CHUNK: usize = 16 * 1024 * 1024;

/// Reads the tags and the audio properties of an open WAV file.
///
/// `file_size` bounds the chunk walk rather than the `RIFF` header, which is
/// routinely wrong on files written by a recorder that never came back to fix
/// it. Tags are gathered from the `LIST`/`INFO` chunk and from an embedded
/// ID3v2 chunk alike; both contribute to the same fields.
pub fn read_wav(file: &mut File, file_size: u64) -> Result<RawTags, TagError> {
    let mut tags = RawTags::default();
    tags.properties.container = "wav".into();

    let mut byte_rate = 0u32;
    let mut data_size = None;
    let mut offset = 12u64; // "RIFF" + size + "WAVE"

    while offset + 8 <= file_size {
        let header = read_at_most(file, offset, 8)?;
        if header.len() < 8 {
            break;
        }
        let id = [header[0], header[1], header[2], header[3]];
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as u64;
        let body = offset + 8;
        if body + size > file_size {
            break;
        }

        match &id {
            b"fmt " => {
                if !tags.properties.codec.is_empty() {
                    return Err(TagError::Malformed("duplicate WAV format chunk"));
                }
                let data = read_at_most(file, body, size.min(40) as usize)?;
                let mut c = Cursor::new(&data);
                let truncated = || TagError::Malformed("truncated WAV format chunk");
                let mut format = c.u16_le().ok_or_else(truncated)?;
                let channels = c.u16_le().ok_or_else(truncated)?;
                let rate = c.u32_le().ok_or_else(truncated)?;
                byte_rate = c.u32_le().ok_or_else(truncated)?;
                c.u16_le().ok_or_else(truncated)?; // block alignment
                let mut bits = c.u16_le().ok_or_else(truncated)?;
                if format == 0xfffe {
                    let (subtype, valid_bits) = extensible_subtype(&mut c, size)?;
                    format = subtype;
                    // The extensible format separates sample precision from
                    // the padded storage width used by block alignment.
                    if format == 1 && valid_bits > 0 && valid_bits <= bits {
                        bits = valid_bits;
                    }
                }

                if channels > 0 {
                    tags.properties.channels = Some(channels);
                }
                if rate > 0 {
                    tags.properties.sample_rate = Some(rate);
                }
                tags.properties.codec = match format {
                    1 => "pcm".into(),
                    3 => "pcm_float".into(),
                    other => format!("wav_{other:#x}"),
                };
                tags.properties.lossless = matches!(format, 1 | 3);
                // Compressed word widths (for example A-law's eight bits)
                // do not establish decoded linear PCM precision.
                tags.properties.bit_depth = (tags.properties.lossless && bits > 0).then_some(bits);
            }
            b"data" => {
                if data_size.replace(size).is_some() {
                    return Err(TagError::Malformed("duplicate WAV audio data chunk"));
                }
            }
            b"LIST" => {
                let capped = size.min(MAX_META_CHUNK as u64) as usize;
                let data = read_at_most(file, body, capped)?;
                if data.len() >= 4 && &data[..4] == b"INFO" {
                    read_info_list(&data[4..], &mut tags);
                }
            }
            b"id3 " | b"ID3 " => {
                let capped = size.min(MAX_META_CHUNK as u64) as usize;
                let data = read_at_most(file, body, capped)?;
                super::id3::read_id3v2_buffer(&data, &mut tags);
            }
            _ => {}
        }

        // RIFF chunks are aligned on an even number of bytes.
        offset = body + size + (size % 2);
    }

    if tags.properties.codec.is_empty() {
        return Err(TagError::Malformed("missing WAV format chunk"));
    }
    if let Some(size) = data_size {
        tags.properties.duration_ms = super::bytes::duration_ms(size, byte_rate);
    }
    if let Some(rate) = byte_rate.checked_mul(8)
        && rate > 0
    {
        tags.properties.bitrate_kbps = Some(rate / 1000);
    }
    Ok(tags)
}

/// Reads the WAVEFORMATEXTENSIBLE subformat rather than assuming integer PCM.
///
/// The GUID can also name compressed or vendor-specific formats. Only the
/// standard WAVEFORMATEX suffix permits interpreting its first word as a
/// format tag; an unknown GUID remains unknown and is never called lossless.
/// See <https://learn.microsoft.com/en-us/windows/win32/api/mmreg/ns-mmreg-waveformatextensible>.
fn extensible_subtype(cursor: &mut Cursor<'_>, chunk_size: u64) -> Result<(u16, u16), TagError> {
    let truncated = || TagError::Malformed("truncated extensible WAV format");
    let extension_size = cursor.u16_le().ok_or_else(truncated)?;
    if extension_size < 22 {
        return Err(TagError::Malformed("undersized extensible WAV format"));
    }
    if u64::from(extension_size) > chunk_size.saturating_sub(cursor.position() as u64) {
        return Err(truncated());
    }
    let valid_bits = cursor.u16_le().ok_or_else(truncated)?;
    cursor.u32_le().ok_or_else(truncated)?; // channel mask
    let subtype = cursor.u32_le().ok_or_else(truncated)?;
    let suffix = cursor.take(12).ok_or_else(truncated)?;
    const WAVEFORMATEX_SUFFIX: &[u8] = &[0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
    let format = if suffix == WAVEFORMATEX_SUFFIX {
        u16::try_from(subtype).unwrap_or(0xfffe)
    } else {
        0xfffe
    };
    Ok((format, valid_bits))
}

/// `LIST/INFO` chunk: the handful of standard WAV fields.
fn read_info_list(data: &[u8], tags: &mut RawTags) {
    tags.finish_label_pairs();
    let mut c = Cursor::new(data);
    while c.remaining() >= 8 {
        let Some(id) = c.take(4) else { break };
        let id = [id[0], id[1], id[2], id[3]];
        let Some(size) = c.u32_le() else { break };
        let size = size as usize;
        if size > c.remaining() {
            break;
        }
        let Some(value) = c.utf8(size) else { break };
        if size % 2 == 1 {
            c.skip(1);
        }
        let value = value.trim_end_matches('\0').trim().to_string();
        let key = match &id {
            b"INAM" => "title",
            b"IART" => "artist",
            b"IPRD" => "album",
            b"ICRD" => "date",
            b"IGNR" => "genre",
            b"ITRK" => "tracknumber",
            b"ICMT" => "comment",
            b"IPUB" => "label",
            b"ICOP" => "copyright",
            b"IENG" => "engineer",
            b"ISFT" => "encodedby",
            _ => continue,
        };
        tags.insert(key, value);
    }
}

/// Reads the tags and the audio properties of an open AIFF or AIFC file.
///
/// `file_size` bounds the chunk walk, the `FORM` header being no more reliable
/// here than in WAV. The native `NAME`, `AUTH` and `ANNO` chunks carry very
/// little, so most real files are described by their `ID3 ` chunk. An AIFC
/// compression name in `COMM` overrides the `pcm` default. Integer PCM and the
/// known `fl32`/`fl64` floating PCM encodings remain lossless; other encodings
/// are not assumed to preserve samples. Their packet counts and sample-size
/// fields do not necessarily describe decoded PCM, so duration and bit depth
/// remain unknown for those codecs.
pub fn read_aiff(file: &mut File, file_size: u64) -> Result<RawTags, TagError> {
    let mut tags = RawTags::default();
    tags.properties.container = "aiff".into();
    tags.properties.codec = "pcm".into();
    tags.properties.lossless = true;

    let aifc = read_at(file, 8, 4)?.as_slice() == b"AIFC";
    let common_size = if aifc { 22 } else { 18 };
    let mut found_common = false;
    let mut offset = 12u64; // "FORM" + size + "AIFF"

    while offset + 8 <= file_size {
        let header = read_at_most(file, offset, 8)?;
        if header.len() < 8 {
            break;
        }
        let id = [header[0], header[1], header[2], header[3]];
        let size = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as u64;
        let body = offset + 8;
        if body + size > file_size {
            break;
        }

        match &id {
            b"COMM" => {
                if size < common_size as u64 {
                    return Err(TagError::Malformed("truncated AIFF common chunk"));
                }
                if found_common {
                    return Err(TagError::Malformed("duplicate AIFF common chunk"));
                }
                found_common = true;
                let data = read_at(file, body, common_size)?;
                let mut c = Cursor::new(&data);
                let channels = c.u16_be().unwrap_or(0);
                let frames = c.u32_be().unwrap_or(0);
                let bits = c.u16_be().unwrap_or(0);
                let rate = c
                    .take(10)
                    .and_then(extended80_to_f64)
                    .filter(|rate| (1.0..=f64::from(u32::MAX)).contains(&rate.round()))
                    .unwrap_or(0.0);

                // AIFC: the real codec follows, on 4 bytes. Only known PCM
                // encodings share the duration and precision rules below.
                if let Some(codec) = c.take(4) {
                    let name = String::from_utf8_lossy(codec).trim().to_lowercase();
                    if !matches!(name.as_str(), "" | "none" | "sowt" | "twos") {
                        tags.properties.lossless = matches!(name.as_str(), "fl32" | "fl64");
                        tags.properties.codec = name;
                    }
                }
                if channels > 0 {
                    tags.properties.channels = Some(channels);
                }
                if rate > 0.0 {
                    tags.properties.sample_rate = Some(rate.round() as u32);
                }
                if tags.properties.lossless {
                    if bits > 0 {
                        tags.properties.bit_depth = Some(bits);
                    }
                    if rate > 0.0 {
                        tags.properties.duration_ms = Some((frames as f64 * 1000.0 / rate) as u64);
                        let bitrate = rate * channels as f64 * bits as f64 / 1000.0;
                        tags.properties.bitrate_kbps = Some(bitrate as u32);
                    }
                }
            }
            b"NAME" => insert_iff_text(file, body, size, "title", &mut tags)?,
            b"AUTH" => insert_iff_text(file, body, size, "artist", &mut tags)?,
            b"ANNO" => insert_iff_text(file, body, size, "comment", &mut tags)?,
            b"(c) " => insert_iff_text(file, body, size, "copyright", &mut tags)?,
            b"ID3 " | b"id3 " => {
                let capped = size.min(MAX_META_CHUNK as u64) as usize;
                let data = read_at_most(file, body, capped)?;
                super::id3::read_id3v2_buffer(&data, &mut tags);
            }
            _ => {}
        }

        offset = body + size + (size % 2);
    }
    if !found_common {
        return Err(TagError::Malformed("missing AIFF common chunk"));
    }
    Ok(tags)
}

fn insert_iff_text(
    file: &mut File,
    offset: u64,
    size: u64,
    key: &str,
    tags: &mut RawTags,
) -> Result<(), TagError> {
    let data = read_at_most(file, offset, size.min(4096) as usize)?;
    tags.insert(key, String::from_utf8_lossy(&data).into_owned());
    Ok(())
}

#[cfg(test)]
#[path = "riff_tests.rs"]
mod tests;
