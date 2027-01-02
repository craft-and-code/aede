#![warn(missing_docs)]
//! Aède — the heart of the music library.
//!
//! Read folders, extract a catalog of interlinked entities
//! from them, answer questions about it, keep what the user thinks of it, and
//! copy a selection of it out to a player or a card.
//!
//! The formats a library is made of are parsed here, from their
//! specifications; `lofty` covers the long tail
//! of containers that do not deserve a parser of their own.

pub mod account_backup;
pub mod accounts;
pub mod achievements;
pub mod acoustic;
pub mod acoustid;
pub mod acoustid_submission;
pub mod analysis;
pub mod artist_discovery;
pub mod artist_merge;
pub mod artwork;
pub mod atomic_file;
pub mod audio_features;
pub mod audit;
pub mod backup;
/// Adjacent PDF booklet discovery and bounded reads.
mod bluray;
pub mod booklets;
pub mod catalog_export;
pub mod clock;
pub mod conclusions;
pub mod contributor_portrait;
pub mod contributors;
pub mod json;
pub mod label_logo;
pub mod lrclib;
pub mod lyrics;
/// Strict synchronized-lyrics fallback selection, without network IO.
pub mod lyrics_lookup;
pub mod tag_edit;
pub mod tags;
pub mod text;

pub mod collections;
pub mod copy;
pub mod coverart;
pub mod credit_artists;
pub mod credit_coverage;
pub mod credit_edit;
mod cue;
pub mod data_image;
pub mod disc_names;
pub mod discogs;
pub mod doctor;
pub mod fanarttv;
pub mod ffmpeg;
pub mod film_chapters;
pub mod fingerprint;
/// Scoped read-only library directory browsing.
pub mod folders;
pub mod graph;
pub mod home_statistics;
#[cfg(feature = "fetch")]
pub mod http;
use aede_artwork as image;
/// Shared owner-private listen-later selections and acknowledged source coverage.
pub mod listen_later;
pub mod listening;
pub mod missing;
pub mod model;
pub mod musicbrainz;
pub mod parental;
pub mod places;
pub mod playback;
pub mod playlist;
pub mod portable_rules;
pub mod query;
/// Read-only publication categories from local tags and trusted cached metadata.
pub mod release_types;
pub mod scan;
pub mod search;
pub mod sources;
pub mod spectrum;
pub mod stats;
pub mod store;
pub mod store_lock;
mod url;
pub mod user;
pub mod wikipedia;

/// Version of the linked FlacCompagnon core from the workspace lockfile.
pub const FLACCOMPAGNON_VERSION: &str = env!("FLACCOMPAGNON_VERSION");
/// Decoder provenance used to expire PCM-derived caches after shared codec corrections.
/// This is independent of report schemas and acoustic measurement definitions.
pub const PCM_DECODER_PROVENANCE: &str = flaccompagnon_core::provenance::DECODER_PROVENANCE;
/// Local source-admission rules for PCM-derived caches, independent of imported
/// report provenance. Retained artifacts must not bypass stricter native admission.
pub const PCM_ADMISSION_REVISION: &str = "native-format-admission-v11";

/// Native SACD catalogue selections.
pub mod sacd;

#[cfg(test)]
#[path = "playback/decoder_vorbis_fixtures.rs"]
pub(crate) mod vorbis_test_fixtures;

/// Explicit checkpointed file-integrity work, shared by native clients and administration.
pub mod integrity_duplicates;
pub mod integrity_run;
/// Catalogue-scoped physical file selection for retained integrity checks.
pub mod integrity_sources;
/// Portable references and resumable observations of complete physical source files.
pub mod integrity_store;
pub mod maintenance;
/// Shared EAC analysis with catalogue-admitted sources and retained explicit checks.
pub mod rip_eac;

/// Account-private physical copies and immutable photographs.
pub mod physical;
