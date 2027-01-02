//! Read-only audio programmes of decrypted Blu-ray folders.
//!
//! A movie playlist (`BDMV/PLAYLIST/*.mpls`) orders clips and marks chapters;
//! clips (`BDMV/STREAM/*.m2ts`) carry the encoded audio beside the picture.
//! Nothing here decrypts a disc, and no clip is extracted or loaded whole.
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

mod disc;
mod lpcm;
mod playlist;
mod reader;
mod transport;

pub use disc::{VideoClip, VideoDisc, VideoProgramme, VideoStream};
pub use playlist::programmes;
pub use playlist::select_programmes;
pub use reader::Reader;

/// Playlist timestamps count at 45 kHz.
const TICKS: u64 = 45_000;
/// A closing mark this near the end is a navigation point, not a track.
const SHORTEST_LAST_CHAPTER: u64 = 5 * TICKS;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// PCM facts stated by the elementary stream itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// Frames per second.
    pub sample_rate: u32,
    /// Speakers, in ascending WAVE-mask order once decoded.
    pub channels: u16,
    /// WAVE speaker positions.
    pub channel_mask: u32,
    /// Significant bits per sample.
    pub bits: u16,
}

/// One contiguous clip interval of a programme.
#[derive(Clone, Debug)]
struct Clip {
    path: PathBuf,
    size: u64,
    /// Interval on the clip's own 45-kHz clock.
    start: u64,
    end: u64,
    /// Position of `start` in the programme.
    offset: u64,
}

/// A playable programme: ordered clips, one selected audio stream, chapters.
#[derive(Clone, Debug)]
pub struct Programme {
    clips: Vec<Clip>,
    pid: u16,
    format: Format,
    /// Chapter starts on the programme clock, always beginning at zero.
    chapters: Vec<u64>,
    ticks: u64,
}

impl Programme {
    /// Read a playlist and the header of its first supported audio packet.
    ///
    /// # Errors
    /// `Unsupported` when no stream can be decoded, `InvalidData` for a
    /// malformed playlist or clip, and the original kind for I/O failures.
    pub fn open(path: &Path) -> io::Result<Self> {
        let list = playlist::read(path)?;
        let pid = list.preferred_stream()?;
        let folder = path
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| invalid("playlist outside a BDMV folder"))?;
        let mut clips = Vec::new();
        let mut ticks = 0;
        for item in &list.items {
            // Trailing blank clips carry no audio; elsewhere that would be a hole.
            if !item.streams.iter().any(|stream| stream.pid == pid) {
                break;
            }
            let path = playlist::clip_path(folder, &item.clip)?;
            clips.push(Clip {
                size: std::fs::metadata(&path)?.len(),
                path,
                start: item.start,
                end: item.end,
                offset: ticks,
            });
            ticks += item.end - item.start;
        }
        if clips.len() < list.audio_items(pid) {
            return Err(invalid("Blu-ray audio stream is interrupted between clips"));
        }
        let first = clips
            .first()
            .ok_or_else(|| invalid("Blu-ray programme has no clip"))?;
        let format = transport::Packets::open(&first.path, pid)?.format()?;
        let spans: Vec<_> = clips.iter().map(|c| (c.start, c.end, c.offset)).collect();
        let chapters = chapter_starts(&spans, &list.marks, ticks);
        Ok(Self {
            clips,
            pid,
            format,
            chapters,
            ticks,
        })
    }

    /// Decoded format of the selected stream.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Encoded bytes of every clip, picture included.
    pub fn encoded_size(&self) -> u64 {
        self.clips.iter().map(|clip| clip.size).sum()
    }

    /// Whole programme length in PCM frames.
    pub fn frames(&self) -> u64 {
        self.frame(self.ticks)
    }

    /// Contiguous chapter intervals in PCM frames, covering the programme.
    pub fn chapters(&self) -> Vec<(u64, u64)> {
        let ends = self.chapters.iter().skip(1).copied().chain([self.ticks]);
        self.chapters
            .iter()
            .zip(ends)
            .map(|(&start, end)| (self.frame(start), self.frame(end)))
            .collect()
    }

    fn frame(&self, ticks: u64) -> u64 {
        (ticks * u64::from(self.format.sample_rate) + TICKS / 2) / TICKS
    }
}

/// Chapter starts on the programme clock. Each span is a clip's interval and its offset.
fn chapter_starts(spans: &[(u64, u64, u64)], marks: &[(usize, u64)], ticks: u64) -> Vec<u64> {
    let mut chapters: Vec<u64> = marks
        .iter()
        .filter_map(|&(item, at)| {
            let &(start, end, offset) = spans.get(item)?;
            (start..end).contains(&at).then(|| offset + at - start)
        })
        .collect();
    chapters.push(0);
    chapters.sort_unstable();
    chapters.dedup();
    if chapters.len() > 1
        && chapters
            .last()
            .is_some_and(|last| ticks - last <= SHORTEST_LAST_CHAPTER)
    {
        chapters.pop();
    }
    chapters
}

fn open_regular(path: &Path) -> io::Result<File> {
    // Check before opening: opening a FIFO could block.
    if !std::fs::metadata(path)?.is_file() {
        return Err(invalid("Blu-ray source is not an ordinary file"));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("Blu-ray source is not an ordinary file"));
    }
    Ok(file)
}

#[cfg(test)]
#[path = "bluray_tests.rs"]
mod tests;
