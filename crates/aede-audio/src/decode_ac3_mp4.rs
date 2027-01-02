//! Find an MP4 AC-3 track, which the pinned demuxer reads but does not name.
use super::{
    aac_mp4::boxes::{Atom, Reader, wide, word},
    ac3::Trim,
    film_chapters::Timeline,
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};
use symphonia::core::{
    errors::{Error, Result},
    io::MediaSource,
};

#[path = "decode_mp4_chapters.rs"]
mod chapters;

const UNSUPPORTED: Error = Error::Unsupported("MP4 AC-3 requires one unambiguous edit");
const INVALID: Error = Error::DecodeError("invalid MP4 chapters");

/// `None` when this is not an MP4 film with AC-3 sound.
pub(super) fn timeline(file: &mut File) -> Result<Option<Timeline>> {
    let Some((_, Trim::Range { clock, start, end })) = track(file)? else {
        return Ok(None);
    };
    Ok(Some(Timeline {
        rate: clock,
        total: end - start,
        origin: 0,
        marks: chapters::marks(file)?,
    }))
}

/// The demuxer's ordinal identity of the first AC-3 track, if this is an MP4
/// that has one, with the samples its edit list keeps.
pub(super) fn track(file: &mut File) -> Result<Option<(u32, Trim)>> {
    let mut r = Reader::new(file)?;
    if r.length < 8 || r.bytes(4, 4)? != b"ftyp" {
        return Ok(None);
    }
    let root = Atom {
        kind: *b"root",
        body: 0,
        end: r.length,
    };
    let movie = r.one(root, *b"moov")?;
    let tracks = r.children(movie.body, movie.end)?;
    for (id, track) in (0..).zip(tracks.into_iter().filter(|atom| atom.kind == *b"trak")) {
        let media = r.one(track, *b"mdia")?;
        let information = r.one(media, *b"minf")?;
        let table = r.one(information, *b"stbl")?;
        let description = r.one(table, *b"stsd")?;
        // Version, flags and entry count precede the first entry's size and name.
        if description.end - description.body < 16 {
            continue;
        }
        if !matches!(&r.payload(description, 16)?[12..], b"ac-3" | b"ec-3") {
            continue;
        }
        let movie_header = r.one(movie, *b"mvhd")?;
        let media_header = r.one(media, *b"mdhd")?;
        let movie_time = duration(&mut r, movie_header)?;
        let media_time = duration(&mut r, media_header)?;
        let trim = range(&mut r, track, movie_time.0, media_time)?;
        return Ok(Some((id, trim)));
    }
    Ok(None)
}

/// A view of the film in which only one track exists: the others read as free space. `None`
/// when there is nothing to hide, or when fragments would still refer to the hidden tracks.
pub(super) fn alone(mut file: File, id: u32) -> Result<Option<OneTrack>> {
    let mut r = Reader::new(&mut file)?;
    let length = r.length;
    let root = Atom {
        kind: *b"root",
        body: 0,
        end: length,
    };
    let movie = r.one(root, *b"moov")?;
    let mut start = movie.body;
    let mut hidden = Vec::new();
    let mut track = 0;
    for atom in r.children(movie.body, movie.end)? {
        if atom.kind == *b"mvex" {
            return Ok(None);
        }
        if atom.kind == *b"trak" {
            if track != id {
                // An atom's name follows the first four bytes of its size.
                hidden.push(start + 4);
            }
            track += 1;
        }
        start = atom.end;
    }
    if hidden.is_empty() {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(Some(OneTrack {
        file,
        hidden,
        length,
        at: 0,
    }))
}

/// The film's bytes, with the names of the hidden tracks replaced while reading.
pub(super) struct OneTrack {
    file: File,
    hidden: Vec<u64>,
    length: u64,
    at: u64,
}

impl Read for OneTrack {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read(buffer)?;
        let end = self.at + read as u64;
        for &name in &self.hidden {
            for (byte, place) in b"free".iter().zip(name..) {
                if (self.at..end).contains(&place) {
                    buffer[(place - self.at) as usize] = *byte;
                }
            }
        }
        self.at = end;
        Ok(read)
    }
}

impl Seek for OneTrack {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = self.file.seek(to)?;
        Ok(self.at)
    }
}

impl MediaSource for OneTrack {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.length)
    }
}

/// Clock and length from an `mvhd` or `mdhd` box.
fn duration(r: &mut Reader<'_>, atom: Atom) -> Result<(u32, u64)> {
    let version = r.payload(atom, 1)?[0];
    let data = r.payload(atom, if version == 1 { 32 } else { 20 })?;
    let (clock, length) = match version {
        0 => (word(&data, 12)?, u64::from(word(&data, 16)?)),
        1 => (word(&data, 20)?, wide(&data, 24)?),
        _ => return Err(UNSUPPORTED),
    };
    if clock == 0 {
        return Err(UNSUPPORTED);
    }
    Ok((clock, length))
}

/// The part of the track its edit list keeps, on the track's own clock.
fn range(r: &mut Reader<'_>, track: Atom, movie: u32, media: (u32, u64)) -> Result<Trim> {
    let (clock, length) = media;
    let whole = Trim::Range {
        clock,
        start: 0,
        end: length,
    };
    let children = r.children(track.body, track.end)?;
    let Some(edits) = children.into_iter().find(|atom| atom.kind == *b"edts") else {
        return Ok(whole);
    };
    let list = r.one(edits, *b"elst")?;
    let head = r.payload(list, 8)?;
    if word(&head, 4)? != 1 {
        return Err(UNSUPPORTED);
    }
    let (kept, start, speed) = if head[0] == 1 {
        let entry = r.payload(list, 28)?;
        (wide(&entry, 8)?, wide(&entry, 16)?, word(&entry, 24)?)
    } else {
        let entry = r.payload(list, 20)?;
        let kept = u64::from(word(&entry, 8)?);
        (kept, u64::from(word(&entry, 12)?), word(&entry, 16)?)
    };
    let available = length.checked_sub(start).ok_or(UNSUPPORTED)?;
    if speed != 0x0001_0000 {
        return Err(UNSUPPORTED);
    }
    // Movie clocks are coarse: an edit within one tick of the end keeps it all.
    let scaled = u128::from(kept) * u128::from(clock);
    let needed = u128::from(available) * u128::from(movie);
    let frames = if scaled + u128::from(clock) > needed {
        available
    } else if scaled.is_multiple_of(u128::from(movie)) {
        u64::try_from(scaled / u128::from(movie)).map_err(|_| UNSUPPORTED)?
    } else {
        return Err(UNSUPPORTED);
    };
    Ok(Trim::Range {
        clock,
        start,
        end: start + frames,
    })
}
