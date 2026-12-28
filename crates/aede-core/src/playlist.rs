//! M3U playlists: the one place that knows how to write one.
//!
//! Two callers with two purposes. `--m3u` hands whatever is on screen to a
//! player, so it writes **absolute** paths to a file that may end up anywhere.
//! `aede playlist` writes into the album folder itself, so it writes
//! **relative** ones: a playlist beside its music travels with it, survives the
//! folder being moved or copied to a card, and is the same file on another
//! machine. One renderer for both, because two would agree about `#EXTINF`
//! today and disagree about it in six months.

/// Bounded, read-only discovery of playlist files under watched roots.
pub mod files;
/// Shared catalog-derived folder destinations and rendering.
pub mod folders;
/// Explicit catalog-only resolution of existing M3U entries.
pub mod selection;

use std::path::{Component, Path};

use crate::model::{Catalog, EntityKind, Id};

/// Read local playlist text, refusing input larger than 16 MiB.
///
/// Shared by direct CLI playback and companion remapping during copying.
/// The descriptor and pathname must still describe the inspected regular file
/// after the bounded read. UTF-8 bytes, the initial BOM and line endings are
/// preserved. Entries are never opened here.
pub fn read_text(path: &Path) -> Result<String, String> {
    read_text_with_open(path, |path| std::fs::File::open(path))
}

fn read_text_with_open(
    path: &Path,
    open: impl FnOnce(&Path) -> std::io::Result<std::fs::File>,
) -> Result<String, String> {
    use std::io::Read;
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    let failure = |error| format!("{}: {error}", path.display());
    let changed = || format!("{}: playlist changed while reading; retry", path.display());
    let before = std::fs::metadata(path).map_err(failure)?;
    if !before.is_file() {
        return Err(format!(
            "{}: playlist must be a regular file",
            path.display()
        ));
    }
    if before.len() > MAX_BYTES {
        return Err(format!(
            "{}: playlist exceeds the 16 MiB input limit",
            path.display()
        ));
    }
    let file = open(path).map_err(failure)?;
    let opened = file.metadata().map_err(failure)?;
    if !opened.is_file() || !crate::scan::same_file_snapshot(&before, &opened) {
        return Err(changed());
    }
    let mut contents = String::new();
    (&file)
        .take(opened.len() + 1)
        .read_to_string(&mut contents)
        .map_err(|error| format!("{}: cannot read playlist as UTF-8: {error}", path.display()))?;
    let finished = file.metadata().map_err(failure)?;
    let current = std::fs::metadata(path).map_err(failure)?;
    if contents.len() as u64 != opened.len()
        || !current.is_file()
        || !crate::scan::same_file_snapshot(&opened, &finished)
        || !crate::scan::same_file_snapshot(&opened, &current)
    {
        return Err(changed());
    }
    Ok(contents)
}

/// M3U entries with their zero-based source line numbers, without trimming paths.
///
/// Skip one initial encoding BOM, blank lines and first-column comments.
/// Any following BOM character belongs to the first entry's filename.
/// Leading whitespace can name a different file, including one beginning with
/// whitespace followed by `#`; readers must not reinterpret it as formatting.
/// This only separates lines: callers retain their path and URL admission rules.
pub fn entry_lines(content: &str) -> impl Iterator<Item = (usize, &str)> {
    content
        .strip_prefix('\u{feff}')
        .unwrap_or(content)
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'))
}

/// Interpret an entry as a native local path without opening it.
/// A literal name starting like a foreign Windows root or `file:` needs an
/// explicit relative prefix. URL-like entries and unsupported controls are refused.
pub fn local_entry_path(entry: &str) -> Option<&Path> {
    let path = Path::new(entry);
    // On Windows a drive without a root replaces the playlist directory on
    // join and resolves against that drive's process working directory.
    let drive_relative =
        !path.is_absolute() && matches!(path.components().next(), Some(Component::Prefix(_)));
    if looks_like_url(entry)
        || file_scheme_tail(entry).is_some()
        || entry.contains(unsupported_control)
        || (windows_absolute(entry) && !path.is_absolute())
        || drive_relative
    {
        return None;
    }
    Some(path)
}

