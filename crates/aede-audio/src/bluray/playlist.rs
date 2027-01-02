//! Bounded reader for the `MPLS` fields that select and time audio.
use super::{TICKS, invalid, open_regular};
use std::{
    collections::HashSet,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_PLAYLIST: u64 = 4 * 1024 * 1024;
/// Menus, logos and previews are shorter than any admitted programme.
const SHORTEST_PROGRAMME: u64 = 60 * TICKS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stream {
    pub pid: u16,
    pub coding: u8,
    pub stereo: bool,
    pub multichannel: bool,
    /// Three letters, or empty.
    pub language: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Item {
    pub clip: String,
    pub start: u64,
    pub end: u64,
    pub streams: Vec<Stream>,
    /// Packet identifier and language.
    pub subtitles: Vec<(u16, String)>,
}

impl Item {
    /// The same recording; languages are only labels.
    fn repeats(&self, other: &Self) -> bool {
        let streams = |item: &Self| -> Vec<_> {
            let keys = item.streams.iter();
            keys.map(|s| (s.pid, s.coding, s.stereo)).collect()
        };
        (&self.clip, self.start, self.end) == (&other.clip, other.start, other.end)
            && streams(self) == streams(other)
    }
}

#[derive(Debug)]
pub(super) struct Playlist {
    pub items: Vec<Item>,
    /// Play-item index and position on that clip's clock.
    pub marks: Vec<(usize, u64)>,
}

impl Playlist {
    /// Prefer a stereo LPCM stream, like the stereo area of an SACD.
    pub(super) fn preferred_stream(&self) -> io::Result<u16> {
        let first = self
            .items
            .first()
            .ok_or_else(|| invalid("Blu-ray playlist is empty"))?;
        let mut supported = first.streams.iter().filter(|s| s.coding == 0x80);
        let fallback = supported.clone().next();
        supported
            .find(|stream| stream.stereo)
            .or(fallback)
            .map(|stream| stream.pid)
            .ok_or_else(|| {
                let names: Vec<_> = first
                    .streams
                    .iter()
                    .map(|s| coding_name(s.coding))
                    .collect();
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!(
                        "Blu-ray programme has no supported audio stream (found: {})",
                        if names.is_empty() {
                            "none".into()
                        } else {
                            names.join(", ")
                        }
                    ),
                )
            })
    }

    pub(super) fn audio_items(&self, pid: u16) -> usize {
        self.items
            .iter()
            .filter(|item| item.streams.iter().any(|stream| stream.pid == pid))
            .count()
    }

    /// Menus loop one clip; a programme never repeats its own.
    fn is_programme(&self) -> bool {
        let mut seen = HashSet::new();
        self.items.iter().all(|item| seen.insert(&item.clip))
            && self.items.iter().map(|i| i.end - i.start).sum::<u64>() >= SHORTEST_PROGRAMME
    }
}

pub(super) fn coding_name(coding: u8) -> &'static str {
    match coding {
        0x80 => "LPCM",
        0x81 => "AC-3",
        0x82 => "DTS",
        0x83 => "TrueHD",
        0x84 | 0xa1 => "E-AC-3",
        0x85 | 0x86 | 0xa2 => "DTS-HD",
        _ => "unknown",
    }
}

/// Playlists of one `BDMV/PLAYLIST` folder that hold a programme, in name order.
///
/// Menus, short logos, loops and repeated copies of an earlier programme are
/// left out. An unreadable playlist is kept, so that reading it reports why.
pub fn programmes(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if !hidden
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mpls"))
        {
            paths.push(path);
        }
    }
    Ok(select_programmes(paths))
}

/// Drop menus and repeated programmes from the playlist paths admitted by the caller.
pub fn select_programmes(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort();
    let mut seen: Vec<Vec<Item>> = Vec::new();
    paths.retain(|path| match read(path) {
        Ok(list) => {
            let repeated = seen.iter().any(|items| {
                items.len() == list.items.len()
                    && items.iter().zip(&list.items).all(|(a, b)| a.repeats(b))
            });
            let fresh = list.is_programme() && !repeated;
            if fresh {
                seen.push(list.items);
            }
            fresh
        }
        Err(_) => true,
    });
    paths
}

