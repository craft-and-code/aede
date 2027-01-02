//! Catalogue selections for CD-quality APE programmes with a sibling CUE sheet.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use aede_audio::native::ApePcm16Decoder;

use crate::{
    data_image::{Entry, Metadata},
    model::ScannedFile,
    tags::{RawTags, TagError},
};

const FRAMES_PER_SECTOR: u64 = 588;
const MAX_SECTORS: u64 = 540_000;
const MAX_SHEET: u64 = 256 * 1024;
pub(crate) const FORMAT: &str = "cue";

/// Checked PCM interval from a same-directory CUE sheet.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Range {
    pub sheet: String,
    pub number: u8,
    pub start: u64,
    pub end: u64,
}

impl Range {
    pub(crate) fn valid(&self, name: &str) -> bool {
        valid_basename(&self.sheet, "cue")
            && (1..=99).contains(&self.number)
            && name == coordinate(self.number)
            && valid_frames(self.start, self.end)
    }

    pub(crate) fn duration_ms(&self) -> u64 {
        ((self.end - self.start) / FRAMES_PER_SECTOR) * 1_000 / 75
    }
}

pub(crate) fn valid_frames(start: u64, end: u64) -> bool {
    start < end
        && end <= MAX_SECTORS * FRAMES_PER_SECTOR
        && start.is_multiple_of(FRAMES_PER_SECTOR)
        && end.is_multiple_of(FRAMES_PER_SECTOR)
}

fn coordinate(number: u8) -> String {
    format!("cue-track-{number:02}")
}

fn valid_basename(name: &str, extension: &str) -> bool {
    !name.contains('/')
        && crate::data_image::valid_member(name)
        && Path::new(name)
            .extension()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(extension))
}

#[derive(Default)]
struct Sheet {
    source: String,
    title: Option<String>,
    performer: Option<String>,
    date: Option<String>,
    genre: Option<String>,
    tracks: Vec<Track>,
}
struct Track {
    number: u8,
    title: Option<String>,
    performer: Option<String>,
    index: Option<u64>,
    previous: Option<(u8, u64)>,
}

