//! Is the file still what it was when it was written?
//!
//! Every other check in this module describes what a file *is*. This one asks
//! whether it is still intact — the question that matters on a library that has
//! been moved from disk to disk for ten years.
//!
//! The answer comes from the checksums the containers already carry, so nothing
//! has to be decoded and no reference copy is needed:
//!
//! - a FLAC frame ends with a **CRC-16** over its own bytes, and its header
//!   carries a **CRC-8**;
//! - an Ogg page carries a **CRC-32** over the whole page.
//!
//! Both catch what actually happens to stored files: a flipped bit, a bad
//! sector, a truncated copy. What they do not catch is a stream re-encoded
//! consistently — for that, FLAC also stores an MD5 of the *decoded* audio in
//! STREAMINFO, and checking it means decoding. That verdict will come with the
//! decoder; what is stored here is shaped to accommodate it without changing.
//!
//! This verifier does not support checksums for MP3, MP4, WAV or AIFF. Their
//! answer is "nothing to check", which is distinct from "not checked yet" and
//! does not establish that the file is healthy.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    path::Path,
};

use super::bits::BitReader;
use super::crc;
use crate::tags::TagError;
use crate::tags::bytes::read_at_most;

/// Sanity bound on how much is read from a single file.
///
/// Unlike the resolution audit, this check is meaningless on a sample: the one
/// frame left out is exactly where the damage will be. It reads the file whole,
/// and this limit only guards against a pathological input.
const MAX_BYTES: usize = 2 * 1024 * 1024 * 1024;

/// What is known about the integrity of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// This verifier has no supported checksum for the container. Repeating
    /// the same check gives no integrity evidence; other checks may exist.
    NothingToCheck,
    /// Every checksum matched.
    Intact,
    /// At least one did not: the file has been damaged since it was written.
    Damaged {
        /// Where it went wrong, in plain words, so a report can name it.
        detail: String,
    },
}

impl Verdict {
    /// Short lowercase name, for a report line.
    pub fn label(&self) -> &'static str {
        match self {
            Verdict::NothingToCheck => "nothing to check",
            Verdict::Intact => "intact",
            Verdict::Damaged { .. } => "damaged",
        }
    }

    /// Key used in the catalog file and in the SQL schema.
    pub fn key(&self) -> &'static str {
        match self {
            Verdict::NothingToCheck => "nothing_to_check",
            Verdict::Intact => "intact",
            Verdict::Damaged { .. } => "damaged",
        }
    }
}

/// The outcome of one verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// What was concluded.
    pub verdict: Verdict,
    /// How it was reached, kept so a stored verdict can be read later knowing
    /// what it was worth: a frame checksum is not an MD5 of the decoded audio.
    pub method: &'static str,
    /// Number of frames or pages verified.
    pub units: usize,
}

impl Report {
    fn nothing() -> Report {
        Report {
            verdict: Verdict::NothingToCheck,
            method: "none",
            units: 0,
        }
    }
}

/// Verifies the checksums a file carries.
///
/// An unreadable file is an error; a readable but damaged one is a verdict, not
/// an error — being damaged is the answer to the question, not a failure to
/// answer it.
/// Supported streams exceeding the 2 GiB read budget are refused before
/// loading their audio, rather than returning a verdict for a prefix.
pub fn check(path: &Path) -> Result<Report, TagError> {
    check_with_limit(path, MAX_BYTES)
}

/// Verify an ordinary file only while it matches the catalogue row that will own the verdict.
pub fn check_catalogued(
    catalog: &crate::model::Catalog,
    file: &crate::model::AudioFile,
) -> Result<Report, TagError> {
    check_source(Path::new(&file.path), MAX_BYTES, |metadata| {
        validate_catalogued_metadata(catalog, file, metadata)
    })
}

