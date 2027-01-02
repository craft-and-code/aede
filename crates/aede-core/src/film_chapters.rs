//! Films an administrator chose to list by chapter.
//!
//! A concert film is one long track. Its chapters usually mark the songs, but its ratings, notes
//! and playlists belong to the single track, so nothing is divided until someone asks for it.
//! The physical file keeps its own reading beside the chapters: taking the choice back restores
//! the long track, under its former identity, at the next scan. The film is never written to.
use crate::{json::Json, model::AudioFile, store::StoreError, tags::AudioProperties};
use std::collections::HashSet;

#[cfg(feature = "experimental-ac3")]
use crate::{
    bluray::Range,
    data_image::{Entry, Metadata},
    model::ScannedFile,
    tags::RawTags,
    text,
};
#[cfg(feature = "experimental-ac3")]
use aede_audio::decode::{Chapters, DecodeOptions, PcmStreamDecoder, film_chapters};
#[cfg(feature = "experimental-ac3")]
use std::{collections::BTreeMap, io, path::Path};

/// How the chapters of each container are named in the catalogue.
pub(crate) const FORMATS: [(&str, &str); 2] =
    [("matroska", "matroska-chapters"), ("mp4", "mp4-chapters")];
/// The end of the last chapter comes from the container, which rounds it.
#[cfg(feature = "experimental-ac3")]
const LONGEST_SILENCE_MS: u64 = 1_000;

/// Whether this source is divided by its own chapters and not by a disc's playlist.
#[cfg(feature = "experimental-ac3")]
pub(crate) fn is_film(source: &Path) -> bool {
    !crate::bluray::is_playlist(source)
}

/// Whether a member list holds the chapters of a film.
pub(crate) fn is_format(filesystem: &str) -> bool {
    FORMATS.iter().any(|(_, name)| *name == filesystem)
}

/// The catalogue name of a film's chapters, when exact intervals of its sound can be
/// reached without decoding what precedes them.
pub(crate) fn format(properties: &AudioProperties) -> Option<&'static str> {
    let (_, name) = FORMATS
        .iter()
        .find(|(container, _)| *container == properties.container)?;
    matches!(properties.codec.as_str(), "ac3" | "eac3" | "ac-3" | "ec-3").then_some(*name)
}

/// Whether a catalogued film is currently listed by chapter.
pub fn is_split(file: &AudioFile) -> bool {
    file.data_image
        .as_ref()
        .is_some_and(|image| is_format(&image.filesystem))
}

/// Number of tracks a film would give, and how many of them have a name of their own.
/// `None` when it cannot be divided: another format or codec, or fewer than two chapters.
///
/// # Errors
/// An I/O failure, or chapters that cannot be read.
#[cfg(feature = "experimental-ac3")]
pub fn count(file: &AudioFile) -> io::Result<Option<(usize, usize)>> {
    if format(&file.properties).is_none() {
        return Ok(None);
    }
    Ok(film_chapters(Path::new(&file.path))?
        .filter(|film| film.chapters.len() > 1)
        .map(|film| {
            let named = film.chapters.iter().enumerate();
            let named = named.filter(|(at, row)| name(row.title.as_deref(), at + 1).is_some());
            (film.chapters.len(), named.count())
        }))
}

/// A chapter's own name. Disc copying tools write “Chapter 01” where there is none.
#[cfg(feature = "experimental-ac3")]
fn name(title: Option<&str>, number: usize) -> Option<&str> {
    let title = title?.trim();
    let generic = title.rsplit_once(' ').is_some_and(|(word, digits)| {
        digits.parse() == Ok(number)
            && [
                "chapter",
                "chapitre",
                "rozdział",
                "kapitel",
                "capítulo",
                "capitolo",
            ]
            .contains(&word.to_lowercase().as_str())
    });
    (!title.is_empty() && !generic).then_some(title)
}

/// Keep or drop the choice for one film. Returns whether anything changed.
pub fn set(chosen: &mut Vec<String>, path: &str, split: bool) -> bool {
    let at = chosen.iter().position(|row| row == path);
    match (at, split) {
        (Some(at), false) => {
            chosen.remove(at);
        }
        (None, true) => chosen.push(path.to_owned()),
        _ => return false,
    }
    true
}

pub(crate) fn read(value: &Json) -> Result<Vec<String>, StoreError> {
    let invalid = || StoreError::Invalid("invalid divided films");
    let Some(rows) = value.get("split_films") else {
        return Ok(Vec::new());
    };
    let mut seen = HashSet::new();
    rows.as_arr()
        .ok_or_else(invalid)?
        .iter()
        .map(|row| {
            let path = row.as_str().filter(|path| !path.is_empty());
            let path = path.ok_or_else(invalid)?;
            seen.insert(path)
                .then(|| path.to_owned())
                .ok_or_else(invalid)
        })
        .collect()
}

