//! Tests for [`super`], split out of `fingerprint.rs`.
//!
//! About which files the command picks, which is where its judgement is. The
//! decoding itself is proved in `aede_core::fingerprint`, against a real
//! fpcalc.

use super::*;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::tags::{AudioProperties, RawTags};

/// A library of one file per entry: `(title, artist, milliseconds)`.
fn library(files: &[(&str, &str, u64)]) -> Catalog {
    tagged(files, None)
}

/// The same, with a MusicBrainz recording identifier in every file's tags —
/// which is what a file that has been through Picard looks like.
fn from_picard(files: &[(&str, &str, u64)]) -> Catalog {
    tagged(files, Some("a3e4f5c6-1111-4111-8111-111111111111"))
}

fn tagged(files: &[(&str, &str, u64)], recording_id: Option<&str>) -> Catalog {
    let scanned = files
        .iter()
        .enumerate()
        .map(|(n, (title, artist, ms))| {
            let mut tags = RawTags::default();
            if !title.is_empty() {
                tags.insert("title", *title);
            }
            if !artist.is_empty() {
                tags.insert("artist", *artist);
                tags.insert("albumartist", *artist);
            }
            tags.insert("album", "An album");
            if let Some(recording_id) = recording_id {
                tags.insert("musicbrainz_trackid", recording_id);
            }
            tags.properties = AudioProperties {
                duration_ms: (*ms > 0).then_some(*ms),
                ..Default::default()
            };
            ScannedFile {
                path: format!("/music/folder{n}/0{n}.flac"),
                size: n as u64 + 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    build(scanned, vec!["/music".to_string()], 1, &[])
}

#[test]
fn only_the_files_the_tags_cannot_identify() {
    // The whole point: decoding a library that is already correctly tagged is
    // hours of work to confirm what the tags say.
    let catalog = library(&[
        ("So What", "Miles Davis", 545_000),
        ("", "", 183_000),
        ("", "Miles Davis", 200_000),
        ("Blue in Green", "", 327_000),
    ]);
    let found = survey(&catalog, &[], &[], Selection::Unidentified);
    assert_eq!(
        found.targets.len(),
        3,
        "a file missing either half of its name needs rescuing"
    );
    assert_eq!(found.named, 1);

    // `--full` lifts that, because "do it all" means all.
    assert_eq!(survey(&catalog, &[], &[], Selection::Full).targets.len(), 4);
}

#[test]
fn missing_selects_identified_files_but_keeps_cached_fingerprints() {
    let mut catalog = from_picard(&[("First", "Artist", 183_000), ("Second", "Artist", 200_000)]);
    catalog.files[0].fingerprint = Some(aede_core::fingerprint::Fingerprint {
        data: "AQAAcxUmUaEk".to_string(),
        seconds: 183,
    });
    let found = survey(&catalog, &[], &[], Selection::Missing);
    assert_eq!(found.done, 1);
    assert_eq!(found.targets.len(), 1);
    assert_eq!(found.targets[0].id, catalog.files[1].id);
}

#[test]
fn a_file_with_no_catalogue_length_can_be_measured_by_fpcalc() {
    let catalog = library(&[("", "", 0)]);
    for selection in [Selection::Unidentified, Selection::Missing, Selection::Full] {
        let found = survey(&catalog, &[], &[], selection);
        assert_eq!(found.targets.len(), 1);
        assert_eq!(found.targets[0].id, catalog.files[0].id);
    }
}

#[test]
fn a_file_already_fingerprinted_is_not_decoded_twice() {
    // Decoding is the expensive half, and the stored answer is exact: the
    // same bytes give the same fingerprint, so recomputing it buys nothing.
    let mut catalog = library(&[("", "", 183_000)]);
    catalog.files[0].fingerprint = Some(aede_core::fingerprint::Fingerprint {
        data: "AQAAcxUmUaEk".to_string(),
        seconds: 183,
    });
    let found = survey(&catalog, &[], &[], Selection::Unidentified);
    assert!(found.targets.is_empty());
    assert_eq!(found.done, 1);

    assert_eq!(
        survey(&catalog, &[], &[], Selection::Full).targets.len(),
        1,
        "--full computes it again"
    );
}

#[test]
fn short_catalogue_durations_do_not_override_the_helper() {
    let catalog = library(&[("", "", 999)]);
    let found = survey(&catalog, &[], &[], Selection::Unidentified);
    assert_eq!(found.targets.len(), 1);
}

#[test]
fn out_of_range_catalogue_durations_do_not_override_the_helper() {
    let catalog = library(&[("", "", u64::MAX)]);
    let found = survey(&catalog, &[], &[], Selection::Full);
    assert_eq!(found.targets.len(), 1);
}

#[test]
fn a_folder_narrows_it_and_a_name_reaches_a_path() {
    // A file this command is about often has no tags at all, so a name mostly
    // means "this folder" — and the path is one of the things a name is
    // matched against for exactly that reason.
    let catalog = library(&[("", "", 183_000), ("", "", 200_000)]);
    let scoped = survey(
        &catalog,
        &["/music/folder1".to_string()],
        &[],
        Selection::Unidentified,
    );
    assert_eq!(scoped.targets.len(), 1);
    assert!(scoped.targets[0].path.contains("folder1"));

    let named = survey(
        &catalog,
        &[],
        &["folder0".to_string()],
        Selection::Unidentified,
    );
    assert_eq!(named.targets.len(), 1);
    assert!(named.targets[0].path.contains("folder0"));
}

#[test]
fn filtering_fingerprints_reaches_each_explicit_track_artist() {
    let mut catalog = library(&[("Named track", "", 183_000), ("Another track", "", 183_000)]);
    catalog.files[0].tags.insert(
        "artists".into(),
        vec!["First Performer".into(), "Second Performer".into()],
    );
    for wanted in ["First Performer", "Second Performer"] {
        let wanted = [wanted.to_string()];
        let selected = survey(&catalog, &[], &wanted, Selection::Missing);
        assert_eq!(selected.targets.len(), 1);
        assert_eq!(selected.targets[0].id, catalog.files[0].id);
        assert!(matches_filename_or_tags(&catalog.files[0], &wanted));
        assert!(!matches_filename_or_tags(&catalog.files[1], &wanted));
    }
}

#[test]
fn fingerprint_publication_keeps_only_measurements_whose_files_still_match() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "aede-fingerprint-publication-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let unchanged = Target {
        id: 0,
        path: dir.join("unchanged.flac").to_string_lossy().into_owned(),
    };
    let changed = Target {
        id: 1,
        path: dir.join("changed.flac").to_string_lossy().into_owned(),
    };
    let observe = |target: &Target| {
        std::fs::write(&target.path, b"recorded file").unwrap();
        (
            fingerprint::Fingerprint {
                data: "AQID".into(),
                seconds: 40,
            },
            std::fs::metadata(&target.path).unwrap(),
        )
    };
    let first = observe(&unchanged);
    let second = observe(&changed);
    std::fs::write(&changed.path, b"file replaced after its decoding finished").unwrap();
    let mut failed = 0;
    let ready = current_measurements(vec![(&unchanged, first), (&changed, second)], &mut failed);
    assert_eq!(failed, 1);
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].0, unchanged.id);
    assert_eq!(ready[0].1.data, "AQID");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_already_carries_a_recording_id_is_not_decoded_for_one() {
    // The sharpest of the four skips. A file tagged by Picard holds
    // `musicbrainz_recordingid`, which is exactly what an AcoustID lookup
    // would answer with — decoding it spends minutes and a request to be told
    // something the file already says.
    //
    // Note the tags here name nothing: title and artist are empty, so every
    // other rule would have picked this file up. The identifier is what saves
    // the work, on its own.
    let catalog = from_picard(&[("", "", 183_000)]);
    let found = survey(&catalog, &[], &[], Selection::Unidentified);
    assert!(found.targets.is_empty());
    assert_eq!(found.already_identified, 1);
    assert_eq!(found.named, 0, "it is not the title that saved it");

    // `--full` lifts it, because a *wrong* recording identifier is the one
    // thing nothing else in this program can catch.
    assert_eq!(survey(&catalog, &[], &[], Selection::Full).targets.len(), 1);
}

