//! Destination playlists retain only selected audio and use its planned paths.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::{Item, ItemKind, Plan};
use crate::model::{Catalog, Id};

impl Plan {
    /// Rewrites selected M3U/M3U8 companions and adds a selection M3U8.
    ///
    /// Source playlists are read as UTF-8 and left untouched. Entries not in
    /// this plan (including remote URLs) are omitted; the returned count makes
    /// that narrowing visible. Paths refer to adapted names and converted
    /// extensions, relative to each destination playlist. The generated
    /// selection follows the caller's track order.
    pub fn prepare_playlists(&mut self, catalog: &Catalog, tracks: &[Id]) -> Result<usize, String> {
        let mut root_names: BTreeSet<String> = self
            .items
            .iter()
            .filter_map(|item| item.relative.components().next())
            .map(|component| super::names::portable_key(&component.as_os_str().to_string_lossy()))
            .collect();
        let relative = PathBuf::from(super::names::make_unique_portable(
            "aede-selection.m3u8",
            &mut root_names,
        ));
        let mut planned_paths = HashMap::with_capacity(self.items.len());
        for item in &self.items {
            if let Some(key) = item.source_key() {
                planned_paths.entry(key).or_insert(item.relative.as_path());
            }
        }
        let mut paths = BTreeMap::new();
        for &id in tracks {
            let Some(track) = catalog.track(id) else {
                continue;
            };
            let Some(file) = catalog.file(track.file_id) else {
                continue;
            };
            let Some(&path) = planned_paths.get(&track.source_key(&file.path)) else {
                continue;
            };
            let path = relative_path(Path::new(""), path);
            if path.contains(crate::playlist::unsupported_control) {
                return Err("selected output path cannot be represented in M3U".into());
            }
            paths.insert(id, path);
        }
        drop(planned_paths);
        let contents = crate::playlist::render_with_paths(
            catalog,
            tracks,
            crate::playlist::Style::Extended,
            |id| paths.get(&id).cloned(),
        );
        let omitted = self.remap_playlists()?;
        self.items.push(Item {
            image_member: None,
            sacd: None,
            source: PathBuf::from("selected tracks"),
            relative,
            size: contents.len() as u64,
            kind: ItemKind::Other,
            convert: None,
            contents: Some(contents),
        });
        Ok(omitted)
    }
    /// Rewrite copied M3U companions to the selected audio without adding another playlist.
    /// Source files are untouched; narrowing is counted for the copy preview.
    pub fn remap_playlists(&mut self) -> Result<usize, String> {
        let mapping: BTreeMap<PathKey, PathBuf> = self
            .items
            .iter()
            .filter(|item| {
                item.kind == ItemKind::Audio && item.sacd.is_none() && item.image_member.is_none()
            })
            .map(|item| {
                (
                    path_key(&item.source.to_string_lossy()),
                    item.relative.clone(),
                )
            })
            .collect();
        let mut omitted = 0;
        let mut updates = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            if !item.is_playlist() {
                continue;
            }
            let text = crate::playlist::read_text(&item.source)?;
            let (rendered, removed) = remap(&text, Some(&item.source), &item.relative, &mapping)?;
            omitted += removed;
            updates.push((index, rendered));
        }
        for (index, rendered) in updates {
            let item = &mut self.items[index];
            item.size = rendered.len() as u64;
            item.contents = Some(rendered);
        }
        Ok(omitted)
    }
}

impl Item {
    /// Recognize a companion that must be rewritten against the selected audio.
    pub fn is_playlist(&self) -> bool {
        self.kind != ItemKind::Audio && is_playlist_path(&self.source)
    }
}

pub(super) fn is_playlist_path(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("m3u") || extension.eq_ignore_ascii_case("m3u8")
    })
}

fn remap(
    text: &str,
    source: Option<&Path>,
    output: &Path,
    mapping: &BTreeMap<PathKey, PathBuf>,
) -> Result<(String, usize), String> {
    let mut rendered = String::new();
    let mut pending = Vec::new();
    let mut omitted = 0;
    for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line == "#EXTM3U" {
            rendered.push_str("#EXTM3U\n");
            continue;
        }
        if line.starts_with('#') {
            pending.push(line);
            continue;
        }
        // A file URI can also have one slash, which would otherwise collapse
        // to the same lookup key as an explicitly relative native path.
        if crate::playlist::looks_like_url(line)
            || crate::playlist::file_scheme_tail(line).is_some_and(|tail| tail.starts_with('/'))
            || line.contains('\r')
        {
            pending.clear();
            omitted += 1;
            continue;
        }
        let Some(target) =
            playlist_entry_key(source, line).and_then(|key| remap_target(mapping, key))
        else {
            pending.clear();
            omitted += 1;
            continue;
        };
        for comment in pending.drain(..) {
            rendered.push_str(&comment.replace(crate::playlist::unsupported_control, " "));
            rendered.push('\n');
        }
        let path = relative_path(output.parent().unwrap_or_else(|| Path::new("")), target);
        if path.contains(crate::playlist::unsupported_control) {
            return Err(format!(
                "{target:?}: output path cannot be represented in M3U"
            ));
        }
        crate::playlist::push_path(&mut rendered, &path);
    }
    Ok((rendered, omitted))
}

