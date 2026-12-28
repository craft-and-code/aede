//! Complete programmes of a decrypted Blu-ray folder, for a separate video decoder.
//!
//! Unlike [`super::Programme`], nothing here depends on which audio can be decoded.
use super::{TICKS, chapter_starts, invalid, open_regular, playlist};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_CLIP_INFORMATION: u64 = 16 * 1024 * 1024;
/// Encryption covers units of 32 packets and leaves only their first 16 bytes readable.
const UNIT_PACKETS: usize = 32;
const PACKET: usize = 192;

/// Programmes of one disc folder, in playlist-name order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDisc {
    /// The `BDMV` folder itself.
    pub folder: PathBuf,
    /// At least one programme.
    pub programmes: Vec<VideoProgramme>,
    /// Programmes left out because their description could not be read.
    pub unreadable: usize,
}

/// One playlist: its clips in order, with times in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoProgramme {
    /// Clips that follow each other.
    pub clips: Vec<VideoClip>,
    /// Chapter starts within the programme, always beginning at zero.
    pub chapters: Vec<u64>,
    /// Audio streams of the first clip.
    pub audio: Vec<VideoStream>,
    /// Subtitle streams of the first clip.
    pub subtitles: Vec<VideoStream>,
}

impl VideoProgramme {
    /// Whole length in milliseconds.
    pub fn duration(&self) -> u64 {
        self.clips.iter().map(|clip| clip.duration).sum()
    }
}

/// The part of one `STREAM/<name>.m2ts` file that a programme plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoClip {
    /// Five digits.
    pub name: String,
    /// Milliseconds to skip from the first picture of the file.
    pub start: u64,
    /// Milliseconds to play.
    pub duration: u64,
    /// The programme stops before the file does.
    pub trimmed: bool,
}

/// A selectable elementary stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoStream {
    /// Transport packet identifier.
    pub pid: u16,
    /// Audio codec, or `PGS` for subtitles.
    pub codec: &'static str,
    /// Three-letter language code, empty when the disc states none.
    pub language: String,
    /// More than two speakers; always false for subtitles.
    pub multichannel: bool,
}

impl VideoDisc {
    /// Read a `BDMV` folder or the folder that contains it.
    ///
    /// # Errors
    /// `NotFound` without a disc structure or programme, `Unsupported` for an
    /// encrypted disc, and `InvalidData` when no programme can be read.
    pub fn open(path: &Path) -> io::Result<Self> {
        let folder = [path.join("BDMV"), path.to_owned()]
            .into_iter()
            .find(|folder| folder.join("PLAYLIST").is_dir() && folder.join("STREAM").is_dir())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no BDMV folder"))?;
        let mut programmes = Vec::new();
        let mut unreadable = 0;
        for path in playlist::programmes(&folder.join("PLAYLIST"))? {
            match programme(&folder, &path) {
                Ok(programme) => programmes.push(programme),
                Err(_) => unreadable += 1,
            }
        }
        let Some(main) = programmes.iter().max_by_key(|p| p.duration()) else {
            return Err(if unreadable > 0 {
                invalid("no Blu-ray programme could be read")
            } else {
                io::Error::new(io::ErrorKind::NotFound, "no Blu-ray programme")
            });
        };
        if let Some(clip) = main.clips.iter().max_by_key(|clip| clip.duration) {
            check_readable(&playlist::clip_path(&folder, &clip.name)?)?;
        }
        Ok(Self {
            folder,
            programmes,
            unreadable,
        })
    }
}

fn programme(folder: &Path, path: &Path) -> io::Result<VideoProgramme> {
    let list = playlist::read(path)?;
    let mut clips = Vec::new();
    let mut spans = Vec::new();
    let mut ticks = 0;
    for item in &list.items {
        if !playlist::clip_path(folder, &item.clip)?.is_file() {
            return Err(invalid("Blu-ray clip is missing"));
        }
        let (first, last) = presentation(folder, &item.clip)?;
        spans.push((item.start, item.end, ticks));
        // Rounded on the programme clock, so that lengths add up to the total.
        let duration = milliseconds(ticks + item.end - item.start) - milliseconds(ticks);
        ticks += item.end - item.start;
        clips.push(VideoClip {
            name: item.clip.clone(),
            start: milliseconds(item.start.saturating_sub(first)),
            duration,
            trimmed: item.end + TICKS / 10 < last,
        });
    }
    let first = list
        .items
        .first()
        .ok_or_else(|| invalid("Blu-ray playlist is empty"))?;
    Ok(VideoProgramme {
        clips,
        chapters: chapter_starts(&spans, &list.marks, ticks)
            .into_iter()
            .map(milliseconds)
            .collect(),
        audio: first
            .streams
            .iter()
            .map(|stream| VideoStream {
                pid: stream.pid,
                codec: playlist::coding_name(stream.coding),
                language: stream.language.clone(),
                multichannel: stream.multichannel,
            })
            .collect(),
        subtitles: first
            .subtitles
            .iter()
            .map(|(pid, language)| VideoStream {
                pid: *pid,
                codec: "PGS",
                language: language.clone(),
                multichannel: false,
            })
            .collect(),
    })
}

fn milliseconds(ticks: u64) -> u64 {
    ticks / (TICKS / 1000)
}

/// First and last presentation time of a clip, from its `CLIPINF` description.
fn presentation(folder: &Path, clip: &str) -> io::Result<(u64, u64)> {
    let names = [format!("{clip}.clpi"), format!("{clip}.CLPI")];
    let path = names
        .map(|name| folder.join("CLIPINF").join(name))
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| invalid("Blu-ray clip has no description"))?;
    let mut data = Vec::new();
    open_regular(&path)?
        .take(MAX_CLIP_INFORMATION)
        .read_to_end(&mut data)?;
    sequence(&data).ok_or_else(|| invalid("unsupported Blu-ray clip description"))
}

/// Clips joined from several clocks have no single timeline to seek on.
fn sequence(data: &[u8]) -> Option<(u64, u64)> {
    let word =
        |data: &[u8], at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    if data.get(..4)? != b"HDMV" {
        return None;
    }
    let table = data.get(usize::try_from(word(data, 8)?).ok()?..)?;
    if *table.get(5)? != 1 || *table.get(10)? != 1 {
        return None;
    }
    let (start, end) = (word(table, 18)?, word(table, 22)?);
    (start < end).then_some((start.into(), end.into()))
}

fn check_readable(path: &Path) -> io::Result<()> {
    let mut unit = Vec::new();
    open_regular(path)?
        .take((UNIT_PACKETS * PACKET) as u64)
        .read_to_end(&mut unit)?;
    let mut packets = unit.as_chunks::<PACKET>().0.iter();
    if packets.next().is_none_or(|packet| packet[4] != 0x47) {
        return Err(invalid("damaged Blu-ray transport stream"));
    }
    if packets.any(|packet| packet[4] != 0x47) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "encrypted Blu-ray disc",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "disc_tests.rs"]
mod tests;
