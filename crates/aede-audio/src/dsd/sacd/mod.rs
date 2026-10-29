//! Read-only SACD images with 2,048-byte logical sectors and explicit tracks.
//! Binary layout references are recorded in docs/design/native-dsd.md.
use super::DsdError;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
mod reader;
pub(in crate::dsd) use reader::Reader;

pub(super) const SECTOR: u64 = 2048;
pub(super) const RATE: u32 = 2_822_400;
pub(super) const FRAME_SAMPLES: u64 = 37_632;

/// An exact cached selection that must still match the opened image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// Zero-based area.
    pub area: usize,
    /// Zero-based track.
    pub track: usize,
    /// Expected first original 1/75-second frame.
    pub first_frame: u32,
    /// Expected number of original frames.
    pub frames: u32,
}
/// A track refers to sectors of the original image; no extraction is performed.
#[derive(Clone, Debug)]
pub struct Track {
    /// One-based position in the selected area.
    pub number: u8,
    /// Optional text decoded only for the area's declared supported character set.
    pub title: Option<String>,
    /// First one-seventy-fifth-second frame in the area timeline.
    pub start_frame: u32,
    /// Counted duration in one-seventy-fifth-second frames.
    pub frames: u32,
    pub(super) sector: u32,
    pub(super) sectors: u32,
}
/// A stereo or multichannel programme, with its original track boundaries.
#[derive(Clone, Debug)]
pub struct Area {
    /// Source channel count in canonical named-speaker order.
    pub channels: usize,
    /// Named roles in ascending WAVE-mask order.
    pub channel_mask: u32,
    /// Whether this area stores DST elementary frames.
    pub dst: bool,
    /// Ordered track table; area and track indexes in APIs are zero-based.
    pub tracks: Vec<Track>,
    pub(super) first_sector: u32,
    pub(super) last_sector: u32,
}
/// Bounded source metadata, independent of PCM conversion and output devices.
#[derive(Clone, Debug)]
pub struct Image {
    /// Optional album title from the primary declared text language.
    pub title: Option<String>,
    /// Optional album artist from that same language.
    pub artist: Option<String>,
    /// Available areas in master-TOC order.
    pub areas: Vec<Area>,
}
impl Image {
    /// Inspect a regular local image without extracting or modifying it.
    pub fn open(path: &Path) -> Result<Self, DsdError> {
        Self::from_file(&mut File::open(path)?)
    }
    /// Inspect the retained descriptor; no source pathname is reopened.
    pub fn from_file(file: &mut File) -> Result<Self, DsdError> {
        let length = super::source_length(file)?;
        let master = sector(file, 510, length)?;
        if &master[..8] != b"SACDMTOC" || master[8] != 1 {
            return Err(error("not a supported SACD master TOC"));
        }
        let charset = master[138] & 7;
        let text = sector(file, 511, length)?;
        let (title, artist) = if &text[..8] == b"SACDText" {
            (
                text_at(&text, be16(&text, 16) as usize, charset),
                text_at(&text, be16(&text, 18) as usize, charset),
            )
        } else {
            (None, None)
        };
        let mut areas = Vec::new();
        for (at, size_at) in [(64, 84), (72, 86)] {
            let first = be32(&master, at);
            if first == 0 {
                continue;
            }
            let size = be16(&master, size_at);
            areas.push(read_area(file, first, size, length)?);
        }
        if areas.is_empty() {
            return Err(error("SACD image contains no audio area"));
        }
        Ok(Self {
            title,
            artist,
            areas,
        })
    }
    /// Prefer stereo when present; otherwise choose the first named area.
    pub fn default_area(&self) -> usize {
        self.areas
            .iter()
            .position(|area| area.channels == 2)
            .unwrap_or(0)
    }
}
/// Test the fixed master-TOC signature, preserving the descriptor position.
/// A matching signature still requires full structural admission by [`Image`].
pub fn has_signature(file: &mut File) -> Result<bool, std::io::Error> {
    let original = file.stream_position()?;
    if file.metadata()?.len() < 510 * SECTOR + 8 {
        return Ok(false);
    }
    let result = (|| {
        file.seek(SeekFrom::Start(510 * SECTOR))?;
        let mut bytes = [0; 8];
        file.read_exact(&mut bytes)?;
        Ok(bytes == *b"SACDMTOC")
    })();
    file.seek(SeekFrom::Start(original))?;
    result
}
fn error(text: &str) -> DsdError {
    DsdError(text.into())
}
fn be16(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}
fn be32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}
pub(super) fn sector(file: &mut File, lsn: u32, length: u64) -> Result<[u8; 2048], DsdError> {
    let at = u64::from(lsn) * SECTOR;
    if at + SECTOR > length {
        return Err(error("SACD sector outside source"));
    }
    let mut data = [0; 2048];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut data)?;
    Ok(data)
}
fn time(data: &[u8]) -> Result<u32, DsdError> {
    if data.len() < 3 || data[1] >= 60 || data[2] >= 75 {
        return Err(error("invalid SACD timecode"));
    }
    Ok(u32::from(data[0]) * 4500 + u32::from(data[1]) * 75 + u32::from(data[2]))
}
fn text_at(data: &[u8], offset: usize, charset: u8) -> Option<String> {
    if offset == 0 {
        return None;
    }
    let tail = data.get(offset..)?;
    let end = tail.iter().position(|b| *b == 0)?;
    let bytes = &tail[..end];
    let text: String = match charset {
        1 if bytes.is_ascii() => bytes.iter().map(|b| char::from(*b)).collect(),
        2 => bytes.iter().map(|b| char::from(*b)).collect(),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
fn read_area(file: &mut File, start: u32, size: u16, length: u64) -> Result<Area, DsdError> {
    if size == 0 || size > 96 {
        return Err(error("SACD area TOC exceeds budget"));
    }
    let head = sector(file, start, length)?;
    let stereo = &head[..8] == b"TWOCHTOC";
    if (!stereo && &head[..8] != b"MULCHTOC")
        || head[8] != 1
        || be16(&head, 10) != size
        || head[20] != 4
    {
        return Err(error("invalid SACD area TOC"));
    }
    let channels = usize::from(head[32]);
    let config = head[33] & 7;
    let mask = match (stereo, channels, config) {
        (true, 2, 0) => 3,
        (false, 5, 3) => 0x607,
        (false, 6, 4) => 0x60f,
        _ => return Err(error("unsupported SACD speaker configuration")),
    };
    let dst = match head[21] & 15 {
        0 => true,
        2 | 3 => false,
        _ => return Err(error("unsupported SACD frame format")),
    };
    let count = usize::from(head[69]);
    let first_sector = be32(&head, 72);
    let last_sector = be32(&head, 76);
    if count == 0
        || first_sector > last_sector
        || (u64::from(last_sector) + 1) * SECTOR > length
        || start
            .checked_add(u32::from(size))
            .is_none_or(|end| first_sector < end)
    {
        return Err(error("invalid SACD area audio extent"));
    }
    let mut offsets = None;
    let mut times = None;
    let mut texts = None;
    let mut index = 1;
    while index < u32::from(size) {
        let lsn = start
            .checked_add(index)
            .ok_or_else(|| error("SACD TOC sector overflow"))?;
        let data = sector(file, lsn, length)?;
        let span = match &data[..8] {
            b"SACD_IGL" => 2,
            b"SACD_ACC" => 32,
            _ => 1,
        };
        if index + span > u32::from(size) {
            return Err(error("truncated SACD auxiliary TOC block"));
        }
        match &data[..8] {
            b"SACDTRL1" if offsets.is_none() => offsets = Some(data),
            b"SACDTRL2" if times.is_none() => times = Some(data),
            b"SACDTTxt" if texts.is_none() => texts = Some(data),
            b"SACDTRL1" | b"SACDTRL2" => return Err(error("duplicate SACD track list")),
            _ => (),
        }
        index += span;
    }
    let offsets = offsets.ok_or_else(|| error("missing SACD sector track list"))?;
    let times = times.ok_or_else(|| error("missing SACD timed track list"))?;
    let charset = head[90] & 7;
    let mut tracks: Vec<Track> = Vec::new();
    for index in 0..count {
        let sector = be32(&offsets, 8 + index * 4);
        let sectors = be32(&offsets, 1028 + index * 4);
        let start_frame = time(&times[8 + index * 4..])?;
        let frames = time(&times[1028 + index * 4..])?;
        if sectors == 0
            || sector < first_sector
            || u64::from(sector) + u64::from(sectors) > u64::from(last_sector) + 1
            || frames == 0
            || tracks
                .last()
                .is_some_and(|t| start_frame < t.start_frame + t.frames || sector < t.sector)
        {
            return Err(error("invalid SACD track extent/order"));
        }
        // Track text is a bounded list of typed NUL-terminated strings.
        let title = texts.as_ref().and_then(|data| {
            let at = be16(data, 8 + index * 2) as usize;
            let item = data.get(at..)?;
            let entries = usize::from(*item.first()?);
            let mut cursor = 4;
            for _ in 0..entries {
                let kind = *item.get(cursor)?;
                cursor += 2;
                let text = text_at(item, cursor, charset);
                if kind == 1 {
                    return text;
                }
                cursor += item.get(cursor..)?.iter().position(|b| *b == 0)? + 1;
            }
            None
        });
        tracks.push(Track {
            number: index as u8 + 1,
            title,
            start_frame,
            frames,
            sector,
            sectors,
        });
    }
    Ok(Area {
        channels,
        channel_mask: mask,
        dst,
        tracks,
        first_sector,
        last_sector,
    })
}

#[cfg(test)]
#[path = "sacd_tests.rs"]
mod tests;
