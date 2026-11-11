//! Destination playlists retain only selected audio and use its planned paths.

use std::collections::{BTreeMap, BTreeSet};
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
        let omitted = self.remap_playlists()?;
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
        let mut paths = BTreeMap::new();
        for &id in tracks {
            let Some(track) = catalog.track(id) else {
                continue;
            };
            let Some(file) = catalog.file(track.file_id) else {
                continue;
            };
            let selected = self.items.iter().find(|item| {
                item.source_key().as_deref() == Some(track.source_key(&file.path).as_str())
            });
            let Some(path) = selected.map(|item| &item.relative) else {
                continue;
            };
            let path = relative_path(Path::new(""), path);
            if path.contains(['\n', '\r']) {
                return Err("selected output path cannot be represented in M3U".into());
            }
            paths.insert(id, path);
        }
        let contents = crate::playlist::render_with_paths(
            catalog,
            tracks,
            crate::playlist::Style::Extended,
            |id| paths.get(&id).cloned(),
        );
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
        let mapping: BTreeMap<String, PathBuf> = self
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
        for item in &mut self.items {
            if !item.is_playlist() {
                continue;
            }
            let text = crate::playlist::read_text(&item.source)?;
            let (rendered, removed) = remap(&text, Some(&item.source), &item.relative, &mapping)?;
            omitted += removed;
            item.size = rendered.len() as u64;
            item.contents = Some(rendered);
        }
        Ok(omitted)
    }
}

impl Item {
    /// Recognize a companion that must be rewritten against the selected audio.
    pub fn is_playlist(&self) -> bool {
        self.kind != ItemKind::Audio
            && self.source.extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("m3u") || extension.eq_ignore_ascii_case("m3u8")
            })
    }
}

fn remap(
    text: &str,
    source: Option<&Path>,
    output: &Path,
    mapping: &BTreeMap<String, PathBuf>,
) -> Result<(String, usize), String> {
    let mut rendered = String::new();
    let mut pending = Vec::new();
    let mut omitted = 0;
    for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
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
        // Match both M3U readers: a URI separator cannot become a native
        // relative path, while a colon alone may belong to a name or drive.
        if line.contains("://") {
            pending.clear();
            omitted += 1;
            continue;
        }
        let key = match source {
            Some(source) if !is_absolute(line) => path_key(&format!(
                "{}/{}",
                crate::text::folder(&source.to_string_lossy()),
                line
            )),
            _ => path_key(line),
        };
        let Some(target) = mapping.get(&key) else {
            pending.clear();
            omitted += 1;
            continue;
        };
        for comment in pending.drain(..) {
            rendered.push_str(comment);
            rendered.push('\n');
        }
        let path = relative_path(output.parent().unwrap_or_else(|| Path::new("")), target);
        if path.contains(['\n', '\r']) {
            return Err(format!(
                "{}: output path cannot be represented in M3U",
                target.display()
            ));
        }
        crate::playlist::push_path(&mut rendered, &path);
    }
    Ok((rendered, omitted))
}

fn is_absolute(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with("\\\\")
        || (path.as_bytes().get(1) == Some(&b':')
            && path
                .as_bytes()
                .get(2)
                .is_some_and(|separator| matches!(separator, b'/' | b'\\')))
}

/// Lexical normalization also supports Windows source playlists on Unix test
/// hosts. Backslashes are separators only for a Windows absolute spelling.
fn path_key(path: &str) -> String {
    let windows = path.starts_with("\\\\")
        || (path.as_bytes().get(1) == Some(&b':')
            && path
                .as_bytes()
                .get(2)
                .is_some_and(|separator| matches!(separator, b'/' | b'\\')));
    let normalized = if windows {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let key = format!(
        "{}{}",
        if normalized.starts_with('/') { "/" } else { "" },
        parts.join("/")
    );
    if windows { key.to_lowercase() } else { key }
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
    out.join("/")
}

#[cfg(test)]
#[path = "playlists_tests.rs"]
mod tests;