// Follow the CD reader's FILE WAVE convention for APE and use INDEX 01 as the
// beginning of each track. INDEX 00 does not introduce synthetic silence.
fn parse(text: &str) -> Result<Option<Sheet>, &'static str> {
    let lines = || {
        text.trim_start_matches('\u{feff}')
            .lines()
            .filter_map(split)
    };
    let mut sources = lines()
        .filter_map(|(command, value)| command.eq_ignore_ascii_case("FILE").then_some(value));
    let Some((name, kind)) = sources.next().and_then(file_fields) else {
        return Ok(None);
    };
    // Validate metadata only for the single-source layout this reader owns.
    if sources.next().is_some() || !valid_basename(name, "ape") {
        return Ok(None);
    }
    if !kind.eq_ignore_ascii_case("WAVE") && !kind.eq_ignore_ascii_case("APE") {
        return Err("CUE FILE type does not match APE");
    }
    let mut sheet = Sheet {
        source: name.to_owned(),
        ..Default::default()
    };
    let mut seen_file = false;
    for (command, value) in lines() {
        if command.eq_ignore_ascii_case("REM") {
            if sheet.tracks.is_empty()
                && let Some((key, value)) = split(value)
                && let Some(text) = text_field(value)
            {
                if key.eq_ignore_ascii_case("DATE") {
                    sheet.date = Some(text.to_owned());
                } else if key.eq_ignore_ascii_case("GENRE") {
                    sheet.genre = Some(text.to_owned());
                }
            }
            continue;
        }
        match command.to_ascii_uppercase().as_str() {
            "FILE" => seen_file = true,
            "TRACK" if seen_file => {
                let (number, kind) = split(value).ok_or("invalid CUE TRACK")?;
                let number = number
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=99).contains(n))
                    .ok_or("invalid CUE track number")?;
                if !kind.eq_ignore_ascii_case("AUDIO")
                    || sheet
                        .tracks
                        .last()
                        .is_some_and(|last| last.number >= number)
                {
                    return Err("expected increasing AUDIO tracks in CUE");
                }
                sheet.tracks.push(Track {
                    number,
                    title: None,
                    performer: None,
                    index: None,
                    previous: None,
                });
            }
            "INDEX" if seen_file => {
                let (index, value) = split(value).ok_or("invalid CUE INDEX")?;
                let index = index
                    .parse::<u8>()
                    .ok()
                    .filter(|n| *n <= 99)
                    .ok_or("invalid CUE index number")?;
                let sector = sectors(value).ok_or("invalid CUE timestamp")?;
                let track = sheet.tracks.last_mut().ok_or("CUE INDEX without TRACK")?;
                if track
                    .previous
                    .is_some_and(|(n, at)| n >= index || at > sector)
                {
                    return Err("CUE indexes are out of order");
                }
                track.previous = Some((index, sector));
                if index == 1 {
                    track.index = Some(sector);
                }
            }
            "TITLE" | "PERFORMER" => {
                let value = text_field(value).ok_or("invalid CUE title or performer")?;
                let performer = command.eq_ignore_ascii_case("PERFORMER");
                let field = match (sheet.tracks.last_mut(), performer) {
                    (Some(track), true) => &mut track.performer,
                    (Some(track), false) => &mut track.title,
                    (None, true) => &mut sheet.performer,
                    (None, false) => &mut sheet.title,
                };
                *field = Some(value.to_owned());
            }
            "PREGAP" if sectors(value) == Some(150) && sheet.tracks.len() == 1 => {}
            "PREGAP" | "POSTGAP" if sectors(value) == Some(0) => {}
            "FLAGS"
                if !value.is_empty()
                    && value.split_whitespace().all(|v| {
                        v.eq_ignore_ascii_case("DCP") || v.eq_ignore_ascii_case("SCMS")
                    }) => {}
            "CATALOG" | "ISRC" | "SONGWRITER" | "CDTEXTFILE" => {}
            _ if !seen_file => {}
            _ => return Err("unsupported CUE directive for an APE programme"),
        }
    }
    if sheet.tracks.is_empty() || sheet.tracks.iter().any(|t| t.index.is_none()) {
        return Err("APE CUE requires INDEX 01 for every track");
    }
    Ok(Some(sheet))
}

fn text_field(value: &str) -> Option<&str> {
    let text = if let Some(quoted) = value.strip_prefix('"') {
        quoted.strip_suffix('"')?
    } else {
        value
    };
    (!text.is_empty() && text.chars().count() <= 500 && !text.chars().any(char::is_control))
        .then_some(text)
}

fn split(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    (!line.is_empty()).then(|| match line.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim()),
        None => (line, ""),
    })
}

fn file_fields(value: &str) -> Option<(&str, &str)> {
    if let Some(quoted) = value.strip_prefix('"') {
        let (name, rest) = quoted.split_once('"')?;
        return rest
            .starts_with(char::is_whitespace)
            .then_some((name, rest.trim()));
    }
    split(value)
}

fn sectors(text: &str) -> Option<u64> {
    let [m, s, f] = text.split(':').collect::<Vec<_>>().try_into().ok()?;
    fn part(text: &str) -> Option<u64> {
        (text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    }
    let (m, s, f) = (part(m)?, part(s)?, part(f)?);
    (s < 60 && f < 75).then_some((m * 60 + s) * 75 + f)
}

fn read_sheet(path: &Path, follow_symlinks: bool) -> Result<Option<Sheet>, TagError> {
    let inspect = || {
        if follow_symlinks {
            fs::metadata(path)
        } else {
            fs::symlink_metadata(path)
        }
    };
    let before = inspect()?;
    if !before.is_file() || before.len() > MAX_SHEET {
        return Err(TagError::Malformed("CUE must be a small regular file"));
    }
    let changed = || io::Error::new(io::ErrorKind::Interrupted, "CUE changed while it was read");
    let input = crate::tags::bytes::open_regular(path)?;
    let opened = input.metadata()?;
    if !crate::scan::same_file_snapshot(&before, &opened) {
        return Err(changed().into());
    }
    let mut text = String::new();
    let read = (&input).take(before.len() + 1).read_to_string(&mut text);
    let finished = input.metadata()?;
    let after = inspect()?;
    if !crate::scan::same_file_snapshot(&opened, &finished)
        || !after.is_file()
        || !crate::scan::same_file_snapshot(&opened, &after)
        || (read.is_ok() && text.len() as u64 != before.len())
    {
        return Err(changed().into());
    }
    read?;
    parse(&text).map_err(TagError::Malformed)
}

impl Sheet {
    fn ranges(&self, name: &str, total_frames: u64) -> Result<Vec<Range>, &'static str> {
        let total = total_frames / FRAMES_PER_SECTOR;
        self.tracks
            .iter()
            .enumerate()
            .map(|(index, track)| {
                let start = track.index.ok_or("CUE track has no INDEX 01")?;
                let end = self
                    .tracks
                    .get(index + 1)
                    .and_then(|next| next.index)
                    .unwrap_or(total);
                if start >= end || end > total || track.previous.is_some_and(|(_, at)| at >= end) {
                    return Err("CUE tracks overlap or exceed the APE source");
                }
                Ok(Range {
                    sheet: name.to_owned(),
                    number: track.number,
                    start: start * FRAMES_PER_SECTOR,
                    end: end * FRAMES_PER_SECTOR,
                })
            })
            .collect()
    }
}

