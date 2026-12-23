//! Local logo artwork and attributed acquisition for exact catalogue identities.
use crate::{
    contributor_portrait::Attribution,
    coverart::{self, RenderedImage},
    model::{Catalog, EntityKind, Id},
    musicbrainz, sources,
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
    /// An administrator-confirmed image from an exact Discogs label page.
    Discogs {
        /// Linked provider attribution retained with the selected image.
        source: String,
    },
    /// Licensed Wikimedia Commons artwork declared by the exact provider identity.
    Commons {
        /// Author, original page and reuse terms.
        attribution: Attribution,
    },
}

/// Outcome of looking for a logo without changing the local artwork store.
pub enum SearchResult {
    /// A logo that can be published to the local store.
    Logo(Logo),
    /// An exact Discogs label page the listener can consult separately.
    DiscogsPage(u64),
    /// No logo or exact fallback page was found.
    Missing,
}

/// Exact catalogue identity and any trusted provider lookup information.
#[derive(Debug, PartialEq, Eq)]
pub struct Identity {
    key: String,
    kind: EntityKind,
    /// MusicBrainz identifier suitable for an exact lookup, if available.
    pub mbid: Option<String>,
    #[cfg(feature = "fetch")]
    editions: Option<Vec<String>>,
    #[cfg(feature = "fetch")]
    rejected_ids: Vec<String>,
    #[cfg(feature = "fetch")]
    wikidata: Option<String>,
}

impl Identity {
    /// Prefer reviewed identity. Unreviewed name matches cannot drive downloads.
    pub fn resolve(catalog: &Catalog, sources: &sources::Sources, id: Id) -> Option<Self> {
        use sources::LabelIdentityResolution::*;
        let label = catalog.label(id)?;
        let resolution = sources.label_identity(catalog, id);
        let mbid = match &resolution {
            Some(Confirmed { mbid, .. } | Agrees { mbid, .. } | Accepted { mbid, .. }) => {
                Some(mbid.clone())
            }
            Some(Conflict { .. }) => None,
            _ => label.mbid.clone(),
        }
        .filter(|id| musicbrainz::valid_id(id));
        let reference = crate::user::EntityRef::of(catalog, EntityKind::Label, id)?;
        let rejected_ids = rejected_label_ids(sources, &reference);
        let rejected_local = mbid.as_deref().is_some_and(|id| {
            rejected_ids
                .iter()
                .any(|rejected| musicbrainz::same_id(rejected, id))
        });
        let mbid = mbid.filter(|_| !rejected_local);
        #[cfg(feature = "fetch")]
        let editions = if mbid.is_none()
            && !rejected_local
            && !matches!(resolution, Some(Conflict { .. } | Rejected { .. }))
        {
            Some(bounded_editions(
                catalog
                    .releases
                    .iter()
                    .filter(|release| release.label_ids.contains(&id))
                    .filter_map(|release| release.mbid.as_deref()),
            ))
        } else {
            None
        };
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
            kind: EntityKind::Label,
            mbid,
            #[cfg(feature = "fetch")]
            editions,
            #[cfg(feature = "fetch")]
            rejected_ids: rejected_ids.into_iter().map(str::to_owned).collect(),
            #[cfg(feature = "fetch")]
            wikidata,
        })
    }

    /// Apply the exact edition IDs from the indexed catalogue projection.
    #[cfg(feature = "fetch")]
    pub fn set_editions(&mut self, editions: &[String]) {
        if let Some(retained) = &mut self.editions {
            *retained = bounded_editions(editions.iter().map(String::as_str));
        }
    }

    /// Whether an exact edition can establish the label's identity.
    #[cfg(feature = "fetch")]
    pub fn uses_editions(&self) -> bool {
        self.editions.is_some()
    }

    /// Resolve an artist by its explicit or confirmed MusicBrainz identity.
    pub fn artist(catalog: &Catalog, held: &sources::Sources, id: Id) -> Option<Self> {
        let artist = catalog.artist(id)?;
        let reference = crate::user::EntityRef::of(catalog, EntityKind::Artist, id)?;
        let record = held.get(&reference, sources::MUSICBRAINZ);
        let trusted = record.filter(|record| held.is_trusted(catalog, record));
        let rejected = record
            .and_then(|record| held.review_for(record))
            .is_some_and(|review| review.decision == sources::ReviewDecision::Rejected);
        let mbid = trusted
            .and_then(|record| record.source_id.clone())
            .or_else(|| (!rejected).then(|| artist.mbid.clone()).flatten())
            .filter(|id| musicbrainz::valid_id(id));
        Some(Self {
            key: reference.key,
            kind: EntityKind::Artist,
            mbid,
            #[cfg(feature = "fetch")]
            editions: None,
            #[cfg(feature = "fetch")]
            rejected_ids: Vec::new(),
            #[cfg(feature = "fetch")]
            wikidata: trusted.and_then(|record| match &record.facts {
                sources::Facts::Artist(facts) => facts.wikidata.clone(),
                _ => None,
            }),
        })
    }

    /// Attribution of the retained logo for this exact storage identity.
    pub fn retained_origin(&self, data_dir: &Path) -> Option<Origin> {
        retained_origin(data_dir, self.kind, &self.key)
    }

    /// Whether the label can be requested by its own ID or exact edition evidence.
    #[cfg(feature = "fetch")]
    pub fn searchable(&self) -> bool {
        self.mbid.is_some() || self.editions.as_ref().is_some_and(|ids| !ids.is_empty())
    }
}