/// Require a regular source with the size and modification time retained by the scan.
pub fn validate_catalogued_metadata(
    catalog: &crate::model::Catalog,
    file: &crate::model::AudioFile,
    metadata: &std::fs::Metadata,
) -> Result<(), TagError> {
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "audio source must be a regular file",
        )
        .into());
    }
    let fraction = catalog.file_mtime_subseconds.get(&file.path).copied();
    let matches_time = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .is_ok_and(|modified| {
            modified.as_secs() == file.mtime
                && fraction.is_none_or(|expected| modified.subsec_nanos() == expected)
        });
    if metadata.len() != file.size || !matches_time {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file changed since the scan; run aede scan before checking it",
        )
        .into());
    }
    Ok(())
}

fn check_with_limit(path: &Path, max_bytes: usize) -> Result<Report, TagError> {
    check_source(path, max_bytes, |_| Ok(()))
}

fn check_source(
    path: &Path,
    max_bytes: usize,
    admit: impl FnOnce(&std::fs::Metadata) -> Result<(), TagError>,
) -> Result<Report, TagError> {
    let mut file = crate::tags::bytes::open_regular(path)?;
    let before = file.metadata()?;
    admit(&before)?;
    let report = check_opened(&mut file, max_bytes);
    if !crate::scan::same_file_snapshot(&before, &file.metadata()?)
        || !crate::scan::same_file_snapshot(&before, &std::fs::metadata(path)?)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "file changed during checksum verification; run aede scan before checking it again",
        )
        .into());
    }
    report
}

fn check_opened(file: &mut std::fs::File, max_bytes: usize) -> Result<Report, TagError> {
    let head = read_at_most(file, 0, 4)?;
    if head.len() < 4 {
        return Err(TagError::UnrecognizedFormat);
    }
    if &head[..4] == b"OggS" {
        return check_ogg(file, max_bytes);
    }
    // A FLAC stream may sit behind an ID3v2 tag, which is where `fLaC` lands.
    let start = crate::tags::id3::skip_id3v2(file)?;
    let signature = read_at_most(file, start, 4)?;
    if signature.len() == 4 && &signature[..] == b"fLaC" {
        return check_flac(file, max_bytes);
    }
    Ok(Report::nothing())
}

/// Walks every frame of a FLAC stream and compares the two checksums it carries
/// with the ones computed from its bytes.
fn check_flac(file: &mut std::fs::File, max_bytes: usize) -> Result<Report, TagError> {
    let (stream_info, audio_start) = super::flac::read_stream_info(file)?;
    let data = read_complete(file, audio_start, max_bytes)?;
    let mut reader = BitReader::new(&data);
    let mut frames = 0usize;
    let mut verified_samples = 0u64;
    let mut verified_to = 0usize;
    let mut variable_blocks = None;

    while let Some(frame) = super::flac::read_frame(&mut reader, &stream_info) {
        let span = &frame.span;
        if span.end > data.len() || span.end < 2 {
            return Ok(damaged(
                frames,
                format!("frame {} runs past the end of the file", frames + 1),
            ));
        }
        if crc::crc8(&data[span.start..span.header_end]) != span.stored_crc8 {
            return Ok(damaged(
                frames,
                format!("frame {}: header checksum mismatch", frames + 1),
            ));
        }
        if crc::crc16(&data[span.start..span.end - 2]) != span.stored_crc16 {
            return Ok(damaged(
                frames,
                format!("frame {}: audio checksum mismatch", frames + 1),
            ));
        }
        if *variable_blocks.get_or_insert(frame.variable_blocks) != frame.variable_blocks {
            return Ok(damaged(
                frames,
                format!("frame {} changes the blocking strategy", frames + 1),
            ));
        }
        let (expected, kind) = if frame.variable_blocks {
            (verified_samples, "sample position")
        } else {
            (frames as u64, "frame number")
        };
        if frame.position != expected {
            return Ok(damaged(
                frames,
                format!(
                    "frame {}: unexpected {kind} {}, expected {expected}",
                    frames + 1,
                    frame.position
                ),
            ));
        }

        frames += 1;
        verified_samples = verified_samples.saturating_add(u64::from(frame.block_size));
        verified_to = span.end;
        reader.align_to_byte();
        if reader.is_exhausted() {
            break;
        }
    }

    // The walk stops on anything it cannot parse. What proves the file whole is
    // not where the reader gave up — a failed parse consumes bits on its way —
    // but where the last *verified* frame ended: it has to be the end of the
    // file. This is what catches a truncated copy, whose surviving frames are
    // all perfectly valid.
    if !is_end_of_stream(&data, verified_to) {
        return Ok(damaged(
            frames,
            format!("stream unreadable after frame {frames}"),
        ));
    }
    if frames == 0 {
        return Ok(damaged(0, "no readable audio frame".to_string()));
    }
    // Removing whole frames leaves their surviving CRCs intact. A known
    // STREAMINFO total still has to describe the complete verified programme.
    if stream_info.total_samples != 0 && verified_samples != stream_info.total_samples {
        return Ok(damaged(
            frames,
            format!(
                "sample count mismatch: STREAMINFO announces {}, frames contain {verified_samples}",
                stream_info.total_samples
            ),
        ));
    }

    Ok(Report {
        verdict: Verdict::Intact,
        method: FLAC_METHOD,
        units: frames,
    })
}

