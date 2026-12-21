//! Complete local lyrics reads for clients that cannot accept a truncated result.

use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::{borrow::Cow, fmt};

use super::{Lyrics, Source, parse_complete};

#[path = "lyrics_timing.rs"]
mod timing;
pub use timing::TimingCache;

const MAX_INPUT_BYTES: u64 = super::MAX_INPUT_BYTES as u64;
const MAX_TEXT_BYTES: usize = super::MAX_TEXT_BYTES;

/// Current catalog evidence for the audio to which lyrics belong.
///
/// Paths come from the catalog, never from an HTTP caller. A sidecar must have
/// the audio file's basename and parent, with a case-insensitive `.lrc` suffix.
/// Precise modification time is required: callers must rescan legacy catalogs
/// before publishing lyrics associated with an unverified audio identity.
pub struct CurrentTrack<'a> {
    /// Catalogued audio path.
    pub path: &'a Path,
    /// Catalogued audio byte length.
    pub size: u64,
    /// Catalogued modification time in whole seconds.
    pub mtime: u64,
    /// Nanosecond fraction of the catalogued modification time.
    pub mtime_subseconds: u32,
    /// First lyrics tag, when present; nonempty tag lyrics precede a sidecar.
    pub tag: Option<&'a str>,
    /// Catalogued lyrics sidecar, when present.
    pub sidecar: Option<&'a Path>,
}

/// Why a complete, current lyrics answer cannot be supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// The catalogued audio is missing or cannot be opened.
    SourceUnavailable,
    /// Audio identity changed, its precise timestamp is unavailable, or its
    /// path is a link or non-regular file.
    SourceChanged,
    /// The catalogued sidecar is missing or cannot be opened.
    SidecarUnavailable,
    /// Sidecar identity, type or confinement cannot be confirmed.
    SidecarChanged,
    /// Input exceeds 256 KiB or complete decoded/expanded text exceeds 1 MiB.
    TooLarge,
    /// The complete sidecar could not be read.
    ReadFailed,
    /// Local audio tags could not be read for an uncatalogued track.
    TagsUnavailable,
}

impl fmt::Display for ReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SourceUnavailable => "the catalogued audio source is unavailable",
            Self::SourceChanged => "the catalogued audio source changed; rescan it",
            Self::SidecarUnavailable => "the catalogued lyrics sidecar is unavailable",
            Self::SidecarChanged => "the lyrics sidecar changed or is not a regular adjacent file",
            Self::TooLarge => "complete lyrics exceed the supported text size",
            Self::ReadFailed => "the complete lyrics sidecar could not be read",
            Self::TagsUnavailable => "audio tags could not be read to select local lyrics",
        })
    }
}

impl std::error::Error for ReadError {}

fn regular(metadata: &Metadata) -> bool {
    metadata.is_file() && !metadata.file_type().is_symlink()
}

fn same_file(left: &Metadata, right: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        // Stable descriptor IDs are not available through the supported
        // Windows standard-library API. Retain precise metadata checks.
        left.len() == right.len()
            && matches!((left.modified(), right.modified()), (Ok(left), Ok(right)) if left == right)
    }
}

fn unchanged(before: &Metadata, after: &Metadata) -> bool {
    regular(after)
        && same_file(before, after)
        && before.len() == after.len()
        && matches!((before.modified(), after.modified()), (Ok(before), Ok(after)) if before == after)
}

fn audio_matches(source: &CurrentTrack<'_>, metadata: &Metadata) -> bool {
    regular(metadata)
        && metadata.len() == source.size
        && modification(metadata).is_some_and(|modified| {
            modified.as_secs() == source.mtime && modified.subsec_nanos() == source.mtime_subseconds
        })
}

fn modification(metadata: &Metadata) -> Option<std::time::Duration> {
    // Unknown and pre-epoch dates cannot become a valid zero file identity.
    metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
}

