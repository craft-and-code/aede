//! One explicitly selected, attributed Wikimedia Commons portrait per identity.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use crate::{coverart, model::EntityKind, musicbrainz};
use serde::{Deserialize, Serialize};

const MAX_HEADER: u64 = 4096;
const MAX_IMAGE: u64 = 8 * 1024 * 1024;

/// Attribution supplied by the Commons file page and retained with its image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Attribution {
    /// Canonical title without the file namespace.
    pub title: String,
    /// Plain-text attribution supplied by the author or the file page.
    pub author: String,
    /// Canonical Commons file page.
    pub source: String,
    /// Display name of the reuse license.
    pub license: String,
    /// Terms of that license.
    pub license_url: String,
}

fn path(data_dir: &Path, mbid: &str) -> Option<PathBuf> {
    if !musicbrainz::valid_id(mbid) {
        return None;
    }
    coverart::asset_destination(data_dir, EntityKind::Artist, &mbid.to_ascii_lowercase())
        .map(|directory| directory.join("commons-portrait"))
}

fn read_bundle(data_dir: &Path, mbid: &str) -> Result<Option<(Attribution, Vec<u8>)>, String> {
    let path = path(data_dir, mbid).ok_or("portrait destination is unavailable")?;
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("could not inspect {}: {error}", path.display())),
    };
    let unreadable = || {
        format!(
            "{} already exists but the portrait bundle is unreadable",
            path.display()
        )
    };
    if !metadata.is_file() || metadata.len() > MAX_HEADER + MAX_IMAGE {
        return Err(unreadable());
    }
    let mut reader = BufReader::new(File::open(&path).map_err(|_| unreadable())?);
    let mut header = Vec::new();
    (&mut reader)
        .take(MAX_HEADER)
        .read_until(b'\n', &mut header)
        .map_err(|_| unreadable())?;
    if header.last() != Some(&b'\n') {
        return Err(unreadable());
    }
    let credit = serde_json::from_slice(&header).map_err(|_| unreadable())?;
    let mut bytes = Vec::new();
    reader
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err(unreadable());
    }
    Ok(Some((credit, bytes)))
}

/// Read the attribution of a fully readable stored portrait.
/// An occupied but unreadable destination requires recovery before import.
pub fn stored_attribution(data_dir: &Path, mbid: &str) -> Result<Option<Attribution>, String> {
    let Some((credit, bytes)) = read_bundle(data_dir, mbid)? else {
        return Ok(None);
    };
    let unreadable = || "the existing contributor portrait is unreadable".to_owned();
    let format = coverart::image_kind(&bytes).ok_or_else(unreadable)?;
    crate::image::validate(&bytes, format).map_err(|_| unreadable())?;
    Ok(Some(credit))
}

/// Read the attribution for a portrait the client can load.
pub fn attribution(data_dir: &Path, mbid: &str) -> Option<Attribution> {
    stored_attribution(data_dir, mbid).ok().flatten()
}

/// Read and validate the retained raster, optionally scaled for display.
pub fn image(data_dir: &Path, mbid: &str, size: Option<u32>) -> Option<coverart::RenderedImage> {
    let (_, bytes) = read_bundle(data_dir, mbid).ok().flatten()?;
    coverart::render_image(&bytes, size).ok()
}

#[cfg(feature = "fetch")]
pub use commons::{Download, discover_filename, valid_filename};
#[cfg(feature = "fetch")]
pub(crate) use commons::{filename_from_logo_link, valid_logo_filename};

#[cfg(feature = "fetch")]
#[path = "contributor_portrait_commons.rs"]
mod commons;
