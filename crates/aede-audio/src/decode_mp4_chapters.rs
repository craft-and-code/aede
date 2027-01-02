//! Chapters of an MP4 film whose sound is AC-3 or E-AC-3.
//!
//! Two notations exist: a text track that the picture refers to, and a short list
//! that Nero introduced. Files often carry both; the track is the more exact one.
use super::{
    super::{
        aac_mp4::boxes::{Atom, Reader, wide, word},
        film_chapters::Mark,
    },
    INVALID, UNSUPPORTED, duration,
};
use std::fs::File;
use symphonia::core::errors::Result;

const MAX_CHAPTERS: usize = 999;
/// Far above any title; the reader's own limit is close to it.
const MAX_TEXT: usize = 32 * 1024;

/// Chapter starts on the film's timeline, in nanoseconds, with their names.
pub(super) fn marks(file: &mut File) -> Result<Vec<Mark>> {
    let mut r = Reader::new(file)?;
    let root = Atom {
        kind: *b"root",
        body: 0,
        end: r.length,
    };
    let movie = r.one(root, *b"moov")?;
    let children = r.children(movie.body, movie.end)?;
    let tracks: Vec<_> = children.iter().filter(|a| a.kind == *b"trak").collect();
    let mut wanted = Vec::new();
    for track in &tracks {
        if let Some(references) = find(&mut r, **track, *b"tref")?
            && let Some(chapters) = find(&mut r, references, *b"chap")?
        {
            let length = usize::try_from(chapters.end - chapters.body).map_err(|_| INVALID)?;
            let ids = r.payload(chapters, length)?;
            wanted.extend(
                ids.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|id| u32::from_be_bytes(*id)),
            );
        }
    }
    for track in tracks {
        let header = r.one(*track, *b"tkhd")?;
        let head = r.payload(header, 24)?;
        let id = word(&head, if head[0] == 1 { 20 } else { 12 })?;
        if !wanted.contains(&id) {
            continue;
        }
        let media = r.one(*track, *b"mdia")?;
        let handler = r.one(media, *b"hdlr")?;
        // A second reference may name a track of still pictures.
        if matches!(&r.payload(handler, 12)?[8..], b"text" | b"sbtl") {
            return text_track(&mut r, *track, media);
        }
    }
    let Some(data) = find(&mut r, movie, *b"udta")? else {
        return Ok(Vec::new());
    };
    match find(&mut r, data, *b"chpl")? {
        Some(list) => nero(&mut r, list),
        None => Ok(Vec::new()),
    }
}

fn find(r: &mut Reader<'_>, parent: Atom, kind: [u8; 4]) -> Result<Option<Atom>> {
    let children = r.children(parent.body, parent.end)?;
    Ok(children.into_iter().find(|atom| atom.kind == kind))
}

/// The rows of a table box whose count follows `skip` bytes, `width` bytes each.
fn table(r: &mut Reader<'_>, atom: Atom, skip: usize, width: usize) -> Result<Vec<u8>> {
    let head = r.payload(atom, skip + 4)?;
    let rows = word(&head, skip)? as usize;
    if rows > MAX_CHAPTERS {
        return Err(INVALID);
    }
    let mut data = r.payload(atom, skip + 4 + rows * width)?;
    Ok(data.split_off(skip + 4))
}

