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

fn open(data_dir: &Path, mbid: &str) -> Option<(Attribution, BufReader<File>)> {
    let path = path(data_dir, mbid)?;
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_HEADER + MAX_IMAGE {
        return None;
    }
    let mut reader = BufReader::new(File::open(path).ok()?);
    let mut header = Vec::new();
    (&mut reader)
        .take(MAX_HEADER)
        .read_until(b'\n', &mut header)
        .ok()?;
    if header.last() != Some(&b'\n') {
        return None;
    }
    Some((serde_json::from_slice(&header).ok()?, reader))
}

/// Read the attribution without loading the raster.
pub fn attribution(data_dir: &Path, mbid: &str) -> Option<Attribution> {
    open(data_dir, mbid).map(|(attribution, _)| attribution)
}

/// Read and validate the retained raster, optionally scaled for display.
pub fn image(data_dir: &Path, mbid: &str, size: Option<u32>) -> Option<coverart::RenderedImage> {
    let (_, reader) = open(data_dir, mbid)?;
    let mut bytes = Vec::new();
    reader.take(MAX_IMAGE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_IMAGE {
        return None;
    }
    coverart::render_image(&bytes, size).ok()
}

#[cfg(feature = "fetch")]
pub(crate) use commons::filename_from_logo_link;
#[cfg(feature = "fetch")]
pub use commons::{Download, discover_filename, valid_filename};

#[cfg(feature = "fetch")]
#[path = "contributor_portrait_commons.rs"]
mod commons;