/// A URL scheme must start the entry. Native drive spelling takes precedence.
pub(crate) fn looks_like_url(entry: &str) -> bool {
    let Some((scheme, _)) = entry.split_once("://") else {
        return false;
    };
    let mut scheme = scheme.bytes();
    !windows_absolute(entry)
        && scheme.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && scheme.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

pub(crate) fn file_scheme_tail(entry: &str) -> Option<&str> {
    let (scheme, tail) = entry.split_at_checked("file:".len())?;
    scheme.eq_ignore_ascii_case("file:").then_some(tail)
}

/// Which of the two M3U dialects to write.
#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    /// `#EXTM3U` with an `#EXTINF` line per track: duration and title, which
    /// is what lets a player show a name rather than a file name.
    Extended,
    /// Paths and nothing else. Older hardware players — car head units, some
    /// DAPs — stop at the first `#` they do not understand.
    Simple,
}

/// Renders a playlist.
///
/// `base` is the folder the file will be written into: paths under it are
/// written relative to it, anything else absolute. A playlist that silently
/// dropped the tracks it could not make relative would be worse than one that
/// names them the long way.
///
/// Paths containing unsupported control characters are omitted. Use
/// [`try_render`] to refuse such a selection instead of producing a partial list.
pub fn render(catalog: &Catalog, tracks: &[Id], base: Option<&Path>, style: Style) -> String {
    render_with_paths(catalog, tracks, style, |id| {
        catalog
            .track(id)
            .filter(|track| track.sacd.is_none() && track.image_member.is_none())
            .and_then(|track| catalog.file(track.file_id))
            .map(|file| relative_to(&file.path, base))
    })
}

/// Renders a complete selection, refusing missing tracks and paths M3U cannot represent.
///
/// Literal tabs are supported. Other controls could create another entry or
/// prevent the playlist from being reopened.
pub fn try_render(
    catalog: &Catalog,
    tracks: &[Id],
    base: Option<&Path>,
    style: Style,
) -> Result<String, String> {
    for &id in tracks {
        let track = catalog
            .track(id)
            .ok_or_else(|| format!("missing M3U track {id}"))?;
        if track.sacd.is_some() || track.image_member.is_some() {
            return Err(
                "M3U cannot represent a selected image track; use a catalogue collection".into(),
            );
        }
        let file = catalog
            .file(track.file_id)
            .ok_or_else(|| format!("missing M3U source for track {id}"))?;
        if relative_to(&file.path, base).contains(unsupported_control) {
            return Err(format!(
                "{:?}: M3U cannot represent a path containing an unsupported control character",
                file.path
            ));
        }
    }
    Ok(render(catalog, tracks, base, style))
}

/// Renders the same metadata with caller-supplied paths. Missing mappings are
/// omitted before their EXTINF is written, as are paths with unsupported
/// controls. Unsupported controls in metadata become spaces.
pub(crate) fn render_with_paths(
    catalog: &Catalog,
    tracks: &[Id],
    style: Style,
    path: impl Fn(Id) -> Option<String>,
) -> String {
    let mut out = String::new();
    if style == Style::Extended {
        out.push_str("#EXTM3U\n");
    }
    for &id in tracks {
        let Some(track) = catalog.track(id) else {
            continue;
        };
        let Some(path) = path(id) else {
            continue;
        };
        if path.contains(unsupported_control) {
            continue;
        }
        if style == Style::Extended {
            let artist = catalog
                .credits_on(EntityKind::Track, id)
                .into_iter()
                .find(|(_, role)| *role == "main")
                .map(|(a, _)| a.name.clone())
                .unwrap_or_default();
            // Seconds, rounded, and -1 when unknown: that is what the format
            // says, and a player reading 0 would show a track of no length.
            let seconds = match track.duration_ms {
                Some(ms) => (ms / 1000 + u64::from(ms % 1000 >= 500)) as i64,
                None => -1,
            };
            let title = track.title.replace(unsupported_control, " ");
            let artist = artist.replace(unsupported_control, " ");
            match artist.is_empty() {
                true => out.push_str(&format!("#EXTINF:{seconds},{title}\n")),
                false => out.push_str(&format!("#EXTINF:{seconds},{artist} - {title}\n")),
            }
        }
        push_path(&mut out, &path);
    }
    out
}

pub(crate) fn unsupported_control(ch: char) -> bool {
    ch.is_control() && ch != '\t'
}