fn decoder(input: File) -> Result<(ApePcm16Decoder, u64), String> {
    let decoder = ApePcm16Decoder::open(input).map_err(|e| e.to_string())?;
    let info = decoder.info();
    let Some(frames) = info.frames.filter(|frames| {
        *frames <= FRAMES_PER_SECTOR * MAX_SECTORS && frames.is_multiple_of(FRAMES_PER_SECTOR)
    }) else {
        return Err("CUE requires an APE source with an exact CD-sector length".into());
    };
    if info.channels != 2 || info.sample_rate != 44_100 {
        return Err("CUE requires stereo APE at 44.1 kHz".into());
    }
    Ok((decoder, frames))
}

fn metadata(
    path: &Path,
    sheet: Sheet,
    file: &ScannedFile,
    fraction: Option<u32>,
) -> Result<Metadata, TagError> {
    let source_path = Path::new(&file.path);
    let source = crate::tags::bytes::open_regular(source_path)?;
    let physical = source.metadata()?;
    let changed = || io::Error::new(io::ErrorKind::Interrupted, "APE changed during scan");
    if physical.len() != file.size
        || crate::clock::mtime_seconds(&physical) != file.mtime
        || (fraction.is_some() && crate::scan::cache_modification_fraction(&physical) != fraction)
    {
        return Err(changed().into());
    }
    let decoded = decoder(source);
    let after = fs::metadata(source_path)?;
    if !crate::scan::same_file_snapshot(&physical, &after) {
        return Err(changed().into());
    }
    let (_, total) = decoded.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(TagError::Malformed("invalid CUE name"))?;
    let ranges = sheet.ranges(name, total).map_err(TagError::Malformed)?;
    let album = sheet.title.as_deref().or_else(|| file.tags.first("album"));
    let mut inherited_artists = Vec::new();
    if sheet.performer.is_none() {
        use crate::model::builder::credited;
        inherited_artists = credited(&file.tags.fields, "albumartists", "albumartist");
        if inherited_artists.is_empty() {
            inherited_artists = credited(&file.tags.fields, "artists", "artist");
        }
    }
    let album_artist = sheet
        .performer
        .as_deref()
        .or_else(|| inherited_artists.first().map(String::as_str));
    let mut entries = Vec::with_capacity(ranges.len());
    for (range, track) in ranges.into_iter().zip(sheet.tracks) {
        let mut tags = RawTags {
            properties: file.tags.properties.clone(),
            has_embedded_art: file.tags.has_embedded_art,
            ..Default::default()
        };
        tags.properties.duration_ms = Some(range.duration_ms());
        for key in [
            "date",
            "year",
            "genre",
            "discnumber",
            "label",
            "musicbrainz_labelid",
            "musicbrainz_albumid",
            "musicbrainz_releasegroupid",
        ] {
            if let Some(value) = file.tags.fields.get(key) {
                tags.fields.insert(key.to_owned(), value.clone());
            }
        }
        // An inherited DATE still follows the APE's original-date priority.
        // A date written on the sheet takes precedence over both source tags.
        if sheet.date.is_none()
            && let Some(value) = file.tags.fields.get("originaldate")
        {
            tags.fields.insert("originaldate".to_owned(), value.clone());
        }
        for (key, value) in [
            ("album", album),
            ("albumartist", album_artist),
            ("artist", track.performer.as_deref().or(album_artist)),
            ("date", sheet.date.as_deref()),
            ("genre", sheet.genre.as_deref()),
        ] {
            if let Some(value) = value {
                tags.fields.insert(key.to_owned(), vec![value.to_owned()]);
            }
        }
        if inherited_artists.len() > 1 {
            tags.fields
                .insert("albumartists".into(), inherited_artists.clone());
            if track.performer.is_none() {
                tags.fields
                    .insert("artists".into(), inherited_artists.clone());
            }
        }
        if let Some(title) = track.title {
            tags.insert("title", title);
        }
        tags.fields
            .insert("tracknumber".to_owned(), vec![track.number.to_string()]);
        entries.push(Entry {
            path: coordinate(track.number),
            size: file.size,
            tags,
            cue: Some(range),
            chapter: None,
        });
    }
    Ok(Metadata {
        filesystem: FORMAT.to_owned(),
        entries,
    })
}

