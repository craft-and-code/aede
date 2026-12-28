//! Ogg container: Vorbis, Opus and FLAC streams.
//!
//! Duration follows the selected codec's programme clock. Native granule
//! lookup seeks to the end; shared inspectors qualify Opus origins/pre-skip
//! and complete Vorbis chains without constructing an audio decoder.
//!
//! References: RFC 3533 (Ogg), RFC 7845 (Opus in Ogg).

use std::fs::File;

use super::bytes::{Cursor, duration_ms, read_at_most};
use super::{RawTags, TagError};

#[path = "ogg_flac.rs"]
mod flac_mapping;

/// Head window large enough to hold the identification header and the comment
/// block, embedded cover art included.
const HEAD_WINDOW: usize = 512 * 1024;
/// Tail window used to locate the last page.
const TAIL_WINDOW: usize = 64 * 1024;

/// Reads the tags and the audio properties of an open Ogg file.
///
/// `file_size` positions the native granule tail window. Codec-specific
/// inspectors qualify programme timing. A file with no readable page in its
/// first window fails with [`TagError::UnrecognizedFormat`].
pub fn read(file: &mut File, file_size: u64) -> Result<RawTags, TagError> {
    let mut tags = RawTags::default();
    tags.properties.container = "ogg".into();

    let head = read_at_most(file, 0, HEAD_WINDOW)?;
    let bounded_head = head.len() == HEAD_WINDOW && (head.len() as u64) < file_size;
    let pages = parse_pages(&head);
    let Some(serial) = audio_serial(&pages) else {
        return Err(TagError::UnrecognizedFormat);
    };
    let packets = reassemble_packets(&pages, serial, 2, bounded_head);

    let Some(identification) = packets.first() else {
        return Err(TagError::Malformed(
            "Ogg stream without identification header",
        ));
    };

    let mut known_flac_duration = false;
    let rate_for_granule = if identification.starts_with(b"\x01vorbis") {
        read_vorbis_identification(identification, &mut tags)
    } else if identification.starts_with(b"OpusHead") {
        read_opus_identification(identification, &mut tags)
    } else if identification.starts_with(b"\x7fFLAC") {
        let limit = flac_mapping::header_packets(identification)?;
        let headers = reassemble_packets(&pages, serial, limit, bounded_head);
        flac_mapping::read(&headers, bounded_head, &mut tags)?;
        known_flac_duration = tags.properties.duration_ms.is_some();
        tags.properties.sample_rate
    } else {
        // Speex and the rest of the Ogg family. Claiming the file and
        // returning an empty result would hide it from the fallback, which
        // knows some of them.
        return Err(TagError::UnrecognizedFormat);
    };

    // The second packet carries the comments.
    if let Some(comment) = packets.get(1) {
        if let Some(body) = comment.strip_prefix(b"\x03vorbis") {
            super::flac::parse_vorbis_comment(body, &mut tags);
        } else if let Some(body) = comment.strip_prefix(b"OpusTags") {
            super::flac::parse_vorbis_comment(body, &mut tags);
        }
    }

    // The exact Vorbis chain inspector expects sequential, single-stream links.
    // A grouped stream's final granule alone cannot determine its programme span.
    let grouped_vorbis = tags.properties.codec == "vorbis" && pages.get(1).is_some_and(|p| p.bos);

    // An Opus granule may start at a nonzero origin. The shared header-only
    // inspector subtracts that origin without constructing an audio decoder.
    if tags.properties.codec == "opus" {
        let timing = aede_audio::decode::probe_file(
            file.try_clone()?,
            &symphonia::core::probe::Hint::new(),
            &symphonia::core::formats::FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
        )
        .map_err(|_| TagError::Malformed("invalid Ogg/Opus stream"))?;
        // A multiplexed file's default probe track can differ from its first
        // physical stream, whose identification and tags were selected above.
        let parameters = &timing
            .format
            .tracks()
            .iter()
            .find(|track| track.id == serial)
            .ok_or(TagError::Malformed("Opus stream timing not found"))?
            .codec_params;
        if parameters.codec != symphonia::core::codecs::CODEC_TYPE_OPUS {
            return Err(TagError::Malformed("selected Ogg stream is not Opus"));
        }
        tags.properties.duration_ms = parameters
            .n_frames
            .and_then(|frames| frames.checked_sub(tags.pre_skip()))
            .and_then(|frames| duration_ms(frames, 48_000));
    } else if let Some(rate) = rate_for_granule.filter(|_| !known_flac_duration && !grouped_vorbis)
    {
        let tail_start = file_size.saturating_sub(TAIL_WINDOW as u64);
        let tail = read_at_most(file, tail_start, TAIL_WINDOW)?;
        if let Some(granule) = last_granule(&tail, serial) {
            tags.properties.duration_ms = duration_ms(granule, rate);
        }
    }

    if tags.properties.codec == "vorbis"
        && !grouped_vorbis
        && let (Some(frames), Some(rate)) = (
            aede_audio::decode::vorbis_chain_frames(file)
                .map_err(|_| TagError::Malformed("invalid sequential Ogg/Vorbis stream"))?,
            rate_for_granule,
        )
    {
        tags.properties.duration_ms = duration_ms(frames, rate);
    }

    // Working fields prefixed with `__` are not metadata.
    tags.fields.retain(|key, _| !key.starts_with("__"));

    Ok(tags)
}