/// Writes a path without exposing its first character to M3U line formatting.
pub(crate) fn push_path(out: &mut String, path: &str) {
    // An explicit relative prefix preserves literal initial characters that
    // readers otherwise trim or interpret as a BOM, comment or file URI.
    if path.starts_with('#')
        || path.starts_with('\u{feff}')
        || path.starts_with(char::is_whitespace)
        || file_scheme_tail(path).is_some()
    {
        out.push_str("./");
    }
    out.push_str(path);
    out.push('\n');
}

/// The path as the playlist should carry it.
fn relative_to(path: &str, base: Option<&Path>) -> String {
    let Some(base) = base.and_then(|b| b.to_str()) else {
        return path.to_string();
    };
    crate::text::relative_under(path, base)
        .filter(|relative| !relative.is_empty())
        .map(relative_entry)
        .unwrap_or_else(|| path.to_string())
}

/// Recognize a Windows absolute spelling independently of the current host.
pub(crate) fn windows_absolute(path: &str) -> bool {
    path.starts_with("\\\\")
        || matches!(
            path.as_bytes(),
            [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()
        )
}

/// Absolute M3U entries may name native or foreign source paths.
pub(crate) fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || windows_absolute(path)
}

/// Protect a known-relative native name from being read as a Windows path prefix.
/// Absolute exports never enter this boundary and keep their original spelling.
pub(crate) fn relative_entry(path: String) -> String {
    if path.starts_with('\\')
        || matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
    {
        format!("./{path}")
    } else {
        path
    }
}

/// The name of the playlist a folder should hold: the folder's own name.
///
/// Not the album title, which is tempting and wrong twice over: two folders can
/// hold the same title (a rip and a remaster), and a title carries `/` and `:`
/// on records that were named by people rather than by filesystems. The folder
/// name is unique where the file goes, is already legal there, and is what the
/// user recognises in a player's list.
pub fn file_name(folder: &Path) -> String {
    let stem = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("playlist");
    crate::copy::names::shorten(&format!("{stem}.m3u"))
}

/// `true` when the file already holds exactly this, byte for byte.
///
/// Content rather than a modification date, because a playlist is derived from
/// the *set* of tracks and not from their bytes: adding a track to an album
/// changes what the playlist should say without touching any file the playlist
/// already names. Comparing the text answers both questions at once, and
/// leaves the file's date alone when nothing changed — which matters to
/// whatever syncs the folder afterwards.
///
/// Only regular destination files are compared, using a fixed-size buffer.
/// Existing links/special files are not accepted as current output. As with
/// the replacement writer, this is not a sandbox against concurrent path changes.
pub fn already_says(path: &Path, content: &str) -> bool {
    crate::copy::regular_destination(path)
        .is_ok_and(|metadata| metadata.is_some_and(|file| file.len() == content.len() as u64))
        && crate::copy::file_matches_bytes(path, content.as_bytes()).is_ok_and(|matches| matches)
}

/// Checks a folder playlist destination without opening or creating output files.
pub fn validate_folder_output(path: &Path) -> Result<(), String> {
    require_output_folder(path)?;
    crate::copy::regular_destination(path).map(|_| ())
}

fn require_output_folder(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if parent.is_dir() {
        Ok(())
    } else {
        Err("playlist folder is unavailable; scan and retry".into())
    }
}

/// Replaces a playlist only after its complete text has been written and synced.
///
/// Shares the exclusive temporary-output policy used by copying. A symbolic
/// link or non-regular final path is refused. Replacements retain permissions,
/// and failed publication leaves the previous playlist intact.
pub fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    write_atomic_with_sync(path, content, std::fs::File::sync_all)
}

fn write_atomic_with_sync(
    path: &Path,
    content: &str,
    sync: impl FnOnce(&std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    use std::io::Write;
    require_output_folder(path)?;
    let existing = crate::copy::regular_destination(path)?;
    let output = crate::copy::TemporaryOutput::new_in_existing_parent(path)?;
    let failure = |error| format!("{}: {error}", path.display());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output.path())
        .map_err(failure)?;
    file.write_all(content.as_bytes()).map_err(failure)?;
    if let Some(metadata) = existing {
        file.set_permissions(metadata.permissions())
            .map_err(failure)?;
    }
    sync(&file).map_err(failure)?;
    drop(file);
    output.publish()
}

#[cfg(test)]
#[path = "playlist_tests.rs"]
mod tests;
