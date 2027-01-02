//! Chapters of a film whose AC-3 sound can be entered at an exact frame.
use std::{
    fs::File,
    io::{self, Seek, SeekFrom},
    path::Path,
};
use symphonia::core::errors::Error;

/// A closing mark this near the end is a navigation point, not a track.
const SHORTEST_LAST_SECONDS: u64 = 5;

/// One chapter, in PCM frames of the film's first AC-3 track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    /// First frame.
    pub start: u64,
    /// First frame of the next chapter, or the end of the film.
    pub end: u64,
    /// The name the file gives it, if any.
    pub title: Option<String>,
}

/// The chapters of a film and the clock that counts them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapters {
    /// Frames per second.
    pub sample_rate: u32,
    /// Contiguous intervals that cover the whole film; empty when it has none.
    pub chapters: Vec<Chapter>,
}

/// A chapter start in nanoseconds, with its first name.
pub(super) type Mark = (u64, Option<String>);

/// What a container says about its chapters and the sound they divide.
pub(super) struct Timeline {
    pub rate: u32,
    /// Length of the sound, in frames.
    pub total: u64,
    /// Nanoseconds between the clock of the marks and the first frame.
    pub origin: i128,
    pub marks: Vec<Mark>,
}

fn failure(error: Error) -> io::Error {
    match error {
        Error::IoError(error) => error,
        error => io::Error::new(io::ErrorKind::InvalidData, error.to_string()),
    }
}

/// Nanoseconds as frames, rounded to the nearest one.
pub(super) fn frames(ns: i128, rate: u32) -> u64 {
    (ns.max(0) * i128::from(rate) + 500_000_000).div_euclid(1_000_000_000) as u64
}

/// Read the chapters of a Matroska or MP4 film without decoding it. `None` means
/// that it is neither, or that its first supported sound track is not AC-3 or
/// E-AC-3, so that no exact interval can be played quickly.
///
/// # Errors
/// `InvalidData` for malformed or ordered chapters, and the original kind for I/O failures.
pub fn film_chapters(path: &Path) -> io::Result<Option<Chapters>> {
    let mut file = File::open(path)?;
    let found = match super::ac3_matroska::timeline(&file).map_err(failure)? {
        Some(found) => Some(found),
        None => {
            file.seek(SeekFrom::Start(0))?;
            super::ac3_mp4::timeline(&mut file).map_err(failure)?
        }
    };
    Ok(found.map(divide))
}

fn divide(film: Timeline) -> Chapters {
    let (rate, total) = (film.rate, film.total);
    let mut starts: Vec<Mark> = film
        .marks
        .into_iter()
        .map(|(ns, title)| (frames(i128::from(ns) - film.origin, rate), title))
        .filter(|(start, _)| *start < total)
        .collect();
    starts.sort_by_key(|(start, _)| *start);
    starts.dedup_by_key(|(start, _)| *start);
    if starts.len() > 1
        && let Some((last, _)) = starts.last()
        && total - last <= SHORTEST_LAST_SECONDS * u64::from(rate)
    {
        starts.pop();
    }
    // Sound before the first mark would otherwise belong to no track.
    if let Some((first, _)) = starts.first_mut() {
        *first = 0;
    }
    let ends: Vec<u64> = starts
        .iter()
        .skip(1)
        .map(|(start, _)| *start)
        .chain([total])
        .collect();
    let chapters = starts.into_iter().zip(ends);
    Chapters {
        sample_rate: rate,
        chapters: chapters
            .map(|((start, title), end)| Chapter {
                start,
                end,
                title: title.and_then(|text| name(&text)),
            })
            .collect(),
    }
}

fn name(text: &str) -> Option<String> {
    let text = text.trim_matches(['\0', ' ']);
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}