fn open_audio(source: &CurrentTrack<'_>) -> Result<(File, Metadata), ReadError> {
    if !source.path.is_absolute()
        || source
            .path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(ReadError::SourceChanged);
    }
    let before = fs::symlink_metadata(source.path).map_err(|_| ReadError::SourceUnavailable)?;
    if !audio_matches(source, &before) {
        return Err(ReadError::SourceChanged);
    }
    let file = File::open(source.path).map_err(|_| ReadError::SourceUnavailable)?;
    let opened = file.metadata().map_err(|_| ReadError::SourceUnavailable)?;
    if !audio_matches(source, &opened) || !unchanged(&before, &opened) {
        return Err(ReadError::SourceChanged);
    }
    Ok((file, opened))
}

fn adjacent_name(audio: &Path, sidecar: &Path) -> bool {
    audio.is_absolute()
        && sidecar.is_absolute()
        && audio.parent() == sidecar.parent()
        && audio.file_stem() == sidecar.file_stem()
        && sidecar
            .extension()
            .and_then(|suffix| suffix.to_str())
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(super::EXTENSION))
        && ![audio, sidecar].iter().any(|path| {
            path.components()
                .any(|part| matches!(part, Component::ParentDir))
        })
}

fn confined(audio: &Path, sidecar: &Path) -> Result<(), ReadError> {
    if !adjacent_name(audio, sidecar) {
        return Err(ReadError::SidecarChanged);
    }
    let folder = audio.parent().ok_or(ReadError::SidecarChanged)?;
    let folder_metadata = fs::symlink_metadata(folder).map_err(|_| ReadError::SidecarChanged)?;
    if !folder_metadata.is_dir() || folder_metadata.file_type().is_symlink() {
        return Err(ReadError::SidecarChanged);
    }
    let folder = fs::canonicalize(folder).map_err(|_| ReadError::SidecarChanged)?;
    let audio = fs::canonicalize(audio).map_err(|_| ReadError::SourceChanged)?;
    let sidecar = fs::canonicalize(sidecar).map_err(|_| ReadError::SidecarUnavailable)?;
    if audio.parent() != Some(folder.as_path()) || sidecar.parent() != Some(folder.as_path()) {
        return Err(ReadError::SidecarChanged);
    }
    Ok(())
}

/// Lightweight presence hint for catalog presentation, without opening audio or sidecar text.
///
/// Bounded cached tag words or a nonempty regular adjacent LRC are sufficient.
/// Sidecar content and current audio identity are validated only by `read_current`;
/// a hint may become stale or refer to metadata-only text. No acquisition is performed.
/// A catalogued regular sidecar takes precedence over newly discovered spellings.
pub fn has_source(path: &Path, tag: Option<&str>, sidecar: Option<&Path>) -> bool {
    if tag.is_some_and(|text| {
        text.len() as u64 <= MAX_INPUT_BYTES
            && super::from_tag(&path.to_string_lossy(), text).is_some()
    }) {
        return true;
    }
    let Ok(Some(sidecar)) = preferred_sidecar(path, sidecar) else {
        return false;
    };
    fs::symlink_metadata(&sidecar).is_ok_and(|metadata| {
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() > 0
            && metadata.len() <= MAX_INPUT_BYTES
            && confined(path, &sidecar).is_ok()
    })
}

fn complete(origin: &Path, text: &str, source: Source) -> Result<Option<Lyrics>, ReadError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(ReadError::TooLarge);
    }
    let lines = parse_complete(text, MAX_TEXT_BYTES).map_err(|_| ReadError::TooLarge)?;
    Ok((!lines.is_empty()).then(|| Lyrics {
        source,
        origin: origin.to_string_lossy().into_owned(),
        lines,
    }))
}

fn tag_lyrics(path: &Path, tag: Option<&str>) -> Result<Option<Lyrics>, ReadError> {
    match tag {
        Some(text) if text.len() as u64 > MAX_INPUT_BYTES => Err(ReadError::TooLarge),
        Some(text) => complete(path, text, Source::Tag),
        None => Ok(None),
    }
}

