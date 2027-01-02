//! Find an MP4 AC-3 track, which the pinned demuxer reads but does not name.
use super::{
    aac_mp4::boxes::{Atom, Reader, wide, word},
    ac3::Trim,
};
use std::fs::File;
use symphonia::core::errors::{Error, Result};

const UNSUPPORTED: Error = Error::Unsupported("MP4 AC-3 requires one unambiguous edit");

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