/// Locate a clip by its numeric name; discs use either extension case.
pub(super) fn clip_path(bdmv: &Path, clip: &str) -> io::Result<PathBuf> {
    let folder = bdmv.join("STREAM");
    if !std::fs::symlink_metadata(&folder)?.is_dir() {
        return Err(invalid("Blu-ray STREAM is not an ordinary directory"));
    }
    let lower = folder.join(format!("{clip}.m2ts"));
    let upper = folder.join(format!("{clip}.M2TS"));
    match std::fs::symlink_metadata(&lower) {
        Ok(metadata) if metadata.is_file() => Ok(lower),
        Ok(_) => Err(invalid("Blu-ray clip is not an ordinary file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if std::fs::symlink_metadata(&upper)?.is_file() {
                Ok(upper)
            } else {
                Err(invalid("Blu-ray clip is not an ordinary file"))
            }
        }
        Err(error) => Err(error),
    }
}

pub(super) fn read(path: &Path) -> io::Result<Playlist> {
    let mut data = Vec::new();
    open_regular(path)?
        .take(MAX_PLAYLIST + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_PLAYLIST {
        return Err(invalid("Blu-ray playlist exceeds its size limit"));
    }
    parse(&data).ok_or_else(|| invalid("malformed Blu-ray playlist"))
}

fn parse(data: &[u8]) -> Option<Playlist> {
    if data.get(..4)? != b"MPLS" {
        return None;
    }
    let mut list = data.get(usize::try_from(be32(data, 8)?).ok()?..)?;
    let count = be16(list, 6)?;
    list = list.get(10..)?;
    let mut items = Vec::new();
    for _ in 0..count {
        let length = usize::from(be16(list, 0)?);
        items.push(play_item(list.get(2..2 + length)?)?);
        list = list.get(2 + length..)?;
    }
    let table = data.get(usize::try_from(be32(data, 12)?).ok()?..)?;
    let mut marks = Vec::new();
    let marks_end = 6 + usize::from(be16(table, 4)?) * 14;
    for mark in table.get(6..marks_end)?.as_chunks::<14>().0 {
        let item = usize::from(be16(mark, 2)?);
        if item >= items.len() {
            return None;
        }
        // Type 1 is an entry mark; type 2 is a link target, not a chapter.
        if mark[1] == 1 {
            marks.push((item, u64::from(be32(mark, 4)?)));
        }
    }
    Some(Playlist { items, marks })
}

fn play_item(item: &[u8]) -> Option<Item> {
    let clip = item
        .get(..5)
        .filter(|name| name.iter().all(u8::is_ascii_digit))?;
    if item.get(5..9)? != b"M2TS" {
        return None;
    }
    let start = u64::from(be32(item, 12)?);
    let end = u64::from(be32(item, 16)?);
    if start >= end {
        return None;
    }
    // Further angles follow the first; only the first is read.
    let table = if item.get(10)? & 0x10 != 0 {
        34 + usize::from(item.get(32)?.checked_sub(1)?) * 10
    } else {
        32
    };
    let table = item.get(table..)?;
    let video = *table.get(4)?;
    let audio = *table.get(5)?;
    let mut entries = table.get(16..)?;
    let mut streams = Vec::new();
    for index in 0..u16::from(video) + u16::from(audio) {
        let entry = block(&mut entries)?;
        let attributes = block(&mut entries)?;
        // Type 1 names a stream of the main clip; others need a second clip.
        if index >= u16::from(video) && *entry.first()? == 1 {
            streams.push(Stream {
                pid: be16(entry, 1)?,
                coding: *attributes.first()?,
                stereo: attributes.get(1)? >> 4 == 3,
                multichannel: matches!(attributes.get(1)? >> 4, 6 | 12),
                language: language(attributes.get(2..5)),
            });
        }
    }
    // Subtitles never decide whether the audio of a playlist can be read.
    let mut subtitles = Vec::new();
    for _ in 0..*table.get(6)? {
        let (Some(entry), Some(attributes)) = (block(&mut entries), block(&mut entries)) else {
            break;
        };
        if entry.first() == Some(&1)
            && attributes.first() == Some(&0x90)
            && let Some(pid) = be16(entry, 1)
        {
            subtitles.push((pid, language(attributes.get(1..4))));
        }
    }
    Some(Item {
        clip: String::from_utf8(clip.to_vec()).ok()?,
        start,
        end,
        streams,
        subtitles,
    })
}

fn language(code: Option<&[u8]>) -> String {
    code.filter(|code| code.iter().all(u8::is_ascii_lowercase) && *code != b"und")
        .map(|code| String::from_utf8_lossy(code).into_owned())
        .unwrap_or_default()
}

/// Take one length-prefixed block and advance past it.
fn block<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let length = usize::from(*data.first()?);
    let body = data.get(1..1 + length)?;
    *data = data.get(1 + length..)?;
    Some(body)
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}