fn read_sidecar(audio: &Path, path: &Path) -> Result<Option<Lyrics>, ReadError> {
    confined(audio, path)?;
    let before = fs::symlink_metadata(path).map_err(|_| ReadError::SidecarUnavailable)?;
    if !regular(&before) {
        return Err(ReadError::SidecarChanged);
    }
    if before.len() > MAX_INPUT_BYTES {
        return Err(ReadError::TooLarge);
    }
    let mut file = File::open(path).map_err(|_| ReadError::SidecarUnavailable)?;
    let opened = file.metadata().map_err(|_| ReadError::SidecarUnavailable)?;
    if !unchanged(&before, &opened) {
        return Err(ReadError::SidecarChanged);
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReadError::ReadFailed)?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(ReadError::TooLarge);
    }
    let lyrics = complete(path, &String::from_utf8_lossy(&bytes), Source::Sidecar)?;
    if bytes.len() as u64 != opened.len()
        || !unchanged(
            &opened,
            &file.metadata().map_err(|_| ReadError::SidecarChanged)?,
        )
        || !unchanged(
            &opened,
            &fs::symlink_metadata(path).map_err(|_| ReadError::SidecarChanged)?,
        )
    {
        return Err(ReadError::SidecarChanged);
    }
    confined(audio, path)?;
    Ok(lyrics)
}

/// Read a complete local lyrics answer after confirming its current audio identity.
///
/// Tag lyrics take precedence; an empty tag falls back to the catalogued `.lrc`.
/// With neither source, the answer is `Ok(None)`. Empty/metadata-only lyrics
/// also return `None`. This function never fetches or writes anything.
///
/// Input text is limited to 256 KiB, complete decoded/expanded text to 1 MiB.
/// Unlike [`super::read`], excessive input and timestamp expansion are explicit
/// errors rather than a prefix or an unsynchronized fallback. Invalid UTF-8 is
/// replaced consistently with the ordinary sidecar reader. Audio and sidecar
/// descriptors, paths and precise timestamps are checked before publication;
/// this detects ordinary replacement races but cannot eliminate every concurrent
/// ancestor-directory change through pathname-based standard-library APIs.
pub fn read_current(source: CurrentTrack<'_>) -> Result<Option<Lyrics>, ReadError> {
    read_catalogued(source, false)
}

/// Read verified catalogue lyrics for a whole file, also checking adjacent LRC spellings.
///
/// Without usable tag lyrics, this can discover an adjacent LRC when the
/// catalogue has no sidecar or its remembered path no longer names a regular file.
/// Selected programmes inside a file must use [`read_current`] instead.
pub fn read_current_with_adjacent(source: CurrentTrack<'_>) -> Result<Option<Lyrics>, ReadError> {
    read_catalogued(source, true)
}

fn read_catalogued(
    source: CurrentTrack<'_>,
    discover_adjacent: bool,
) -> Result<Option<Lyrics>, ReadError> {
    let (audio, opened) = open_audio(&source)?;
    let lyrics = tag_lyrics(source.path, source.tag)?;
    let lyrics = if lyrics.is_some() {
        lyrics
    } else {
        let sidecar = if discover_adjacent {
            preferred_sidecar(source.path, source.sidecar)?
        } else {
            source.sidecar.map(Cow::Borrowed)
        };
        sidecar
            .as_deref()
            .map(|path| read_sidecar(source.path, path))
            .transpose()?
            .flatten()
    };
    if !audio_matches(
        &source,
        &audio.metadata().map_err(|_| ReadError::SourceChanged)?,
    ) || !unchanged(
        &opened,
        &fs::symlink_metadata(source.path).map_err(|_| ReadError::SourceChanged)?,
    ) {
        return Err(ReadError::SourceChanged);
    }
    Ok(lyrics)
}