fn playlist_entry_key(source: Option<&Path>, entry: &str) -> Option<PathKey> {
    let verbatim = entry.strip_prefix(r"\\?\");
    // The native verbatim prefix disables Win32 separator translation.
    if verbatim.is_some_and(|tail| tail.contains('/')) {
        return None;
    }
    // Both verbatim spellings also disable dot-segment normalization.
    if let Some(tail) = verbatim.or_else(|| entry.strip_prefix("//?/"))
        && tail
            .split(['/', '\\'])
            .any(|part| matches!(part, "." | ".."))
    {
        return None;
    }
    let Some(source) = source.map(Path::to_string_lossy) else {
        return Some(path_key(entry));
    };
    if is_windows_spelling(entry) {
        return Some(path_key(entry));
    }
    if is_windows_spelling(&source) {
        if matches!(entry.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()) {
            // Drive-relative entries depend on an external working directory.
            return None;
        }
        if entry.starts_with(['/', '\\']) {
            let source = source.replace('\\', "/");
            let root = source
                .split('/')
                .filter(|part| !part.is_empty())
                .take(windows_root_depth(&source))
                .collect::<Vec<_>>()
                .join("/");
            let prefix = if source.starts_with("//") { "//" } else { "" };
            return Some(path_key(&format!("{prefix}{root}{entry}")));
        }
    }
    if crate::playlist::is_absolute(entry) {
        return Some(path_key(entry));
    }
    Some(path_key(&format!(
        "{}/{entry}",
        crate::text::folder(&source)
    )))
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct PathKey {
    windows: bool,
    folded: String,
    ordinary: Option<String>,
    spelling: String,
}

impl PathKey {
    fn matching_spelling(&self) -> &str {
        self.ordinary.as_deref().unwrap_or(&self.spelling)
    }
}

fn remap_target(mapping: &BTreeMap<PathKey, PathBuf>, key: PathKey) -> Option<&PathBuf> {
    if let Some(target) = mapping.get(&key) {
        return Some(target);
    }
    if !key.windows {
        return None;
    }
    // Namespace variants can share a match without merging distinct source
    // spellings. Use exact case across variants before the folded fallback.
    let mut candidates = mapping
        .range(
            PathKey {
                windows: true,
                folded: key.folded.clone(),
                ordinary: None,
                spelling: String::new(),
            }..,
        )
        .take_while(|(path, _)| path.windows && path.folded == key.folded);
    let mut same_case = candidates
        .clone()
        .filter(|(path, _)| path.matching_spelling() == key.matching_spelling());
    if let Some((_, target)) = same_case.next() {
        return same_case.next().is_none().then_some(target);
    }
    let (_, target) = candidates.next()?;
    candidates.next().is_none().then_some(target)
}

/// Lexical normalization also supports Windows source playlists on Unix test
/// hosts. Backslashes are separators only for a Windows absolute spelling.
fn path_key(path: &str) -> PathKey {
    let windows = is_windows_spelling(path);
    let normalized = if windows {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    // Keep the drive or server/share components when applying a parent entry.
    let root_depth = if windows {
        windows_root_depth(&normalized)
    } else {
        0
    };
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > root_depth {
                    parts.pop();
                }
            }
            _ => parts.push(part),
        }
    }
    let spelling = format!(
        "{}{}",
        if normalized.starts_with('/') { "/" } else { "" },
        parts.join("/")
    );
    let ordinary = if windows {
        ordinary_windows_spelling(&spelling)
    } else {
        None
    };
    let folded = if windows {
        ordinary.as_deref().unwrap_or(&spelling).to_lowercase()
    } else {
        spelling.clone()
    };
    PathKey {
        windows,
        folded,
        ordinary,
        spelling,
    }
}

fn is_windows_spelling(path: &str) -> bool {
    crate::playlist::windows_absolute(path) || path.starts_with("//")
}

fn windows_root_depth(path: &str) -> usize {
    if let Some(tail) = path.strip_prefix("//?/") {
        if tail
            .split('/')
            .next()
            .is_some_and(|root| root.eq_ignore_ascii_case("UNC"))
        {
            4
        } else {
            2
        }
    } else if path.starts_with("//") {
        2
    } else {
        1
    }
}

/// A verbatim drive or share has an ordinary alias when its names can keep their spelling.
fn ordinary_windows_spelling(spelling: &str) -> Option<String> {
    let tail = spelling.strip_prefix("/?/")?;
    let (root, path) = tail.split_once('/')?;
    if path
        .split('/')
        .any(|name| !super::names::windows_component_keeps_spelling(name))
    {
        return None;
    }
    if root.eq_ignore_ascii_case("UNC") {
        path.splitn(3, '/').nth(2)?;
        return Some(format!("/{path}"));
    }
    matches!(root.as_bytes(), [drive, b':'] if drive.is_ascii_alphabetic()).then(|| tail.to_owned())
}

fn relative_path(base: &Path, target: &Path) -> String {
    let base: Vec<_> = base.components().collect();
    let target: Vec<_> = target.components().collect();
    let common = base
        .iter()
        .zip(&target)
        .take_while(|(left, right)| left == right)
        .count();
    let mut out = vec!["..".to_string(); base.len() - common];
    out.extend(
        target[common..]
            .iter()
            .map(|component| component.as_os_str().to_string_lossy().into_owned()),
    );
    crate::playlist::relative_entry(out.join("/"))
}

#[cfg(test)]
#[path = "playlists_tests.rs"]
mod tests;