pub(crate) fn attach<'a>(
    files: &mut [ScannedFile],
    sheets: &[PathBuf],
    failures: &mut Vec<(String, String)>,
    fractions: &BTreeMap<String, u32>,
    follow_symlinks: bool,
    previous: impl Fn(&ScannedFile) -> Option<&'a Metadata>,
    unavailable: impl FnMut(&Path) -> bool,
) {
    attach_with_reader(
        files,
        sheets,
        failures,
        fractions,
        previous,
        unavailable,
        |path| read_sheet(path, follow_symlinks),
    );
}

fn temporarily_unavailable(error: &TagError) -> bool {
    matches!(error, TagError::Io(error)
        if !matches!(error.kind(), io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput))
}

fn attach_with_reader<'a>(
    files: &mut [ScannedFile],
    sheets: &[PathBuf],
    failures: &mut Vec<(String, String)>,
    fractions: &BTreeMap<String, u32>,
    previous: impl Fn(&ScannedFile) -> Option<&'a Metadata>,
    mut unavailable: impl FnMut(&Path) -> bool,
    mut read: impl FnMut(&Path) -> Result<Option<Sheet>, TagError>,
) {
    let observed: HashSet<_> = sheets.iter().map(PathBuf::as_path).collect();
    let mut eligible = HashMap::new();
    for (index, file) in files.iter_mut().enumerate() {
        if file
            .tags
            .data_image
            .as_ref()
            .is_some_and(|image| image.filesystem == FORMAT)
        {
            file.tags.data_image = None;
        }
        if file.tags.properties.codec == "ape" {
            eligible.insert(PathBuf::from(&file.path), index);
        }
    }
    let eligible_folders: HashSet<_> = eligible.keys().filter_map(|file| file.parent()).collect();
    let mut selected = HashMap::<PathBuf, (PathBuf, Sheet)>::new();
    let mut ambiguous = HashSet::new();
    let mut unreadable = HashSet::new();
    for path in sheets {
        let Some(folder) = path
            .parent()
            .filter(|folder| eligible_folders.contains(folder))
        else {
            continue;
        };
        match read(path) {
            Ok(Some(sheet)) => {
                let source = folder.join(&sheet.source);
                if !eligible.contains_key(&source) {
                    continue;
                }
                if selected
                    .insert(source.clone(), (path.clone(), sheet))
                    .is_some()
                {
                    ambiguous.insert(source);
                }
            }
            Ok(_) => {}
            Err(error) => {
                if temporarily_unavailable(&error) {
                    unreadable.insert(path.as_path());
                }
                failures.push((path.to_string_lossy().into_owned(), error.to_string()));
            }
        }
    }
    for (source, index) in eligible {
        if ambiguous.contains(&source) {
            failures.push((
                source.to_string_lossy().into_owned(),
                "multiple CUE sheets describe this APE source".into(),
            ));
            continue;
        }
        let file = &mut files[index];
        let prior = previous(file)
            .filter(|image| image.filesystem == FORMAT)
            .and_then(|image| {
                let range = image.entries.first()?.cue.as_ref()?;
                Some((image, range.sheet.as_str()))
            });
        if let Some((path, sheet)) = selected.remove(&source) {
            match metadata(&path, sheet, file, fractions.get(&file.path).copied()) {
                Ok(image) => file.tags.data_image = Some(image),
                Err(error) => {
                    if temporarily_unavailable(&error)
                        && let Some((image, name)) = prior
                        && path.file_name().is_some_and(|sheet| sheet == name)
                    {
                        file.tags.data_image = Some(image.clone());
                    }
                    failures.push((path.to_string_lossy().into_owned(), error.to_string()));
                }
            }
        } else if let Some((image, name)) = prior {
            let sheet = source.with_file_name(name);
            // A sheet that failed before discovery may be absent from `sheets`.
            // A discovered sheet that was parsed and rejected stays rejected.
            if unreadable.contains(sheet.as_path())
                || (!observed.contains(sheet.as_path()) && unavailable(&sheet))
            {
                file.tags.data_image = Some(image.clone());
            }
        }
    }
}