/// Divide the chosen films and put the others back together. A film whose chapters cannot be
/// read stays one track, and the scan reports why.
#[cfg(feature = "experimental-ac3")]
pub(crate) fn attach(
    files: &mut [ScannedFile],
    readable_files: usize,
    chosen: &[String],
    failures: &mut Vec<(String, String)>,
) {
    let chosen: HashSet<_> = chosen.iter().map(String::as_str).collect();
    for (index, file) in files.iter_mut().enumerate() {
        let split = file
            .tags
            .data_image
            .as_ref()
            .is_some_and(|image| is_format(&image.filesystem));
        let wanted = format(&file.tags.properties).filter(|_| chosen.contains(file.path.as_str()));
        if split && wanted.is_none() {
            file.tags.data_image = None;
        }
        // Retained offline files can be put back together, but reading new chapters
        // requires a file that was present in the scan.
        let Some(filesystem) = wanted.filter(|_| !split && index < readable_files) else {
            continue;
        };
        match film_chapters(Path::new(&file.path)) {
            Ok(Some(film)) if film.chapters.len() > 1 => {
                file.tags.data_image = Some(metadata(file, film, filesystem));
            }
            Ok(_) => failures.push((
                file.path.clone(),
                "this film has no chapters that can be listed".into(),
            )),
            Err(error) => failures.push((file.path.clone(), format!("film chapters: {error}"))),
        }
    }
    number_discs(files);
}

#[cfg(feature = "experimental-ac3")]
fn metadata(file: &ScannedFile, film: Chapters, filesystem: &str) -> Metadata {
    let source = &file.tags;
    let album = album(source, &file.path);
    let entries = (1..)
        .zip(film.chapters)
        .map(|(number, chapter)| {
            let range = Range {
                number,
                start: chapter.start,
                end: chapter.end,
            };
            let mut tags = RawTags {
                properties: AudioProperties {
                    duration_ms: range.duration_ms(film.sample_rate),
                    sample_rate: Some(film.sample_rate),
                    ..source.properties.clone()
                },
                fields: source.fields.clone(),
                ..RawTags::default()
            };
            for key in ["title", "tracknumber", "tracktotal", "totaltracks", "album"] {
                tags.fields.remove(key);
            }
            if let Some(title) = name(chapter.title.as_deref(), number as usize) {
                tags.insert("title", title);
            }
            tags.insert("album", album.as_str());
            tags.insert("tracknumber", number.to_string());
            Entry {
                path: crate::bluray::coordinate(number),
                size: file.size,
                tags,
                cue: None,
                chapter: Some(range),
            }
        })
        .collect();
    Metadata {
        filesystem: filesystem.to_owned(),
        entries,
    }
}

