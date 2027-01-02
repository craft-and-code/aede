//! Names a listener enters for disc tracks that carry none.
//!
//! A Blu-ray chapter or an untitled SACD track cannot be tagged: the disc is never written to.
//! The entered album, artist, year and title are kept with the other user statements, apart from what the
//! disc says, and applied while the graph is built. Removing them brings the disc's own reading
//! back at the next scan.
use std::collections::HashMap;

use crate::{
    data_image, json::Json, model::Catalog, model::Track, store::StoreError, tags::RawTags,
    user::UserData,
};

/// Longest accepted name, in bytes.
pub const MAX_NAME: usize = 512;

/// What was entered for one track of a disc. Absent names leave the disc's own reading in place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscName {
    /// Exact persistent key of the track, see [`Track::source_key`].
    pub track: String,
    /// Track title.
    pub title: Option<String>,
    /// Performing artist, also used as the album artist.
    pub artist: Option<String>,
    /// Album title.
    pub album: Option<String>,
    /// Release year, four digits.
    pub year: Option<String>,
}

impl DiscName {
    fn is_empty(&self) -> bool {
        self.title.is_none() && self.artist.is_none() && self.album.is_none() && self.year.is_none()
    }

    pub(crate) fn to_json(&self) -> Json {
        let mut row = Json::obj();
        row.set("track", self.track.as_str().into());
        for (key, value) in [
            ("title", &self.title),
            ("artist", &self.artist),
            ("album", &self.album),
            ("year", &self.year),
        ] {
            if let Some(value) = value {
                row.set(key, value.as_str().into());
            }
        }
        row
    }

    /// Later fields win over the tags of a copy; the scanned tags are never passed here.
    fn apply(&self, tags: &mut RawTags) {
        for (keys, value) in [
            (&["title"][..], &self.title),
            (&["artist", "albumartist"], &self.artist),
            (&["album"], &self.album),
        ] {
            let Some(value) = value else { continue };
            for key in keys {
                // The plural form would take precedence over the entered name.
                tags.fields.remove(&format!("{key}s"));
                tags.fields.insert((*key).into(), vec![value.clone()]);
            }
        }
    }
}

/// Whether names can be entered for this track: it comes from a disc and cannot hold tags.
pub fn accepts(catalog: &Catalog, track: &Track) -> bool {
    track.sacd.is_some()
        || catalog
            .image_entry(track)
            .is_some_and(|entry| entry.is_timed() && !entry.is_cue())
}

/// Keep, replace or drop the names of one track. Returns whether anything changed.
pub fn set(data: &mut UserData, name: DiscName) -> bool {
    let at = data
        .disc_names
        .iter()
        .position(|row| row.track == name.track);
    match (at, name.is_empty()) {
        (Some(at), true) => {
            data.disc_names.remove(at);
        }
        (Some(at), false) if data.disc_names[at] == name => return false,
        (Some(at), false) => data.disc_names[at] = name,
        (None, true) => return false,
        (None, false) => data.disc_names.push(name),
    }
    true
}

/// Trim an entered name; an empty one clears the field.
pub fn clean(value: &str) -> Result<Option<String>, &'static str> {
    let value = value.trim();
    if value.len() > MAX_NAME || value.chars().any(char::is_control) {
        return Err("a name is too long or contains control characters");
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

/// A release year: four digits, or nothing to clear the field.
pub fn clean_year(value: &str) -> Result<Option<String>, &'static str> {
    let value = value.trim();
    let plausible = value.len() == 4
        && value.starts_with(['1', '2'])
        && value.bytes().all(|byte| byte.is_ascii_digit());
    match value {
        "" => Ok(None),
        _ if plausible => Ok(Some(value.to_owned())),
        _ => Err("a year has four digits"),
    }
}

pub(crate) fn read(value: &Json) -> Result<Vec<DiscName>, StoreError> {
    let invalid = || StoreError::Invalid("invalid disc names");
    let Some(rows) = value.get("disc_names") else {
        return Ok(Vec::new());
    };
    let mut seen = std::collections::HashSet::new();
    rows.as_arr()
        .ok_or_else(invalid)?
        .iter()
        .map(|row| {
            let name = |key| match row.get(key) {
                None => Ok(None),
                Some(value) => value
                    .as_str()
                    .ok_or_else(invalid)
                    .and_then(|text| clean(text).map_err(|_| invalid())),
            };
            let entry = DiscName {
                track: row.field_str("track").ok_or_else(invalid)?,
                title: name("title")?,
                artist: name("artist")?,
                album: name("album")?,
                year: match name("year")? {
                    Some(year) => clean_year(&year).map_err(|_| invalid())?,
                    None => None,
                },
            };
            if entry.track.is_empty() || entry.is_empty() || !seen.insert(entry.track.clone()) {
                return Err(invalid());
            }
            Ok(entry)
        })
        .collect()
}

/// Lookup used while the graph is built.
#[derive(Default)]
pub(crate) struct Names<'a>(HashMap<&'a str, &'a DiscName>);

impl<'a> Names<'a> {
    pub(crate) fn new(rows: &'a [DiscName]) -> Self {
        Self(rows.iter().map(|row| (row.track.as_str(), row)).collect())
    }

    /// Years are inferred from the tracks as they were read, so an entered one is stated last.
    pub(crate) fn date_releases(&self, catalog: &mut Catalog) {
        if self.0.values().all(|name| name.year.is_none()) {
            return;
        }
        for at in 0..catalog.releases.len() {
            let year = catalog.releases[at].track_ids.iter().find_map(|&id| {
                let track = catalog.track(id)?;
                let key = track.source_key(&catalog.file(track.file_id)?.path);
                self.0.get(key.as_str())?.year.clone()
            });
            if let Some(year) = year {
                catalog.releases[at].year = year.parse().ok();
                catalog.releases[at].date = Some(year);
            }
        }
    }

    /// The same chapter under its entered names, when there are any.
    pub(crate) fn chapter(&self, source: &str, entry: &data_image::Entry) -> data_image::Entry {
        let mut named = entry.clone();
        if entry.is_timed()
            && !entry.is_cue()
            && let Some(name) = self.0.get(data_image::key(source, &entry.path).as_str())
        {
            name.apply(&mut named.tags);
        }
        named
    }

    /// Tags of an SACD image with the entered album, artist and track titles.
    pub(crate) fn sacd(&self, source: &str, tags: &RawTags) -> Option<RawTags> {
        let names: Vec<_> = tags
            .sacd
            .as_ref()?
            .tracks
            .iter()
            .map(|entry| self.0.get(entry.selection.key(source).as_str()).copied())
            .collect();
        if names.iter().all(Option::is_none) {
            return None;
        }
        let mut named = tags.clone();
        // An SACD holds one album, so its first entered album and artist describe all of it. The
        // title tag names the disc and stays as it is.
        let entered = || names.iter().flatten();
        DiscName {
            artist: entered().find_map(|name| name.artist.clone()),
            album: entered().find_map(|name| name.album.clone()),
            ..DiscName::default()
        }
        .apply(&mut named);
        if let Some(sacd) = &mut named.sacd {
            for (entry, name) in sacd.tracks.iter_mut().zip(&names) {
                if let Some(title) = name.and_then(|name| name.title.clone()) {
                    entry.title = Some(title);
                }
            }
        }
        Some(named)
    }
}
