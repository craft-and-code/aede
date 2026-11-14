//! Local label artwork and attributed acquisition for exact catalogue labels.
use crate::{
    contributor_portrait::Attribution,
    coverart::{self, RenderedImage},
    model::{Catalog, EntityKind, Id},
    musicbrainz, sources, store,
};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

/// Maximum size of a locally selected logo.
pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
const MAX_HEADER: u64 = 4096;
const MAX_IMAGE: u64 = 8 * 1024 * 1024;

/// Provenance of a retained logo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum Origin {
    /// An image selected by the library administrator.
    Manual,
    /// Fanart.tv's selected image for the exact label.
    Fanart {
        /// Provider image address.
        source: String,
    },
    /// Licensed Wikimedia Commons artwork declared by Wikidata.
    Commons {
        /// Author, original page and reuse terms.
        attribution: Attribution,
    },
}

/// Exact catalogue identity and any trusted provider lookup information.
#[derive(Debug, PartialEq, Eq)]
pub struct Identity {
    key: String,
    /// MusicBrainz identifier suitable for an exact lookup, if available.
    pub mbid: Option<String>,
    #[cfg(feature = "fetch")]
    wikidata: Option<String>,
}

impl Identity {
    /// Prefer reviewed identity. Unreviewed name matches cannot drive downloads.
    pub fn resolve(catalog: &Catalog, sources: &sources::Sources, id: Id) -> Option<Self> {
        use sources::LabelIdentityResolution::*;
        let label = catalog.label(id)?;
        let mbid = match sources.label_identity(catalog, id) {
            Some(Confirmed { mbid, .. } | Agrees { mbid, .. } | Accepted { mbid, .. }) => {
                Some(mbid)
            }
            Some(Conflict { .. }) => None,
            _ => label.mbid.clone(),
        }
        .filter(|id| musicbrainz::valid_id(id));
        let reference = crate::user::EntityRef::of(catalog, EntityKind::Label, id)?;
        #[cfg(feature = "fetch")]
        let wikidata = sources
            .get(&reference, sources::MUSICBRAINZ)
            .filter(|record| {
                record.source_id.as_deref() == mbid.as_deref()
                    && sources.is_trusted(catalog, record)
            })
            .and_then(|record| match &record.facts {
                sources::Facts::Label(label) => label.wikidata.clone(),
                _ => None,
            });
        Some(Self {
            key: reference.key,
            mbid,
            #[cfg(feature = "fetch")]
            wikidata,
        })
    }
}

#[derive(Deserialize, Serialize)]
struct Header {
    key: String,
    origin: Origin,
}

fn path(data_dir: &Path, key: &str) -> Option<PathBuf> {
    // The digest bounds the filename. The full key in the document still
    // controls admission, even if two names have the same digest.
    let identifier = format!("catalogue-{:x}", Md5::digest(key.as_bytes()));
    coverart::asset_destination(data_dir, EntityKind::Label, &identifier)
        .map(|folder| folder.join("logo"))
}

fn open(data_dir: &Path, key: &str) -> Option<(Origin, BufReader<File>)> {
    let path = path(data_dir, key)?;
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || !(1..=MAX_HEADER + MAX_IMAGE).contains(&metadata.len()) {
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
    let header: Header = serde_json::from_slice(&header).ok()?;
    (header.key == key && !reader.fill_buf().ok()?.is_empty()).then_some((header.origin, reader))
}

/// Retained provenance, without decoding the image.
pub fn origin(data_dir: &Path, key: &str) -> Option<Origin> {
    open(data_dir, key).map(|(origin, _)| origin)
}

/// Read and validate a retained image using the shared artwork bounds.
pub fn image(data_dir: &Path, key: &str, size: Option<u32>) -> Result<RenderedImage, String> {
    let (_, reader) = open(data_dir, key).ok_or("label logo is unavailable")?;
    let mut bytes = Vec::new();
    reader
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err("label logo is too large".into());
    }
    coverart::render_image(&bytes, size)
}

/// A checked logo and its provenance, ready for atomic publication.
pub struct Logo {
    /// Origin of the checked logo.
    pub origin: Origin,
    bytes: Vec<u8>,
}

impl Logo {
    /// Validate a locally selected JPEG or PNG before any catalogue write.
    pub fn manual(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_IMPORT_BYTES {
            return Err("label logo exceeds 1 MiB".into());
        }
        Self::validated(Origin::Manual, bytes)
    }

    fn validated(origin: Origin, bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_IMAGE {
            return Err("label logo is too large".into());
        }
        let image = coverart::render_image(bytes, None)?;
        Ok(Self {
            origin,
            bytes: image.bytes,
        })
    }

    /// Publish the image and attribution together, without replacing a prior import.
    pub fn publish(&self, data_dir: &Path, identity: &Identity) -> Result<bool, String> {
        let path = path(data_dir, &identity.key).ok_or("label logo destination is unavailable")?;
        let mut bytes = serde_json::to_vec(&Header {
            key: identity.key.clone(),
            origin: self.origin.clone(),
        })
        .map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_HEADER {
            return Err("label logo attribution is too large".into());
        }
        bytes.extend_from_slice(&self.bytes);
        fs::create_dir_all(
            path.parent()
                .ok_or("label logo destination has no directory")?,
        )
        .map_err(|error| error.to_string())?;
        store::write_new_atomic(&path, &bytes).map_err(|error| error.to_string())
    }
}

#[cfg(feature = "fetch")]
#[path = "label_logo_fetch.rs"]
mod fetch;

#[cfg(test)]
#[path = "label_logo_store_tests.rs"]
mod tests;