/// Ogg-FLAC picture blocks for on-demand extraction. Other Ogg codecs keep
/// the existing Lofty path. Image interpretation is still delegated to Lofty.
pub(crate) fn flac_pictures(
    file: &mut File,
) -> Result<Option<Vec<lofty::picture::Picture>>, TagError> {
    if !read_at_most(file, 0, 4)?.starts_with(b"OggS") {
        return Ok(None);
    }
    let probe = read_at_most(file, 0, HEAD_WINDOW)?;
    let pages = parse_pages(&probe);
    let Some(serial) = audio_serial(&pages) else {
        return Ok(None);
    };
    let identification = reassemble_packets(&pages, serial, 1, false);
    let Some(first) = identification
        .first()
        .filter(|p| p.starts_with(b"\x7fFLAC"))
    else {
        return Ok(None);
    };
    let limit = flac_mapping::header_packets(first)?;
    // Extraction is on demand; unlike scanning it can spend the same 32 MiB
    // envelope used by the image validator on container metadata.
    let head = read_at_most(file, 0, 32 * 1024 * 1024)?;
    let packets = reassemble_packets(&parse_pages(&head), serial, limit, false);
    let mut images = Vec::new();
    for (kind, body) in flac_mapping::blocks(&packets) {
        match kind {
            4 => super::flac::for_each_vorbis_comment(body, |key, value| {
                if key.eq_ignore_ascii_case("metadata_block_picture")
                    && let Some(picture) = super::flac::comment_picture(value)
                {
                    images.push(picture);
                }
            }),
            6 if flac_mapping::picture_has_data(body)? => {
                let (picture, _) = lofty::picture::Picture::from_flac_bytes(
                    body,
                    false,
                    lofty::config::ParsingMode::Strict,
                )
                .map_err(|_| TagError::Malformed("invalid Ogg FLAC picture"))?;
                images.push(picture);
            }
            _ => {}
        }
    }
    Ok(Some(images))
}

trait PreSkip {
    fn pre_skip(&self) -> u64;
}

impl PreSkip for RawTags {
    /// Opus inserts a pre-skip that must be subtracted from the announced
    /// duration.
    fn pre_skip(&self) -> u64 {
        self.first("__opus_pre_skip")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    }
}

struct Page<'a> {
    serial: u32,
    granule: i64,
    /// Whether the first packet of this page continues the previous packet.
    continued: bool,
    bos: bool,
    segments: Vec<&'a [u8]>,
}

fn audio_serial(pages: &[Page<'_>]) -> Option<u32> {
    let first = pages.first()?;
    // Multiplexed logical streams announce themselves in consecutive BOS pages.
    // Keep the first physical stream as a fallback for legacy unflagged files.
    let audio = pages
        .iter()
        .enumerate()
        .take_while(|(index, page)| *index == 0 || page.bos)
        .map(|(_, page)| page)
        .filter(|page| !page.continued)
        .find(|page| {
            page.segments.first().is_some_and(|segment| {
                segment.starts_with(b"\x01vorbis")
                    || segment.starts_with(b"OpusHead")
                    || segment.starts_with(b"\x7fFLAC")
            })
        });
    Some(audio.unwrap_or(first).serial)
}

fn parse_pages(data: &[u8]) -> Vec<Page<'_>> {
    parse_page_window(data, false)
}