/// An album tag, or else the file's name. The title inside a film often names whoever made the
/// copy, so it is used only when a disc copying tool numbered the file, as in `B1_t00.mkv`.
#[cfg(feature = "experimental-ac3")]
fn album(source: &RawTags, path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let numbered = stem.rsplit_once("_t").is_some_and(|(_, digits)| {
        digits.len() == 2 && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    let title = source.first("title").filter(|_| numbered);
    source.first("album").or(title).map_or(stem, str::to_owned)
}

/// Films of one concert in one folder would otherwise all start at track one of one disc.
#[cfg(feature = "experimental-ac3")]
fn number_discs(files: &mut [ScannedFile]) {
    let mut albums = BTreeMap::<(String, String), Vec<usize>>::new();
    for (at, file) in files.iter().enumerate() {
        let Some(image) = file.tags.data_image.as_ref() else {
            continue;
        };
        if is_format(&image.filesystem)
            && file.tags.first("discnumber").is_none()
            && let Some(album) = image
                .entries
                .first()
                .and_then(|row| row.tags.first("album"))
        {
            let folder = text::folder(&file.path).to_owned();
            albums
                .entry((folder, album.to_owned()))
                .or_default()
                .push(at);
        }
    }
    for mut parts in albums.into_values() {
        parts.sort_by(|a, b| files[*a].path.cmp(&files[*b].path));
        let several = parts.len() > 1;
        for (disc, at) in (1..).zip(parts) {
            let Some(image) = files[at].tags.data_image.as_mut() else {
                continue;
            };
            for entry in &mut image.entries {
                entry.tags.fields.remove("discnumber");
                if several {
                    entry.tags.insert("discnumber", format!("{disc}"));
                }
            }
        }
    }
}

/// A progressive visit of one chapter, with a chapter-relative clock.
#[cfg(feature = "experimental-ac3")]
pub(crate) struct Playback {
    path: std::path::PathBuf,
    range: Range,
    /// Next frame of the film to return.
    position: u64,
    decoder: Option<PcmStreamDecoder>,
    /// Frames the open decoder still has to drop to reach `position`.
    skip: u64,
    /// A failure is final: later reads must not resume past damaged sound.
    failed: bool,
    pub sample_rate: u32,
    pub channels: u16,
    pub channel_mask: Option<u32>,
}

#[cfg(feature = "experimental-ac3")]
impl Playback {
    pub(crate) fn open(path: &Path, member: &Entry, range: &Range) -> Result<Self, String> {
        Self::checked(path, member, range)?;
        let decoder = decoder(path)?;
        let expected = &member.tags.properties;
        let channels = u16::try_from(decoder.channels).map_err(|error| error.to_string())?;
        if expected.sample_rate != Some(decoder.sample_rate) || expected.channels != Some(channels)
        {
            return Err("film sound changed; scan again".into());
        }
        let mut visit = Self {
            path: path.to_owned(),
            range: range.clone(),
            position: range.start,
            sample_rate: decoder.sample_rate,
            channels,
            channel_mask: decoder.channel_mask,
            decoder: None,
            skip: 0,
            failed: false,
        };
        visit.enter(decoder)?;
        Ok(visit)
    }

    /// Read the chapters again and refuse a selection the film no longer matches.
    pub(crate) fn checked(path: &Path, member: &Entry, range: &Range) -> Result<(), String> {
        let changed = || "film changed; scan again".to_owned();
        if !range.valid(&member.path) {
            return Err("invalid film chapter selection".into());
        }
        let size = std::fs::metadata(path).map_err(|error| error.to_string())?;
        if size.len() != member.size {
            return Err(changed());
        }
        let film = film_chapters(path).map_err(|error| error.to_string())?;
        let found = film.is_some_and(|film| {
            member.tags.properties.sample_rate == Some(film.sample_rate)
                && film
                    .chapters
                    .get(range.number as usize - 1)
                    .is_some_and(|row| (row.start, row.end) == (range.start, range.end))
        });
        found.then_some(()).ok_or_else(changed)
    }

    /// Move an unread decoder to the current position.
    fn enter(&mut self, mut decoder: PcmStreamDecoder) -> Result<(), String> {
        let reached = decoder.seek_ac3(self.position).map_err(|error| error.0)?;
        self.skip = self.position - reached.unwrap_or(0).min(self.position);
        self.decoder = Some(decoder);
        Ok(())
    }

    /// Move to a frame of the chapter, clamped to its end.
    pub(crate) fn seek(&mut self, relative: u64) -> u64 {
        self.position = self.range.start + relative.min(self.range.end - self.range.start);
        self.decoder = None;
        self.position - self.range.start
    }

    /// Next interleaved samples, or `None` exactly at the chapter's end.
    pub(crate) fn next_chunk(&mut self) -> Result<Option<Vec<f64>>, String> {
        if self.failed {
            return Err("film reader already failed".into());
        }
        let result = self.read();
        self.failed = result.is_err();
        result
    }

    fn read(&mut self) -> Result<Option<Vec<f64>>, String> {
        if self.position == self.range.end {
            return Ok(None);
        }
        if self.decoder.is_none() {
            let decoder = decoder(&self.path)?;
            self.enter(decoder)?;
        }
        let channels = usize::from(self.channels);
        let left = self.range.end - self.position;
        while let Some(decoder) = &mut self.decoder {
            let Some(mut samples) = decoder.next_chunk_f64().map_err(|error| error.0)? else {
                if left > u64::from(self.sample_rate) * LONGEST_SILENCE_MS / 1_000 {
                    return Err("film sound ends before its chapter".into());
                }
                self.position = self.range.end;
                return Ok(None);
            };
            let frames = (samples.len() / channels) as u64;
            if frames <= self.skip {
                self.skip -= frames;
                continue;
            }
            samples.drain(..self.skip as usize * channels);
            let kept = (frames - self.skip).min(left);
            self.skip = 0;
            samples.truncate(kept as usize * channels);
            self.position += kept;
            return Ok(Some(samples));
        }
        Ok(None)
    }
}

#[cfg(feature = "experimental-ac3")]
fn decoder(path: &Path) -> Result<PcmStreamDecoder, String> {
    PcmStreamDecoder::open_for_playback_with_rate(
        path,
        DecodeOptions::default(),
        Default::default(),
    )
    .map_err(|error| error.to_string())
}

#[cfg(all(test, feature = "experimental-ac3"))]
#[path = "film_chapters_tests.rs"]
mod tests;