/// A progressive source visit with a clip-relative clock and exact end frame.
pub(crate) struct Playback {
    decoder: ApePcm16Decoder,
    range: Range,
    position: u64,
}

impl Playback {
    pub(crate) fn open(path: &Path, member: &Entry, range: Range) -> Result<Self, String> {
        let decoder = Self::open_checked_decoder(path, member, &range)?;
        let mut playback = Self {
            decoder,
            range,
            position: 0,
        };
        playback.seek(0)?;
        Ok(playback)
    }

    pub(crate) fn open_checked_decoder(
        path: &Path,
        member: &Entry,
        range: &Range,
    ) -> Result<ApePcm16Decoder, String> {
        if !range.valid(&member.path) {
            return Err("invalid CUE selection".into());
        }
        let cue = path.with_file_name(&range.sheet);
        // The catalogue can select a linked sheet during an explicit follow-links scan.
        // Rechecking it still requires the retained APE basename and exact bounds.
        let sheet = read_sheet(&cue, true)
            .map_err(|error| error.to_string())?
            .ok_or("missing APE CUE selection")?;
        if path.file_name().and_then(|name| name.to_str()) != Some(sheet.source.as_str()) {
            return Err("CUE audio source changed; scan again".into());
        }
        let file = crate::tags::bytes::open_regular(path).map_err(|error| error.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() != member.size {
            return Err("APE file changed; scan again".into());
        }
        let (decoder, frames) = decoder(file)?;
        if !sheet.ranges(&range.sheet, frames)?.contains(range) {
            return Err("CUE track boundaries changed; scan again".into());
        }
        Ok(decoder)
    }

    pub(crate) fn seek(&mut self, relative: u64) -> Result<u64, String> {
        self.position = self.range.start + relative.min(self.range.end - self.range.start);
        self.decoder
            .seek(self.position)
            .map_err(|e| e.to_string())?;
        Ok(self.position - self.range.start)
    }

    pub(crate) fn next_chunk(&mut self) -> Result<Option<Vec<f64>>, String> {
        if self.position == self.range.end {
            return Ok(None);
        }
        let bytes = self
            .decoder
            .next_chunk()
            .map_err(|e| e.to_string())?
            .ok_or("APE ended before the CUE track boundary")?;
        let frame_bytes = bytes.as_chunks::<4>();
        if !frame_bytes.1.is_empty() || frame_bytes.0.is_empty() {
            return Err("incomplete APE PCM frames".into());
        }
        let available = frame_bytes
            .0
            .len()
            .min((self.range.end - self.position) as usize);
        self.position += available as u64;
        let pcm = frame_bytes.0[..available]
            .iter()
            .flat_map(|frame| {
                let left = i16::from_le_bytes([frame[0], frame[1]]);
                let right = i16::from_le_bytes([frame[2], frame[3]]);
                [f64::from(left) / 32768.0, f64::from(right) / 32768.0]
            })
            .collect();
        Ok(Some(pcm))
    }
}

#[cfg(test)]
#[path = "cue_tests.rs"]
mod tests;