fn rejected_label_ids<'a>(
    sources: &'a sources::Sources,
    reference: &crate::user::EntityRef,
) -> Vec<&'a str> {
    use sources::{MUSICBRAINZ, ReviewDecision};
    let mut ids: Vec<_> = sources
        .reviews
        .iter()
        .filter(|review| {
            review.entity == *reference
                && review.source == MUSICBRAINZ
                && review.decision == ReviewDecision::Rejected
        })
        .filter_map(|review| review.source_id.as_deref())
        .collect();
    if let Some(record) = sources.get(reference, MUSICBRAINZ)
        && sources
            .review_for(record)
            .is_some_and(|review| review.decision == ReviewDecision::Rejected)
        && let Some(alias) = record.musicbrainz_lookup_alias()
    {
        ids.push(alias);
    }
    ids
}

#[cfg(feature = "fetch")]
fn bounded_editions(ids: impl Iterator<Item = impl AsRef<str>>) -> Vec<String> {
    ids.filter_map(|id| {
        musicbrainz::valid_id(id.as_ref()).then(|| id.as_ref().to_ascii_lowercase())
    })
    .collect::<std::collections::BTreeSet<_>>()
    .into_iter()
    .take(3)
    .collect()
}

#[derive(Deserialize, Serialize)]
struct Header {
    key: String,
    origin: Origin,
}

fn path(data_dir: &Path, kind: EntityKind, key: &str) -> Option<PathBuf> {
    // The digest bounds the filename. The full key in the document still
    // controls admission, even if two names have the same digest.
    let identifier = format!("catalogue-{:x}", Md5::digest(key.as_bytes()));
    coverart::asset_destination(data_dir, kind, &identifier).map(|folder| folder.join("logo"))
}

fn open(data_dir: &Path, kind: EntityKind, key: &str) -> Option<(Origin, BufReader<File>)> {
    let path = path(data_dir, kind, key)?;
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
    retained_origin(data_dir, EntityKind::Label, key)
}

/// Retained logo provenance for either an artist or a label.
pub fn retained_origin(data_dir: &Path, kind: EntityKind, key: &str) -> Option<Origin> {
    open(data_dir, kind, key).map(|(origin, _)| origin)
}

/// Read and validate a retained image using the shared artwork bounds.
pub fn image(data_dir: &Path, key: &str, size: Option<u32>) -> Result<RenderedImage, String> {
    retained_image(data_dir, EntityKind::Label, key, size)
}

/// Read and validate a retained logo for either an artist or a label.
pub fn retained_image(
    data_dir: &Path,
    kind: EntityKind,
    key: &str,
    size: Option<u32>,
) -> Result<RenderedImage, String> {
    let (_, reader) = open(data_dir, kind, key).ok_or("logo is unavailable")?;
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
    /// Validated original bytes; reading them never publishes an asset.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// An exact Discogs label preview selected for administrator review.
    pub fn discogs(id: u64, bytes: &[u8]) -> Result<Self, String> {
        Self::validated(
            Origin::Discogs {
                source: crate::discogs::label_url(id),
            },
            bytes,
        )
    }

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
        let path = path(data_dir, identity.kind, &identity.key)
            .ok_or("logo destination is unavailable")?;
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
        coverart::write_new_image_file(&path, &bytes)
    }
}

#[cfg(feature = "fetch")]
#[path = "label_logo_fetch.rs"]
mod fetch;

#[cfg(test)]
#[path = "label_logo_store_tests.rs"]
mod tests;
