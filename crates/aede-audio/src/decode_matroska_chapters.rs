//! Chapters of a film whose sound the direct AC-3 reader plays.
use super::{
    super::film_chapters::{Mark, Timeline, frames},
    CLUSTER, Elements, INVALID, child, children, open, unsigned,
};
use std::{
    fs::File,
    io::{BufReader, Seek, SeekFrom},
};
use symphonia::core::errors::{Error, Result};

const CHAPTERS: u32 = 0x1043_a770;
const SEEK_HEAD: u32 = 0x114d_9b74;
const EDITION: u32 = 0x45b9;
const ATOM: u32 = 0xb6;
const MAX_CHAPTERS: usize = 999;

/// `None` when this is not a Matroska film the direct AC-3 reader plays.
pub(in crate::decode) fn timeline(file: &File) -> Result<Option<Timeline>> {
    let Some(film) = open(file)? else {
        return Ok(None);
    };
    let (rate, scale) = (film.reader.rate, film.reader.scale);
    // Frame zero is the first sound block, which may follow the first picture.
    let origin = i128::from(film.reader.origin) * i128::from(scale);
    let ticks = film.params.n_frames.unwrap_or(0);
    Ok(Some(Timeline {
        rate,
        total: frames(i128::from(ticks) * i128::from(scale) - origin, rate),
        origin,
        marks: marks(file.try_clone()?)?,
    }))
}

/// Chapter starts in nanoseconds, with their first name.
fn marks(mut file: File) -> Result<Vec<Mark>> {
    file.seek(SeekFrom::Start(0))?;
    let end = file.metadata()?.len();
    let mut elements = Elements {
        input: BufReader::with_capacity(64 * 1024, file),
        at: 0,
        end,
    };
    let (_, header) = elements.next()?.ok_or(INVALID)?;
    elements.master(header)?;
    let (_, size) = elements.next()?.ok_or(INVALID)?;
    let base = elements.at;
    elements.end = size.map_or(end, |size| base + size);
    let mut pointer = None;
    while let Some((id, size)) = elements.next()? {
        match id {
            CHAPTERS => return edition(&elements.master(size)?),
            CLUSTER => break,
            SEEK_HEAD => {
                let data = elements.master(size)?;
                for (_, body) in children(&data)?.into_iter().filter(|(id, _)| *id == 0x4dbb) {
                    let entry = children(body)?;
                    if child(&entry, 0x53ab) == Some(CHAPTERS.to_be_bytes().as_slice()) {
                        pointer = child(&entry, 0x53ac)
                            .and_then(unsigned)
                            .and_then(|at| base.checked_add(at));
                    }
                }
            }
            _ => {
                let size = size.ok_or(INVALID)?;
                elements.go(elements.at + size)?;
            }
        }
    }
    // An edited file may keep its chapters after the picture.
    let Some(at) = pointer.filter(|at| *at < elements.end) else {
        return Ok(Vec::new());
    };
    elements.go(at)?;
    match elements.next()? {
        Some((CHAPTERS, size)) => edition(&elements.master(size)?),
        _ => Err(INVALID),
    }
}

/// The default edition, or the first one shown.
fn edition(data: &[u8]) -> Result<Vec<Mark>> {
    let mut editions = Vec::new();
    for (_, body) in children(data)?.into_iter().filter(|(id, _)| *id == EDITION) {
        editions.push(children(body)?);
    }
    let flag = |row: &[(u32, &[u8])], id, default| {
        child(row, id).and_then(unsigned).unwrap_or(default) != 0
    };
    editions.retain(|row| !flag(row, 0x45bd, 0));
    let Some(chosen) = editions
        .iter()
        .find(|row| flag(row, 0x45db, 0))
        .or(editions.first())
    else {
        return Ok(Vec::new());
    };
    if flag(chosen, 0x45dd, 0) {
        // Ordered chapters are a playback programme that can jump, repeat or open other files.
        return Err(Error::Unsupported("ordered Matroska chapters"));
    }
    let mut found = Vec::new();
    // Nested chapters divide a chapter further; the outer ones are the songs.
    for (_, body) in chosen.iter().filter(|(id, _)| *id == ATOM) {
        let atom = children(body)?;
        if flag(&atom, 0x98, 0) || !flag(&atom, 0x4598, 1) {
            continue;
        }
        let start = child(&atom, 0x91).and_then(unsigned).ok_or(INVALID)?;
        let title = match child(&atom, 0x80) {
            Some(display) => child(&children(display)?, 0x85)
                .and_then(|text| std::str::from_utf8(text).ok())
                .map(str::to_owned),
            None => None,
        };
        found.push((start, title));
        if found.len() > MAX_CHAPTERS {
            return Err(INVALID);
        }
    }
    Ok(found)
}

#[cfg(test)]
#[path = "decode_matroska_chapters_tests.rs"]
mod tests;