/// A tail starts at an unknown boundary: accept only checksum-valid pages when
/// resynchronising. An aligned head remains a metadata-only structural read.
fn parse_page_window(data: &[u8], resynchronise: bool) -> Vec<Page<'_>> {
    let mut pages = Vec::new();
    let mut offset = 0usize;

    'pages: while offset + 27 <= data.len() {
        if &data[offset..offset + 4] != b"OggS" {
            // Resynchronization: look for the next capture pattern.
            match find(&data[offset + 1..], b"OggS") {
                Some(next) => {
                    offset += 1 + next;
                    continue;
                }
                None => break,
            }
        }
        let header_type = data[offset + 5];
        let serial = u32::from_le_bytes([
            data[offset + 14],
            data[offset + 15],
            data[offset + 16],
            data[offset + 17],
        ]);
        let segment_count = data[offset + 26] as usize;
        let table_start = offset + 27;
        if table_start + segment_count > data.len() {
            if resynchronise {
                offset += 4;
                continue;
            }
            break;
        }
        let table = &data[table_start..table_start + segment_count];
        let mut body = table_start + segment_count;

        let mut segments = Vec::with_capacity(segment_count);
        for &len in table {
            let len = len as usize;
            if body + len > data.len() {
                if resynchronise {
                    offset += 4;
                    continue 'pages;
                }
                return pages;
            }
            segments.push(&data[body..body + len]);
            body += len;
        }

        if resynchronise {
            let checksum = u32::from_le_bytes([
                data[offset + 22],
                data[offset + 23],
                data[offset + 24],
                data[offset + 25],
            ]);
            if data[offset + 4] != 0
                || crate::audit::crc::crc32_ogg_page(&data[offset..body]) != checksum
            {
                offset += 4;
                continue;
            }
        }

        pages.push(Page {
            serial,
            granule: i64::from_le_bytes([
                data[offset + 6],
                data[offset + 7],
                data[offset + 8],
                data[offset + 9],
                data[offset + 10],
                data[offset + 11],
                data[offset + 12],
                data[offset + 13],
            ]),
            continued: header_type & 0x01 != 0,
            bos: header_type & 0x02 != 0,
            segments,
        });
        offset = body;
    }
    pages
}

/// A packet ends on a segment of fewer than 255 bytes. A metadata scan that
/// stops at its read limit may still read complete fields from a comment prefix.
fn reassemble_packets(
    pages: &[Page<'_>],
    serial: u32,
    limit: usize,
    allow_comment_prefix: bool,
) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    let mut current: Vec<u8> = Vec::new();

    for page in pages.iter().filter(|p| p.serial == serial) {
        let mut skip_continuation = page.continued && current.is_empty();
        if !page.continued {
            // A packet that was never completed cannot supply metadata.
            current.clear();
        }
        for segment in &page.segments {
            let ends_packet = segment.len() < 255;
            if skip_continuation {
                skip_continuation = !ends_packet;
                continue;
            }
            current.extend_from_slice(segment);
            if ends_packet {
                packets.push(std::mem::take(&mut current));
                if packets.len() == limit {
                    return packets;
                }
            }
        }
    }
    if allow_comment_prefix && packets.len() == 1 && !current.is_empty() {
        packets.push(current);
    }
    packets
}

fn read_vorbis_identification(packet: &[u8], tags: &mut RawTags) -> Option<u32> {
    tags.properties.codec = "vorbis".into();
    tags.properties.lossless = false;

    let mut c = Cursor::new(&packet[7..]);
    c.skip(4); // version
    let channels = c.u8()?;
    let rate = c.u32_le()?;
    c.skip(4); // maximum bitrate
    let nominal = c.u32_le()?;

    if channels > 0 {
        tags.properties.channels = Some(channels as u16);
    }
    if rate > 0 {
        tags.properties.sample_rate = Some(rate);
    }
    if nominal > 0 && nominal < 10_000_000 {
        tags.properties.bitrate_kbps = Some(nominal / 1000);
    }
    Some(rate)
}

fn read_opus_identification(packet: &[u8], tags: &mut RawTags) -> Option<u32> {
    tags.properties.codec = "opus".into();
    tags.properties.lossless = false;

    let mut c = Cursor::new(&packet[8..]);
    c.skip(1); // version
    let channels = c.u8()?;
    let pre_skip = c.u16_le()?;
    let input_rate = c.u32_le()?;

    if channels > 0 {
        tags.properties.channels = Some(channels as u16);
    }
    // Opus always decodes at 48 kHz; the original sample rate is kept aside.
    tags.properties.sample_rate = Some(48_000);
    if input_rate > 0 && input_rate != 48_000 {
        tags.insert("__opus_input_rate", input_rate.to_string());
    }
    tags.insert("__opus_pre_skip", pre_skip.to_string());
    Some(48_000)
}

/// Granule position of the last page of the wanted stream.
fn last_granule(tail: &[u8], serial: u32) -> Option<u64> {
    // Reuse complete page boundaries: an encoded packet may itself contain
    // "OggS", and a truncated trailing header does not describe a complete page.
    parse_page_window(tail, true)
        .into_iter()
        .filter(|page| page.serial == serial)
        .filter_map(|page| u64::try_from(page.granule).ok())
        .next_back()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
#[path = "ogg_tests.rs"]
mod tests;