#[test]
fn a_malformed_recording_tag_leaves_an_unnamed_file_eligible_for_fingerprinting() {
    let catalog = tagged(&[("", "", 183_000)], Some("a3e4f5c6"));
    assert_eq!(catalog.tracks[0].mbid.as_deref(), Some("a3e4f5c6"));
    let found = survey(&catalog, &[], &[], Selection::Unidentified);
    assert_eq!(found.already_identified, 0);
    assert_eq!(found.targets.len(), 1);
    assert_eq!(found.targets[0].id, catalog.files[0].id);
}

#[test]
fn listing_fingerprints_refuses_computation_options_before_loading_the_catalog() {
    for option in ["--full", "--missing", "--dry-run"] {
        let args = Args::parse(vec!["fingerprint".into(), "--list".into(), option.into()]);
        let error = fingerprint(&args).unwrap_err().to_string();
        assert_eq!(error, format!("--list cannot be combined with {option}"));
    }
}

#[test]
fn a_title_and_explicit_artists_do_not_need_default_acoustic_identification() {
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], bool);
    let cases: &[Case<'_>] = &[
        (
            "plural",
            &[("title", "Named track"), ("artists", "Ensemble")],
            true,
        ),
        (
            "several",
            &[
                ("title", "Named collaboration"),
                ("artists", "First musician"),
                ("artists", "Second musician"),
            ],
            true,
        ),
        (
            "single",
            &[("title", "Named track"), ("artist", "Soloist")],
            true,
        ),
        (
            "singular-fallback",
            &[
                ("title", "Named track"),
                ("artists", " "),
                ("artist", "Soloist"),
            ],
            true,
        ),
        (
            "album-only",
            &[("title", "Named track"), ("albumartist", "Album owner")],
            false,
        ),
        (
            "composer-only",
            &[("title", "Named track"), ("composer", "Composer")],
            false,
        ),
        (
            "blank",
            &[("title", "Named track"), ("artists", " ")],
            false,
        ),
        ("untitled", &[("artists", "Ensemble")], false),
    ];
    let scanned = cases
        .iter()
        .map(|(folder, fields, _)| {
            let mut tags = RawTags::default();
            for (key, value) in *fields {
                tags.insert(key, *value);
            }
            tags.properties.duration_ms = Some(183_000);
            ScannedFile {
                path: format!("/music/{folder}/01.flac"),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalog = build(scanned, vec!["/music".into()], 1, &[]);
    assert_eq!(survey(&catalog, &[], &[], Selection::Unidentified).named, 4);
    assert_eq!(
        survey(&catalog, &[], &[], Selection::Unidentified)
            .targets
            .len(),
        4
    );
    assert_eq!(
        survey(&catalog, &[], &[], Selection::Full).targets.len(),
        cases.len()
    );
    for (folder, _, named) in cases {
        let scope = [format!("/music/{folder}")];
        let found = survey(&catalog, &scope, &[], Selection::Unidentified);
        assert_eq!(found.named, usize::from(*named), "{folder}");
        assert_eq!(found.targets.len(), usize::from(!*named), "{folder}");
    }

    // File metadata alone was sufficient before; neither the singular tag nor
    // the plural counterpart should start requiring a graph placement.
    let mut files_only = catalog.clone();
    files_only.tracks.clear();
    files_only.credits.clear();
    assert_eq!(
        survey(&files_only, &[], &[], Selection::Unidentified).named,
        4
    );
    assert_eq!(
        survey(&files_only, &[], &[], Selection::Unidentified)
            .targets
            .len(),
        4
    );
}