fn sidecar_missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Select a catalogued regular sidecar or discover an adjacent replacement.
/// If no replacement exists, retain the remembered path for read diagnostics.
pub fn preferred_sidecar<'a>(
    audio: &Path,
    catalogued: Option<&'a Path>,
) -> Result<Option<Cow<'a, Path>>, ReadError> {
    if let Some(path) = catalogued
        && (!adjacent_name(audio, path)
            || fs::symlink_metadata(path).map_or_else(
                |error| error.kind() != io::ErrorKind::NotFound,
                |metadata| regular(&metadata),
            ))
    {
        return Ok(Some(Cow::Borrowed(path)));
    }
    Ok(find_local_sidecar(audio)?
        .map(Cow::Owned)
        .or(catalogued.map(Cow::Borrowed)))
}

/// Find the preferred adjacent LRC spelling. Complete readers revalidate the candidate.
pub fn find_local_sidecar(audio: &Path) -> Result<Option<PathBuf>, ReadError> {
    // Probe only names an LRC could have, even in a very large album directory.
    // Keep lowercase priority and use the scanner's path order for other cases.
    let mut occupied_lowercase = None;
    for extension in [
        super::EXTENSION,
        "LRC",
        "LRc",
        "LrC",
        "Lrc",
        "lRC",
        "lRc",
        "lrC",
    ] {
        let path = audio.with_extension(extension);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if regular(&metadata) => return Ok(Some(path)),
            // Preserve a blocker for diagnostics and no-replace writers when
            // no readable spelling exists, without hiding a regular alternate.
            Ok(_) if extension == super::EXTENSION => occupied_lowercase = Some(path),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(ReadError::SidecarUnavailable),
        }
    }
    Ok(occupied_lowercase)
}

/// Read complete lyrics for a local audio path without catalog evidence.
///
/// Existing tag parsers read the audio once; its descriptor and precise identity
/// are checked before and after that read. A nonempty lyrics tag wins over the
/// adjacent `.lrc` sidecar. The lowercase suffix takes precedence over other
/// extension spellings. This operation never scans, fetches or writes. For a
/// catalogued track, prefer [`read_current`] so stale stored tags cannot be
/// published against an audio file that changed since its scan.
pub fn read_local(path: &Path) -> Result<Option<Lyrics>, ReadError> {
    let before = fs::symlink_metadata(path).map_err(|_| ReadError::SourceUnavailable)?;
    if !regular(&before) {
        return Err(ReadError::SourceChanged);
    }
    let modified = modification(&before).ok_or(ReadError::SourceChanged)?;
    let absolute = fs::canonicalize(path).map_err(|_| ReadError::SourceUnavailable)?;
    let source = CurrentTrack {
        path: &absolute,
        size: before.len(),
        mtime: modified.as_secs(),
        mtime_subseconds: modified.subsec_nanos(),
        tag: None,
        sidecar: None,
    };
    let (audio, opened) = open_audio(&source)?;
    if !unchanged(&before, &opened) {
        return Err(ReadError::SourceChanged);
    }
    let tags = crate::tags::read(&absolute).map_err(|_| ReadError::TagsUnavailable)?;
    if !unchanged(
        &opened,
        &audio.metadata().map_err(|_| ReadError::SourceChanged)?,
    ) || !unchanged(
        &opened,
        &fs::symlink_metadata(path).map_err(|_| ReadError::SourceChanged)?,
    ) {
        return Err(ReadError::SourceChanged);
    }
    let lyrics = match tag_lyrics(&absolute, tags.first("lyrics"))? {
        Some(lyrics) => Some(lyrics),
        None => match find_local_sidecar(&absolute)? {
            Some(sidecar) => read_sidecar(&absolute, &sidecar)?,
            None => None,
        },
    };
    if !unchanged(
        &opened,
        &audio.metadata().map_err(|_| ReadError::SourceChanged)?,
    ) || !unchanged(
        &opened,
        &fs::symlink_metadata(path).map_err(|_| ReadError::SourceChanged)?,
    ) {
        return Err(ReadError::SourceChanged);
    }
    Ok(lyrics)
}

#[cfg(test)]
#[path = "lyrics_source_tests.rs"]
mod tests;
