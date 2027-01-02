//! Catalogue selections for the chapters of decrypted Blu-ray folders.
//!
//! The physical source is a movie playlist; its clips stay where they are.
//! Discs rarely name their chapters, and a missing title stays missing.
use std::{
    io,
    path::{Path, PathBuf},
};

use aede_audio::bluray::{Programme, Reader, programmes};

use crate::{
    data_image::{Entry, Metadata},
    tags::{AudioProperties, RawTags, TagError},
};

pub(crate) const FORMAT: &str = "bluray";
const MAX_CHAPTERS: usize = 999;

/// Checked PCM interval of one disc or film chapter, in frames of the whole programme.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Range {
    pub number: u32,
    pub start: u64,
    pub end: u64,
}

impl Range {
    pub(crate) fn valid(&self, name: &str) -> bool {
        (1..=MAX_CHAPTERS as u32).contains(&self.number)
            && name == coordinate(self.number)
            && self.start < self.end
            // Keeps every duration computation inside u64.
            && self.end <= u64::from(u32::MAX) * 1_000
    }

    pub(crate) fn duration_ms(&self, sample_rate: u32) -> Option<u64> {
        ((self.end - self.start) * 1_000).checked_div(u64::from(sample_rate))
    }
}

pub(crate) fn coordinate(number: u32) -> String {
    format!("chapter-{number:03}")
}

/// Whether a folder is the playlist folder of a disc, not of its `BACKUP` copy.
pub(crate) fn is_playlist_folder(folder: &Path) -> bool {
    let named = |path: Option<&Path>, name: &str| {
        path.and_then(Path::file_name)
            .is_some_and(|found| found.eq_ignore_ascii_case(name))
    };
    named(Some(folder), "PLAYLIST") && named(folder.parent(), "BDMV")
}

/// The folder holding `BDMV`, where the album and its cover belong.
pub(crate) fn disc_folder(playlist: &Path) -> Option<&Path> {
    let folder = playlist
        .parent()
        .filter(|folder| is_playlist_folder(folder))?;
    folder.parent()?.parent()
}

/// Playlists worth cataloguing, without menus, loops and repeated programmes.
pub(crate) fn playlists(folder: &Path) -> io::Result<Vec<PathBuf>> {
    programmes(folder)
}

pub(crate) fn is_playlist(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mpls"))
}

fn tag_error(error: io::Error) -> TagError {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::Unsupported | io::ErrorKind::UnexpectedEof => {
            TagError::MalformedDetail(error.to_string())
        }
        _ => TagError::Io(error),
    }
}

fn ranges(programme: &Programme) -> Vec<Range> {
    (1..)
        .zip(programme.chapters())
        .map(|(number, (start, end))| Range { number, start, end })
        .collect()
}

/// Read a playlist's chapters and the format its audio stream declares.
pub(crate) fn inspect(path: &Path) -> Result<RawTags, TagError> {
    let programme = Programme::open(path).map_err(tag_error)?;
    let format = programme.format();
    let ranges = ranges(&programme);
    if ranges.len() > MAX_CHAPTERS {
        return Err(TagError::Malformed("too many Blu-ray chapters"));
    }
    // Several programmes of one disc would otherwise all start at track one.
    let siblings = match path.parent() {
        Some(folder) => playlists(folder).map_err(tag_error)?,
        None => Vec::new(),
    };
    let disc = siblings
        .iter()
        .position(|sibling| sibling == path)
        .filter(|_| siblings.len() > 1);
    let entries = ranges
        .into_iter()
        .map(|range| {
            let mut tags = RawTags {
                properties: AudioProperties {
                    container: FORMAT.into(),
                    codec: "pcm".into(),
                    sample_rate: Some(format.sample_rate),
                    bit_depth: Some(format.bits),
                    channels: Some(format.channels),
                    duration_ms: range.duration_ms(format.sample_rate),
                    bitrate_kbps: Some(
                        format.sample_rate * u32::from(format.bits) * u32::from(format.channels)
                            / 1_000,
                    ),
                    lossless: true,
                },
                ..RawTags::default()
            };
            tags.insert("tracknumber", range.number.to_string());
            if let Some(index) = disc {
                tags.insert("discnumber", (index + 1).to_string());
            }
            Entry {
                path: coordinate(range.number),
                size: programme.encoded_size(),
                tags,
                cue: None,
                chapter: Some(range),
            }
        })
        .collect();
    Ok(RawTags {
        data_image: Some(Metadata {
            filesystem: FORMAT.to_owned(),
            entries,
        }),
        properties: AudioProperties {
            container: FORMAT.into(),
            codec: "data-image".into(),
            ..AudioProperties::default()
        },
        ..RawTags::default()
    })
}

/// A progressive visit of one chapter, with a chapter-relative clock.
pub(crate) struct Playback {
    reader: Reader,
    pub sample_rate: u32,
    pub channels: u16,
    pub channel_mask: u32,
}

impl Playback {
    pub(crate) fn open(path: &Path, member: &Entry, range: &Range) -> Result<Self, String> {
        let programme = Self::checked(path, member, range)?;
        let format = programme.format();
        Ok(Self {
            reader: Reader::new(programme, range.start, range.end).map_err(|e| e.to_string())?,
            sample_rate: format.sample_rate,
            channels: format.channels,
            channel_mask: format.channel_mask,
        })
    }

    /// Reopen the playlist and refuse a selection the disc no longer matches.
    pub(crate) fn checked(path: &Path, member: &Entry, range: &Range) -> Result<Programme, String> {
        if !range.valid(&member.path) {
            return Err("invalid Blu-ray chapter selection".into());
        }
        let programme = Programme::open(path).map_err(|error| error.to_string())?;
        let format = programme.format();
        let expected = &member.tags.properties;
        if programme.encoded_size() != member.size
            || expected.sample_rate != Some(format.sample_rate)
            || expected.channels != Some(format.channels)
            || !ranges(&programme).contains(range)
        {
            return Err("Blu-ray programme changed; scan again".into());
        }
        Ok(programme)
    }

    pub(crate) fn seek(&mut self, relative: u64) -> u64 {
        self.reader.seek(relative)
    }

    pub(crate) fn next_chunk(&mut self) -> Result<Option<Vec<f64>>, String> {
        self.reader.next_chunk().map_err(|error| error.to_string())
    }
}

#[cfg(test)]
#[path = "bluray_tests.rs"]
mod tests;