#[derive(Default)]
struct OggStream {
    next_sequence: u32,
    ended: bool,
    packet_open: bool,
}

/// Walks every Ogg page and compares its declared CRC-32 with the one computed
/// over the page, its own checksum field read as zero. Each observed logical
/// stream must retain its complete ordered page sequence and packet boundaries.
fn check_ogg(file: &mut std::fs::File, max_bytes: usize) -> Result<Report, TagError> {
    let data = read_complete(file, 0, max_bytes)?;
    let mut offset = 0usize;
    let mut pages = 0usize;
    let mut streams = BTreeMap::<u32, OggStream>::new();

    while offset + 27 <= data.len() && !is_end_of_stream(&data, offset) {
        if &data[offset..offset + 4] != b"OggS" {
            return Ok(damaged_ogg(
                pages,
                format!("no page header after page {pages}"),
            ));
        }
        let segment_count = data[offset + 26] as usize;
        let table_end = offset + 27 + segment_count;
        if table_end > data.len() {
            return Ok(damaged_ogg(
                pages,
                format!("page {} is truncated", pages + 1),
            ));
        }
        let segments = &data[offset + 27..table_end];
        let payload: usize = segments.iter().map(|&length| length as usize).sum();
        let page_end = table_end + payload;
        if page_end > data.len() {
            return Ok(damaged_ogg(
                pages,
                format!("page {} runs past the end of the file", pages + 1),
            ));
        }

        let stored = u32::from_le_bytes([
            data[offset + 22],
            data[offset + 23],
            data[offset + 24],
            data[offset + 25],
        ]);
        // The checksum covers the page including its own field, which is read
        // as zero for the computation.
        let mut page = data[offset..page_end].to_vec();
        page[22..26].fill(0);
        if crc::crc32_ogg(&page) != stored {
            return Ok(damaged_ogg(
                pages,
                format!("page {}: checksum mismatch", pages + 1),
            ));
        }

        let version = data[offset + 4];
        let flags = data[offset + 5];
        if version != 0 {
            return Ok(damaged_ogg(
                pages,
                format!("page {}: unsupported Ogg page version {version}", pages + 1),
            ));
        }
        if flags & !0b111 != 0 {
            return Ok(damaged_ogg(
                pages,
                format!("page {}: reserved Ogg page flags are set", pages + 1),
            ));
        }

        // Removing whole pages leaves their neighbours' CRCs untouched.
        let serial = u32::from_le_bytes([
            data[offset + 14],
            data[offset + 15],
            data[offset + 16],
            data[offset + 17],
        ]);
        let sequence = u32::from_le_bytes([
            data[offset + 18],
            data[offset + 19],
            data[offset + 20],
            data[offset + 21],
        ]);
        let ended = flags & 4 != 0;
        let stream = match streams.entry(serial) {
            Entry::Occupied(entry) => {
                let stream = entry.into_mut();
                if stream.ended || flags & 2 != 0 || sequence != stream.next_sequence {
                    return Ok(damaged_ogg(
                        pages,
                        format!(
                            "page {}: unexpected sequence in logical stream {serial}",
                            pages + 1
                        ),
                    ));
                }
                stream
            }
            Entry::Vacant(entry) => {
                if flags & 2 == 0 || sequence != 0 {
                    return Ok(damaged_ogg(
                        pages,
                        format!(
                            "page {}: missing beginning of logical stream {serial}",
                            pages + 1
                        ),
                    ));
                }
                if segments.first().is_none_or(|&segment| segment == 0) {
                    return Ok(damaged_ogg(
                        pages,
                        format!(
                            "page {}: empty beginning of logical stream {serial}",
                            pages + 1
                        ),
                    ));
                }
                entry.insert(OggStream::default())
            }
        };
        // A 255-byte segment requires another segment in the same packet.
        // A page without segments cannot finish a pending packet.
        if let Some(&last_segment) = segments.last() {
            if (flags & 1 != 0) != stream.packet_open {
                return Ok(damaged_ogg(
                    pages,
                    format!(
                        "page {}: invalid packet continuation in logical stream {serial}",
                        pages + 1
                    ),
                ));
            }
            stream.packet_open = last_segment == 255;
        }
        if ended && stream.packet_open {
            return Ok(damaged_ogg(
                pages,
                format!(
                    "page {}: unfinished packet at the end of logical stream {serial}",
                    pages + 1
                ),
            ));
        }
        stream.next_sequence = sequence.wrapping_add(1);
        stream.ended = ended;

        pages += 1;
        offset = page_end;
    }

    if !is_end_of_stream(&data, offset) {
        return Ok(damaged_ogg(
            pages,
            format!("trailing bytes after page {pages}"),
        ));
    }
    if pages == 0 {
        return Ok(damaged_ogg(0, "no readable page".to_string()));
    }
    for (serial, stream) in streams {
        if !stream.ended {
            return Ok(damaged_ogg(
                pages,
                format!("logical stream {serial} has no end-of-stream page"),
            ));
        }
    }

    Ok(Report {
        verdict: Verdict::Intact,
        method: OGG_METHOD,
        units: pages,
    })
}