/// Every sample is one title, shown from its own time until the next one's.
fn text_track(r: &mut Reader<'_>, track: Atom, media: Atom) -> Result<Vec<Mark>> {
    let header = r.one(media, *b"mdhd")?;
    let (clock, _) = duration(r, header)?;
    let skipped = match find(r, track, *b"edts")? {
        Some(edits) => {
            let list = r.one(edits, *b"elst")?;
            let version = r.payload(list, 1)?[0];
            let entry = r.payload(list, if version == 1 { 28 } else { 20 })?;
            // An empty edit would have to be added to every time.
            let (start, speed) = if version == 1 {
                (wide(&entry, 16)?, word(&entry, 24)?)
            } else {
                (u64::from(word(&entry, 12)?), word(&entry, 16)?)
            };
            if word(&entry, 4)? != 1 || speed != 0x0001_0000 {
                return Err(UNSUPPORTED);
            }
            start
        }
        None => 0,
    };
    let information = r.one(media, *b"minf")?;
    let samples = r.one(information, *b"stbl")?;
    let atom = r.one(samples, *b"stts")?;
    let durations = table(r, atom, 4, 8)?;
    let atom = r.one(samples, *b"stsz")?;
    let head = r.payload(atom, 12)?;
    let (same, count) = (word(&head, 4)?, word(&head, 8)? as usize);
    if count > MAX_CHAPTERS {
        return Err(INVALID);
    }
    let sizes = if same == 0 {
        table(r, atom, 8, 4)?
    } else {
        same.to_be_bytes().repeat(count)
    };
    let atom = r.one(samples, *b"stsc")?;
    let groups = table(r, atom, 4, 12)?;
    let offsets = match find(r, samples, *b"co64")? {
        Some(atom) => table(r, atom, 4, 8)?
            .as_chunks::<8>()
            .0
            .iter()
            .map(|row| u64::from_be_bytes(*row))
            .collect::<Vec<_>>(),
        None => {
            let atom = r.one(samples, *b"stco")?;
            let rows = table(r, atom, 4, 4)?;
            let rows = rows.as_chunks::<4>().0.iter();
            rows.map(|row| u64::from(u32::from_be_bytes(*row)))
                .collect()
        }
    };
    let mut times = Vec::new();
    let mut time = 0_u64;
    for row in durations.as_chunks::<8>().0 {
        for _ in 0..word(row, 0)? {
            if times.len() == count {
                break;
            }
            times.push(time);
            time = time.checked_add(word(row, 4)?.into()).ok_or(INVALID)?;
        }
    }
    let mut sizes = sizes.as_chunks::<4>().0.iter();
    let mut found = Vec::new();
    for (index, offset) in (1_u32..).zip(offsets) {
        // The last group whose first chunk is not after this one applies.
        let mut held = 0;
        for group in groups.as_chunks::<12>().0 {
            if word(group, 0)? <= index {
                held = word(group, 4)?;
            }
        }
        let mut at = offset;
        for _ in 0..held {
            let Some(size) = sizes.next().map(|size| u32::from_be_bytes(*size)) else {
                break;
            };
            let time = *times.get(found.len()).ok_or(INVALID)?;
            let ns = u128::from(time.saturating_sub(skipped)) * 1_000_000_000 / u128::from(clock);
            let title = title(r, at, size as usize)?;
            found.push((u64::try_from(ns).map_err(|_| INVALID)?, title));
            at = at.checked_add(size.into()).ok_or(INVALID)?;
        }
    }
    if found.len() != count {
        return Err(INVALID);
    }
    Ok(found)
}

/// A length-prefixed text, followed by optional style boxes.
fn title(r: &mut Reader<'_>, at: u64, size: usize) -> Result<Option<String>> {
    if size > MAX_TEXT {
        return Err(INVALID);
    }
    let data = r.bytes(at, size)?;
    let Some((length, text)) = data.split_first_chunk::<2>() else {
        return Ok(None);
    };
    let text = text
        .get(..usize::from(u16::from_be_bytes(*length)))
        .ok_or(INVALID)?;
    let wide = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<_> = bytes.as_chunks::<2>().0.iter().map(|b| read(*b)).collect();
        String::from_utf16(&units).ok()
    };
    Ok(match text {
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        _ => String::from_utf8(text.to_vec()).ok(),
    })
}

/// Starts count 100 nanoseconds and precede a short name.
fn nero(r: &mut Reader<'_>, list: Atom) -> Result<Vec<Mark>> {
    let length = usize::try_from(list.end - list.body).map_err(|_| INVALID)?;
    let data = r.payload(list, length)?;
    let skip = if data.first() == Some(&1) { 8 } else { 4 };
    let (&count, mut rows) = data
        .get(skip..)
        .and_then(<[u8]>::split_first)
        .ok_or(INVALID)?;
    let mut found = Vec::new();
    for _ in 0..count {
        let (start, rest) = rows.split_first_chunk::<8>().ok_or(INVALID)?;
        let (&length, rest) = rest.split_first().ok_or(INVALID)?;
        let (text, rest) = rest.split_at_checked(usize::from(length)).ok_or(INVALID)?;
        let ns = u64::from_be_bytes(*start).checked_mul(100).ok_or(INVALID)?;
        found.push((ns, String::from_utf8(text.to_vec()).ok()));
        rows = rest;
    }
    Ok(found)
}

#[cfg(test)]
#[path = "decode_mp4_chapters_tests.rs"]
mod tests;