/// A checksum verdict covers the complete stream, never just the part that
/// happened to fit in memory and end at a valid frame or page boundary.
fn read_complete(
    file: &mut std::fs::File,
    start: u64,
    max_bytes: usize,
) -> Result<Vec<u8>, TagError> {
    let remaining = file.metadata()?.len().saturating_sub(start);
    if remaining > max_bytes as u64 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "stream exceeds the checksum verification read limit",
        )
        .into());
    }
    // The budget is a bound, not an allocation target: a small file needs only
    // its measured remaining bytes, even when the caller allows 2 GiB.
    let data = read_at_most(file, start, remaining as usize)?;
    if data.len() as u64 != remaining || file.metadata()?.len().saturating_sub(start) != remaining {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "stream size changed during checksum verification",
        )
        .into());
    }
    Ok(data)
}

/// `true` when nothing but a legitimate trailer follows `offset`.
///
/// An ID3v1 block is 128 bytes at the very end of the file and is not part of
/// the audio stream; a few taggers leave one behind on FLAC and Ogg files.
/// Anything else after the last frame means the file is not what it was.
fn is_end_of_stream(data: &[u8], offset: usize) -> bool {
    match data.len().checked_sub(offset) {
        Some(0) => true,
        Some(128) => &data[offset..offset + 3] == b"TAG",
        _ => false,
    }
}

/// Name of the FLAC method, as stored in the catalog.
pub const FLAC_METHOD: &str = "flac-frame-crc";
/// Name of the Ogg method, as stored in the catalog.
pub const OGG_METHOD: &str = "ogg-page-crc";

fn damaged(units: usize, detail: String) -> Report {
    Report {
        verdict: Verdict::Damaged { detail },
        method: FLAC_METHOD,
        units,
    }
}

fn damaged_ogg(units: usize, detail: String) -> Report {
    Report {
        verdict: Verdict::Damaged { detail },
        method: OGG_METHOD,
        units,
    }
}

#[cfg(test)]
#[path = "integrity_tests.rs"]
mod tests;
