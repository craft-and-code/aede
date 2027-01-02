//! Tests for [`super`], split out of `doctor.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model::{self, IntegrityRecord, ScannedFile};
use crate::tags::RawTags;

fn file(path: &str, fields: &[(&str, &str)], duration: Option<u64>, codec: &str) -> ScannedFile {
    let mut tags = RawTags::default();
    for (k, v) in fields {
        tags.insert(k, *v);
    }
    tags.properties.codec = codec.into();
    tags.properties.lossless = codec == "flac";
    tags.properties.sample_rate = Some(44_100);
    tags.properties.duration_ms = duration;
    ScannedFile {
        path: path.into(),
        size: 5_000_000,
        mtime: 0,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    }
}

fn count(issues: &[Issue], kind: IssueKind) -> usize {
    issues.iter().filter(|i| i.kind == kind).count()
}

#[test]
fn zero_disc_positions_do_not_invent_missing_tracks_or_discs() {
    let directory = crate::store_lock::test_support::Directory::new("doctor_zero_discs");
    let cases = [
        ("zero", ["Box", "Box"], ["0/1", "0/1"], ["1/2", "2/2"], None),
        (
            "mixed",
            ["Box", "Box"],
            ["0/1", "1/1"],
            ["1/2", "2/2"],
            None,
        ),
        ("absent", ["Box", "Box"], ["0/1", ""], ["1/2", "2/2"], None),
        (
            "split",
            ["Box CD1", "Box CD2"],
            ["0/2", "2/2"],
            ["1/1", "1/1"],
            None,
        ),
        (
            "track gap",
            ["Box", "Box"],
            ["0/1", "0/1"],
            ["1/3", "3/3"],
            Some("\"Box\" disc 1: missing tracks 2"),
        ),
        (
            "disc gap",
            ["Box", "Box"],
            ["0/3", "3/3"],
            ["1/1", "1/1"],
            Some("\"Box\": missing disc 2 of 3"),
        ),
        (
            "positive control",
            ["Box", "Box"],
            ["1/3", "3/3"],
            ["1/1", "1/1"],
            Some("\"Box\": missing disc 2 of 3"),
        ),
    ];
    let mut failures = Vec::new();
    for (name, folders, discs, numbers, expected) in cases {
        let files = (0..2)
            .map(|index| {
                file(
                    &format!("/music/{}/{index:02}.flac", folders[index]),
                    &[
                        ("artist", "Ensemble"),
                        ("album", "Box"),
                        ("title", &format!("Song {index}")),
                        ("discnumber", discs[index]),
                        ("tracknumber", numbers[index]),
                    ],
                    Some(1000),
                    "flac",
                )
            })
            .collect();
        let built = model::build(files, vec!["/music".into()], 100, &[]);
        let before = crate::store::to_json(&built);
        let json = crate::store::from_json(&before).unwrap();
        let folder = directory.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join(crate::store::sqlite::FILE);
        crate::store::save_catalog_only(&built, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
            assert_eq!(
                catalog.tracks.iter().any(|track| track.disc_no == Some(0)),
                name != "positive control"
            );
            let actual: Vec<_> = diagnose(catalog, &crate::sources::Sources::default())
                .into_iter()
                .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
                .map(|issue| issue.detail)
                .collect();
            let expected: Vec<_> = expected.into_iter().map(str::to_owned).collect();
            if actual != expected {
                failures.push(format!("{phase} {name}: zero disc position invented a gap or lost a real one: {actual:?}, expected {expected:?}"));
            }
            assert_eq!(
                crate::store::to_json(catalog),
                before,
                "diagnosis must preserve retained raw numbering"
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn duplicate_guesses_require_known_tags_and_a_readable_duration() {
    for (artist, title, duration) in [
        (Some("A"), Some("Song"), None),
        (Some("A"), Some("Song"), Some(0)),
        (None, Some("Song"), Some(1000)),
        (Some("A"), None, Some(1000)),
    ] {
        let mut fields = Vec::new();
        if let Some(title) = title {
            fields.push(("title", title));
        }
        if let Some(artist) = artist {
            fields.push(("artist", artist));
        }
        let catalog = model::build(
            vec![
                file("/m/a/song.flac", &fields, duration, "flac"),
                file("/m/b/song.flac", &fields, duration, "flac"),
            ],
            vec!["/m".into()],
            0,
            &[],
        );
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(
            count(&issues, IssueKind::DuplicateTrack),
            0,
            "artist={artist:?}, title={title:?}, duration={duration:?}"
        );
    }
}

#[test]
fn duplicate_duration_groups_do_not_chain_together_different_performances() {
    let fields = [("title", "Song"), ("artist", "A")];
    let catalog = model::build(
        vec![
            file("/m/a/song.flac", &fields, Some(100_000), "flac"),
            file("/m/b/song.flac", &fields, Some(102_000), "flac"),
            file("/m/c/song.flac", &fields, Some(104_000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    let duplicates: Vec<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::DuplicateTrack)
        .collect();
    assert_eq!(duplicates.len(), 1);
    assert_eq!(
        duplicates[0].files,
        vec!["/m/a/song.flac", "/m/b/song.flac"]
    );
}

#[test]
fn duplicate_track_groups_keep_distinct_recording_ids_apart() {
    let first = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let second = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let upper = first.to_ascii_uppercase();
    let paths = [
        ("/m/a.flac", Some(first), 60_000),
        ("/m/b.flac", Some(second), 61_000),
        ("/m/c.flac", None, 61_500),
        ("/m/d.flac", Some(upper.as_str()), 62_000),
        ("/m/e.flac", Some(second), 62_500),
        ("/m/f.flac", Some("unknown"), 62_500),
    ];
    let make = |(path, uuid, duration): (&str, Option<&str>, u64)| {
        let mut scanned = file(
            path,
            &[("title", "Same title"), ("artist", "Artist")],
            Some(duration),
            "flac",
        );
        if let Some(uuid) = uuid {
            scanned.tags.insert("musicbrainz_recordingid", uuid);
        }
        scanned
    };
    let duplicates = |files| {
        let catalog = model::build(files, vec!["/m".into()], 0, &[]);
        diagnose(&catalog, &crate::sources::Sources::default())
            .into_iter()
            .filter(|issue| issue.kind == IssueKind::DuplicateTrack)
            .map(|issue| issue.files)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        duplicates(paths.into_iter().map(make).collect()),
        [
            ["/m/a.flac", "/m/d.flac"],
            ["/m/b.flac", "/m/e.flac"],
            ["/m/c.flac", "/m/f.flac"],
        ]
    );
    assert_eq!(
        duplicates([paths[0], paths[2]].into_iter().map(make).collect()),
        [["/m/a.flac", "/m/c.flac"]]
    );
}

#[test]
fn duplicate_track_space_estimate_keeps_the_largest_whole_file() {
    for sizes in [[1000, 3000, 10_000], [10_000, 3000, 1000]] {
        let files = sizes
            .into_iter()
            .enumerate()
            .map(|(index, size)| {
                let mut scanned = file(
                    &format!("/m/{index}.flac"),
                    &[("title", "Same title"), ("artist", "Artist")],
                    Some(60_000 + 100 * index as u64),
                    "flac",
                );
                scanned.size = size;
                scanned
            })
            .collect();
        let catalog = model::build(files, vec!["/m".into()], 0, &[]);
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        let duplicate = issues
            .iter()
            .find(|issue| issue.kind == IssueKind::DuplicateTrack)
            .unwrap();
        assert!(
            duplicate.detail.ends_with("(4.0 kB recoverable)"),
            "{duplicate:?}"
        );
        assert_eq!(duplicate.files.len(), 3);
    }
}

#[test]
fn duplicate_size_estimates_saturate_instead_of_panicking() {
    let mut files = Vec::new();
    for folder in ["a", "b", "c"] {
        for number in ["1", "2"] {
            let mut scanned = file(
                &format!("/m/{folder}/{number}.flac"),
                &[
                    ("title", number),
                    ("artist", "A"),
                    ("album", "Album"),
                    ("tracknumber", number),
                ],
                Some(1000),
                "flac",
            );
            scanned.size = u64::MAX;
            scanned.fingerprint = Some(crate::fingerprint::Fingerprint {
                data: "same-audio".into(),
                seconds: 1,
            });
            files.push(scanned);
        }
    }
    let catalog = model::build(files, vec!["/m".into()], 0, &[]);
    let mut issues = Vec::new();
    check_duplicate_albums(&catalog, &mut issues);
    check_same_audio(&catalog, &mut issues);
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateAlbum)
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::SameAudio)
    );

    let mut unplaced = catalog.clone();
    for track in &mut unplaced.tracks {
        track.release_id = None;
    }
    check_duplicates(&unplaced, &mut issues);
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateTrack)
    );
}

#[test]
fn duplicate_album_space_counts_unique_files_exclusive_to_the_edition() {
    let mut files = Vec::new();
    for (folder, size) in [("a", 1000), ("b", 2000)] {
        for number in ["1", "2"] {
            let mut scanned = file(
                &format!("/m/{folder}/{number}.flac"),
                &[
                    ("title", number),
                    ("artist", "A"),
                    ("album", "Album"),
                    ("tracknumber", number),
                ],
                Some(1000),
                "flac",
            );
            scanned.size = size;
            files.push(scanned);
        }
    }
    let built = model::build(files, vec!["/m".into()], 0, &[]);
    let tracks_in = |folder| {
        &built
            .releases
            .iter()
            .find(|release| release.folder == folder)
            .unwrap()
            .track_ids
    };
    let first = tracks_in("/m/a");
    let second = tracks_in("/m/b");
    let file_id = built.track(first[0]).unwrap().file_id;

    for (shared, expected) in [(false, "1.0 kB recoverable"), (true, "0 B recoverable")] {
        let mut catalog = built.clone();
        catalog.tracks[first[1] as usize].file_id = file_id;
        if shared {
            catalog.tracks[second[0] as usize].file_id = file_id;
        }
        let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
        let mut issues = Vec::new();
        check_duplicate_albums(&catalog, &mut issues);

        assert_eq!(issues.len(), 1);
        assert!(issues[0].detail.contains(expected), "{issues:?}");
    }
}

#[test]
fn virtual_track_diagnostics_use_member_tags_without_container_fallback() {
    fn image(
        path: &str,
        cue: bool,
        container_fields: &[(&str, &str)],
        member_fields: &[(&str, &str)],
    ) -> ScannedFile {
        let codec = if cue { "ape" } else { "flac" };
        let mut physical = file(path, container_fields, Some(1000), codec);
        physical.tags.properties.container = if cue { "ape" } else { "iso" }.into();
        if !cue {
            physical.tags.properties.codec = "data-image".into();
            physical.tags.properties.duration_ms = None;
        }
        let mut member = file("member", member_fields, Some(1000), codec).tags;
        member.properties.container = codec.into();
        member.properties.channels = Some(2);
        member.properties.bit_depth = Some(16);
        member.insert("tracknumber", "1");
        physical.tags.data_image = Some(crate::data_image::Metadata {
            filesystem: if cue { crate::cue::FORMAT } else { "iso9660" }.into(),
            entries: vec![crate::data_image::Entry {
                chapter: None,
                path: if cue { "cue-track-01" } else { "Album/01.flac" }.into(),
                size: if cue { physical.size } else { 1024 },
                tags: member,
                cue: cue.then(|| crate::cue::Range {
                    sheet: "disc.cue".into(),
                    number: 1,
                    start: 0,
                    end: 44_100,
                }),
            }],
        });
        physical
    }

    let complete = [
        ("title", "Member song"),
        ("artist", "Member artist"),
        ("album", "Member edition"),
        ("date", "2003"),
        ("tracknumber", "1"),
    ];
    let container = [
        ("title", "Container title"),
        ("artist", "Container artist"),
        ("album", "Container edition"),
        ("date", "1991"),
    ];
    let catalog = model::build(
        vec![
            image("/music/complete/disc.iso", false, &[], &complete),
            image("/music/incomplete/disc.iso", false, &container, &[]),
            image("/music/cue/programme.ape", true, &[], &complete),
            file("/music/ordinary/01.flac", &complete, Some(1000), "flac"),
            file(
                "/music/untagged/01.flac",
                &[("tracknumber", "1")],
                Some(1000),
                "flac",
            ),
        ],
        vec!["/music".into()],
        100,
        &[],
    );
    let roundtrip = crate::store::from_json(&crate::store::to_json(&catalog))
        .expect("ISO and CUE selections remain valid catalogue models");
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &catalog), ("roundtrip", &roundtrip)] {
        assert_eq!(catalog.files.len(), 5);
        assert_eq!(catalog.tracks.len(), 5);
        assert_eq!(
            catalog
                .tracks
                .iter()
                .filter(|t| t.image_member.is_some())
                .count(),
            3
        );
        let issues = diagnose(catalog, &crate::sources::Sources::default());
        for kind in [
            IssueKind::MissingTitle,
            IssueKind::MissingArtist,
            IssueKind::MissingAlbum,
            IssueKind::MissingDate,
        ] {
            let mut paths: Vec<_> = issues
                .iter()
                .filter(|issue| issue.kind == kind)
                .flat_map(|issue| issue.files.iter().map(String::as_str))
                .collect();
            paths.sort_unstable();
            let expected = ["/music/incomplete/disc.iso", "/music/untagged/01.flac"];
            if paths != expected {
                failures.push(format!(
                    "{phase}, {kind:?}: {paths:?}, expected {expected:?}"
                ));
            }
            assert!(issues.iter().any(|issue| {
                issue.kind == kind
                    && issue.files == ["/music/incomplete/disc.iso"]
                    && issue.detail.contains("Image member \"Album/01.flac\"")
            }));
        }
    }
    let cue_only = model::build(
        vec![image("/music/cue/incomplete.ape", true, &[], &[])],
        vec!["/music".into()],
        0,
        &[],
    );
    let issues = diagnose(&cue_only, &crate::sources::Sources::default());
    assert!(issues.iter().any(|issue| {
        issue.kind == IssueKind::MissingTitle && issue.detail.contains("CUE \"disc.cue\" track 1")
    }));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn sacd_title_diagnostics_use_the_selected_track_table() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/raw-stereo.iso");
    let image = ScannedFile {
        path: path.to_str().unwrap().into(),
        size: std::fs::metadata(&path).unwrap().len(),
        mtime: 0,
        tags: crate::tags::read(&path).unwrap(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let sources = crate::sources::Sources::default();
    let build_cached = |image| {
        let catalog = model::build(vec![image], Vec::new(), 0, &[]);
        crate::store::from_json(&crate::store::to_json(&catalog)).unwrap()
    };

    let catalog = build_cached(image.clone());
    assert_eq!(catalog.tracks[0].title, "Generated track 1");
    assert_eq!(catalog.tracks[1].title, "Generated track 2");
    let issues = diagnose(&catalog, &sources);
    assert_eq!(count(&issues, IssueKind::DuplicateTrack), 0);
    assert_eq!(count(&issues, IssueKind::MissingTitle), 0);

    let mut without_disc_title = image.clone();
    without_disc_title.tags.fields.remove("title");
    without_disc_title.tags.fields.remove("album");
    let catalog = build_cached(without_disc_title);
    assert_eq!(catalog.releases.len(), 1);
    assert!(
        catalog
            .tracks
            .iter()
            .all(|track| track.release_id == Some(0))
    );
    let issues = diagnose(&catalog, &sources);
    assert_eq!(count(&issues, IssueKind::MissingTitle), 0);
    assert_eq!(count(&issues, IssueKind::MissingAlbum), 0);

    let mut missing_title = image.clone();
    missing_title.tags.sacd.as_mut().unwrap().tracks[1].title = None;
    let catalog = build_cached(missing_title);
    assert_eq!(catalog.tracks[1].title, "Track 2");
    let issues = diagnose(&catalog, &sources);
    assert_eq!(count(&issues, IssueKind::MissingTitle), 1);
    assert_eq!(count(&issues, IssueKind::DuplicateTrack), 0);
    assert!(issues.iter().any(|issue| {
        issue.kind == IssueKind::MissingTitle && issue.detail.contains("SACD track 2")
    }));

    let mut same_titles = image;
    let entries = &mut same_titles.tags.sacd.as_mut().unwrap().tracks;
    entries[1].title = entries[0].title.clone();
    let catalog = build_cached(same_titles);
    let issues = diagnose(&catalog, &sources);
    assert_eq!(count(&issues, IssueKind::DuplicateTrack), 1);
    let duplicate = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::DuplicateTrack)
        .unwrap();
    assert!(duplicate.detail.starts_with("\"generated track 1\""));
    assert!(duplicate.detail.contains("0 B recoverable"));
}

#[test]
fn detects_missing_tags() {
    let c = model::build(
        vec![file("/m/a/01 no tags.flac", &[], Some(1000), "flac")],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&c, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::MissingTitle), 1);
    assert_eq!(count(&issues, IssueKind::MissingArtist), 1);
    assert_eq!(count(&issues, IssueKind::MissingAlbum), 1);
    assert_eq!(count(&issues, IssueKind::MissingDate), 1);
}

#[test]
fn only_tracks_in_an_album_need_a_number_for_its_playback_order() {
    let catalogue = model::build(
        vec![
            file("/m/Loose.flac", &[("artist", "A")], Some(1000), "flac"),
            file(
                "/m/Edition/Intro.flac",
                &[("artist", "A"), ("album", "Edition")],
                Some(1000),
                "flac",
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalogue, &Default::default());
    let unnumbered: Vec<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::MissingTrackNumber)
        .collect();
    assert_eq!(unnumbered.len(), 1);
    assert_eq!(unnumbered[0].files, ["/m/Edition/Intro.flac"]);
    assert_eq!(count(&issues, IssueKind::MissingAlbum), 1);
}

#[test]
fn plural_artist_tags_are_not_reported_as_a_missing_artist() {
    let catalog = model::build(
        vec![file(
            "/music/Record/01.flac",
            &[
                ("title", "Song"),
                ("artists", "The Band"),
                ("album", "Record"),
            ],
            Some(60_000),
            "flac",
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    assert_eq!(catalog.tracks_of_artist(catalog.artists[0].id).len(), 1);
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::MissingArtist), 0);
}

#[test]
fn artist_tags_must_supply_a_usable_name_to_pass_diagnosis() {
    let files = [
        ("/m/a/01.flac", &[("artists", ";;"), ("artist", "-")][..]),
        (
            "/m/a/02.flac",
            &[("artists", ";;"), ("artist", "AC/DC")][..],
        ),
        (
            "/m/a/03.flac",
            &[("artists", ";;"), ("artists", "The Band")][..],
        ),
    ];
    let catalog = model::build(
        files
            .into_iter()
            .map(|(path, tags)| file(path, tags, Some(1000), "flac"))
            .collect(),
        vec!["/m".into()],
        0,
        &[],
    );
    let missing: Vec<_> = diagnose(&catalog, &crate::sources::Sources::default())
        .into_iter()
        .filter(|issue| issue.kind == IssueKind::MissingArtist)
        .flat_map(|issue| issue.files)
        .collect();
    assert_eq!(missing, ["/m/a/01.flac"]);
}

#[test]
fn original_dates_are_diagnosed_when_no_edition_date_exists() {
    for (date, missing, suspicious) in [("1999", 0, 0), ("1800", 0, 1), ("unknown", 1, 0)] {
        let catalog = model::build(
            vec![file(
                "/music/Record/01.flac",
                &[
                    ("artist", "The Band"),
                    ("album", "Record"),
                    ("originaldate", date),
                ],
                Some(60_000),
                "flac",
            )],
            vec!["/music".into()],
            0,
            &[],
        );
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(count(&issues, IssueKind::MissingDate), missing, "{date}");
        assert_eq!(
            count(&issues, IssueKind::SuspiciousYear),
            suspicious,
            "{date}"
        );
    }
}

#[test]
fn reports_unknown_duration_without_calling_rounded_zero_unreadable() {
    let fields = [
        ("title", "X"),
        ("artist", "Y"),
        ("album", "Z"),
        ("date", "2000"),
    ];
    let c = model::build(
        vec![
            file("/m/a/01.flac", &fields, None, "flac"),
            file("/m/a/02.flac", &fields, Some(0), "flac"),
            file("/m/a/03.flac", &fields, Some(1), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&c, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::MissingDuration), 1);
    let issue = issues
        .iter()
        .find(|i| i.kind == IssueKind::MissingDuration)
        .unwrap();
    assert_eq!(issue.severity(), Severity::Error);
    assert_eq!(issue.files, ["/m/a/01.flac"]);
}

#[test]
fn duplicate_tracks_within_one_album_are_not_hidden_by_album_deduplication() {
    let fields = [("title", "Song"), ("artist", "Artist"), ("album", "Album")];
    let catalog = model::build(
        vec![
            file("/m/Album/01.flac", &fields, Some(100_000), "flac"),
            file("/m/Album/02.flac", &fields, Some(100_000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(catalog.releases.len(), 1);
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::DuplicateAlbum), 0);
    let duplicate = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::DuplicateTrack)
        .unwrap();
    assert_eq!(duplicate.files, ["/m/Album/01.flac", "/m/Album/02.flac"]);
}

#[test]
fn album_diagnostics_do_not_hide_a_track_pair_without_a_direct_edition_link() {
    let mut files = Vec::new();
    for (folder, closing_duration) in [("A", 82_000), ("B", 80_000), ("C", 84_000)] {
        for (number, title, duration) in
            [("1", "Opening", 80_000), ("2", "Closing", closing_duration)]
        {
            files.push(file(
                &format!("/m/{folder}/{number}.flac"),
                &[
                    ("album", "Three Copies"),
                    ("artist", "The Example Group"),
                    ("tracknumber", number),
                    ("title", title),
                ],
                Some(duration),
                "flac",
            ));
        }
    }
    let catalog = model::build(files, vec!["/m".into()], 0, &[]);
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::DuplicateAlbum), 2);
    let tracks: Vec<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::DuplicateTrack)
        .collect();
    assert_eq!(tracks.len(), 1);
    assert_eq!(
        tracks[0].files,
        ["/m/A/1.flac", "/m/B/1.flac", "/m/C/1.flac"]
    );
}

#[test]
fn retained_self_links_cannot_make_an_album_its_own_duplicate_or_other_edition() {
    let mut catalog = model::build(
        vec![file(
            "/m/A/01.flac",
            &[("title", "Song"), ("artist", "Artist"), ("album", "Album")],
            Some(80_000),
            "flac",
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    for kind in [model::DUPLICATE, model::OTHER_EDITION] {
        catalog.relations.push(model::Relation {
            source_kind: model::EntityKind::Release,
            source_id: 0,
            target_kind: model::EntityKind::Release,
            target_id: 0,
            kind: kind.into(),
            weight: 1,
            source: "tags".into(),
        });
    }
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::DuplicateAlbum), 0);
    assert_eq!(count(&issues, IssueKind::OtherEdition), 0);
}

#[test]
fn a_copied_album_is_reported_once_and_not_per_track() {
    // The same three tracks in two folders. Before, this produced three
    // "likely duplicate" lines saying the same thing.
    let common = |n: &'static str, title: &'static str| {
        vec![
            ("title", title),
            ("artist", "Danzig"),
            ("albumartist", "Danzig"),
            ("album", "Danzig 4"),
            ("date", "1994"),
            ("tracknumber", n),
        ]
    };
    let mut files = Vec::new();
    for folder in ["/m/A", "/m/B"] {
        for (n, title) in [
            ("1", "Brand New God"),
            ("2", "Little Whip"),
            ("3", "Cantspeak"),
        ] {
            files.push(file(
                &format!("{folder}/{n}.flac"),
                &common(n, title),
                Some(100_000 + n.parse::<u64>().unwrap_or(0) * 1000),
                "flac",
            ));
        }
    }
    let c = model::build(files, vec!["/m".into()], 0, &[]);
    let issues = diagnose(&c, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::DuplicateAlbum), 1);
    assert_eq!(
        count(&issues, IssueKind::DuplicateTrack),
        0,
        "the album line already says it"
    );
    let album = issues
        .iter()
        .find(|i| i.kind == IssueKind::DuplicateAlbum)
        .unwrap();
    assert_eq!(album.files.len(), 2, "both folders are named");
    assert_eq!(album.severity(), Severity::Warning);
}

#[test]
fn duplicate_tracks_follow_complete_credited_artists_before_the_display_tag() {
    let make = |path, names: &[&str], display: Option<&str>| {
        let mut fields = vec![("title", "Same Title")];
        fields.extend(names.iter().map(|&name| ("artists", name)));
        fields.extend(display.map(|name| ("artist", name)));
        file(path, &fields, Some(50_000), "flac")
    };
    let catalog = model::build(
        vec![
            make("/m/01.flac", &["Alice", "Bob"], None),
            make("/m/02.flac", &["Bob", "Alice"], Some("Shared billing")),
            make("/m/03.flac", &["Bob", "Other"], Some("Shared billing")),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let duplicates: Vec<_> = diagnose(&catalog, &crate::sources::Sources::default())
        .into_iter()
        .filter(|issue| issue.kind == IssueKind::DuplicateTrack)
        .collect();
    assert_eq!(duplicates.len(), 1);
    assert_eq!(duplicates[0].files, ["/m/01.flac", "/m/02.flac"]);
}

#[test]
fn detects_a_duplicate_but_not_a_live_version() {
    let common = |album: &'static str| {
        vec![
            ("title", "So What"),
            ("artist", "Miles Davis"),
            ("album", album),
            ("date", "1959"),
        ]
    };
    let c = model::build(
        vec![
            file(
                "/m/a/01.flac",
                &common("Kind of Blue"),
                Some(545_000),
                "flac",
            ),
            // Near-identical copy: duplicate.
            file("/m/b/01.mp3", &common("Best of"), Some(546_000), "mp3"),
            // Live version, markedly longer: not a duplicate.
            file("/m/c/01.flac", &common("Live"), Some(900_000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&c, &crate::sources::Sources::default());
    let duplicates: Vec<&Issue> = issues
        .iter()
        .filter(|i| i.kind == IssueKind::DuplicateTrack)
        .collect();
    assert_eq!(duplicates.len(), 1, "only one duplicate group expected");
    assert_eq!(duplicates[0].files.len(), 2);
}

#[test]
fn an_album_cut_short_at_the_end_is_incomplete_too() {
    // Counting gaps alone, an album truncated after track 2 of 5 looks
    // whole: there is nothing between 1 and 2 left to be missing. That is
    // the shape an interrupted rip has, and the check was blind to it.
    let track = |n: &'static str| {
        vec![
            ("title", "T"),
            ("artist", "A"),
            ("album", "Album"),
            ("date", "1990"),
            ("tracknumber", n),
            ("tracktotal", "5"),
        ]
    };
    let c = model::build(
        vec![
            file("/m/a/01.flac", &track("1"), Some(1000), "flac"),
            file("/m/a/02.flac", &track("2"), Some(2000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let gap = diagnose(&c, &crate::sources::Sources::default())
        .into_iter()
        .find(|i| i.kind == IssueKind::IncompleteAlbum)
        .expect("the missing tail must be seen");
    for n in ["3", "4", "5"] {
        assert!(gap.detail.contains(n), "detail: {}", gap.detail);
    }
}

#[test]
fn later_number_tags_still_supply_the_declared_track_and_disc_totals() {
    let catalog = model::build(
        vec![file(
            "/m/Album/first.flac",
            &[
                ("title", "First"),
                ("artist", "A"),
                ("album", "Album"),
                ("tracknumber", "1"),
                ("tracktotal", "unknown"),
                ("tracktotal", "3"),
                ("discnumber", "1/1"),
                ("discnumber", "1/3"),
            ],
            Some(1000),
            "flac",
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    let gaps: BTreeSet<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
        .map(|issue| issue.detail.as_str())
        .collect();
    assert_eq!(
        gaps,
        BTreeSet::from([
            "\"Album\" disc 1: missing tracks 2, 3",
            "\"Album\": missing discs 2, 3 of 3",
        ])
    );
}

#[test]
fn malformed_positions_do_not_inflate_track_or_disc_totals() {
    let catalog = model::build(
        vec![file(
            "/m/Album/first.flac",
            &[
                ("title", "First"),
                ("artist", "A"),
                ("album", "Album"),
                ("tracknumber", "1/2"),
                ("tracknumber", "unknown/99"),
                ("discnumber", "1/1"),
                ("discnumber", "-1/99"),
                ("discnumber", "/2"),
            ],
            Some(1000),
            "flac",
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    let gaps: BTreeSet<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
        .map(|issue| issue.detail.as_str())
        .collect();
    assert_eq!(
        gaps,
        BTreeSet::from([
            "\"Album\" disc 1: missing tracks 2",
            "\"Album\": missing disc 2 of 2",
        ])
    );
}

#[test]
fn malformed_totals_do_not_announce_tracks_or_discs() {
    let catalog = model::build(
        vec![file(
            "/m/Album/first.flac",
            &[
                ("title", "First"),
                ("artist", "A"),
                ("album", "Album"),
                ("tracknumber", "1/ 2 "),
                ("tracknumber", "1/12.5"),
                ("tracktotal", "2024-01-01"),
                ("discnumber", "/ 2 "),
                ("discnumber", "1/20/21"),
                ("disctotal", "9broken"),
            ],
            Some(1000),
            "flac",
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    let gaps: BTreeSet<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
        .map(|issue| issue.detail.as_str())
        .collect();
    assert_eq!(
        gaps,
        BTreeSet::from([
            "\"Album\" disc 1: missing tracks 2",
            "\"Album\": missing disc 2 of 2",
        ])
    );
}

#[test]
fn a_total_smaller_than_what_is_there_is_a_wrong_tag_not_a_gap() {
    // A disc announcing 2 while holding 3 has a bad tag; inventing missing
    // tracks from it would report a defect that is not one.
    let track = |n: &'static str| {
        vec![
            ("title", "T"),
            ("artist", "A"),
            ("album", "Album"),
            ("date", "1990"),
            ("tracknumber", n),
            ("tracktotal", "2"),
        ]
    };
    let c = model::build(
        vec![
            file("/m/b/01.flac", &track("1"), Some(1000), "flac"),
            file("/m/b/02.flac", &track("2"), Some(2000), "flac"),
            file("/m/b/03.flac", &track("3"), Some(3000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert!(
        !diagnose(&c, &crate::sources::Sources::default())
            .iter()
            .any(|i| i.kind == IssueKind::IncompleteAlbum),
        "nothing is missing here"
    );
}

/// One disc of a set, complete in itself.
fn disc(path: &'static str, disc: &'static str, total: &'static str) -> ScannedFile {
    file(
        path,
        &[
            ("title", "T"),
            ("artist", "A"),
            ("album", "Box"),
            ("date", "1997"),
            ("tracknumber", "1"),
            ("tracktotal", "1"),
            ("discnumber", disc),
            ("disctotal", total),
        ],
        Some(1000),
        "flac",
    )
}

#[test]
fn a_set_missing_a_whole_disc_is_incomplete() {
    // Every disc that is there is complete, so the gap check sees nothing:
    // a four-disc soundtrack ripped as three looks perfect until the day
    // it is played. Only the announced total can say otherwise.
    let c = model::build(
        vec![
            disc("/m/box/Disc 1/01.flac", "1", "4"),
            disc("/m/box/Disc 2/01.flac", "2", "4"),
            disc("/m/box/Disc 3/01.flac", "3", "4"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issue = diagnose(&c, &crate::sources::Sources::default())
        .into_iter()
        .find(|i| i.kind == IssueKind::IncompleteAlbum)
        .expect("the missing disc must be seen");
    assert_eq!(issue.detail, "\"Box\": missing disc 4 of 4");
}

#[test]
fn a_hole_in_the_disc_numbers_needs_no_total() {
    // Nothing announces four here; discs 1 and 3 alone are enough to say
    // that the second is not on the shelf.
    let c = model::build(
        vec![
            disc("/m/box/Disc 1/01.flac", "1", ""),
            disc("/m/box/Disc 3/01.flac", "3", ""),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issue = diagnose(&c, &crate::sources::Sources::default())
        .into_iter()
        .find(|i| i.kind == IssueKind::IncompleteAlbum)
        .expect("the hole must be seen");
    assert_eq!(issue.detail, "\"Box\": missing disc 2");
}

#[test]
fn a_disc_total_below_a_present_disc_does_not_label_the_gap_with_that_total() {
    for (total, expected) in [
        ("0", "missing disc 2"),
        ("1", "missing disc 2"),
        ("3", "missing disc 2 of 3"),
    ] {
        let catalog = model::build(
            vec![
                disc("/m/Box/Disc 1/01.flac", "1", total),
                disc("/m/Box/Disc 3/01.flac", "3", total),
            ],
            vec!["/m".into()],
            0,
            &[],
        );
        let issues: Vec<_> = diagnose(&catalog, &crate::sources::Sources::default())
            .into_iter()
            .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
            .map(|issue| issue.detail)
            .collect();
        assert_eq!(issues, [format!("\"Box\": {expected}")], "total={total}");
    }
}

#[test]
fn a_complete_set_and_a_plain_album_say_nothing() {
    // The check has to be silent on the ordinary case, or it becomes the
    // line everybody learns to skip.
    let c = model::build(
        vec![
            disc("/m/box/Disc 1/01.flac", "1", "2"),
            disc("/m/box/Disc 2/01.flac", "2", "2"),
            file(
                "/m/plain/01.flac",
                &[
                    ("title", "T"),
                    ("artist", "A"),
                    ("album", "Plain"),
                    ("date", "1990"),
                    ("tracknumber", "1"),
                    ("tracktotal", "1"),
                ],
                Some(1000),
                "flac",
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert!(
        !diagnose(&c, &crate::sources::Sources::default())
            .iter()
            .any(|i| i.kind == IssueKind::IncompleteAlbum),
        "nothing is missing in either"
    );
}

#[test]
fn a_disc_in_a_folder_of_its_own_is_not_a_disc_that_is_missing() {
    // "Box CD1" beside "Box CD2" is a layout the disc-folder rule does not
    // recognise — the names are not bare disc folders — so the set arrives
    // as two releases. Each announces two discs and holds one, and each
    // would report the other as missing while it sits right there.
    let c = model::build(
        vec![
            disc("/m/Box CD1/01.flac", "1", "2"),
            disc("/m/Box CD2/01.flac", "2", "2"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(c.releases.len(), 2, "two folders, two releases");
    assert!(
        !diagnose(&c, &crate::sources::Sources::default())
            .iter()
            .any(|i| i.kind == IssueKind::IncompleteAlbum),
        "both discs are in the library: {:#?}",
        diagnose(&c, &crate::sources::Sources::default())
            .iter()
            .filter(|i| i.kind == IssueKind::IncompleteAlbum)
            .map(|i| i.detail.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn discs_with_the_same_edition_id_are_present_despite_different_names() {
    let mut first = disc("/music/First copy/01.flac", "1", "2");
    let mut second = disc("/music/Second copy/01.flac", "2", "2");
    for (file, title, artist, edition) in [
        (
            &mut first,
            "Tour recordings",
            "The Band",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        ),
        (
            &mut second,
            "Tour recordings volume 2",
            "Different credit",
            "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
        ),
    ] {
        file.tags.fields.remove("album");
        file.tags.fields.remove("artist");
        file.tags.insert("album", title);
        file.tags.insert("artist", artist);
        file.tags.insert("musicbrainz_albumid", edition);
    }
    let catalog = model::build(vec![first, second], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.releases.len(), 2);
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::IncompleteAlbum), 0);
}

#[test]
fn fallback_disc_matching_keeps_two_known_edition_years_separate() {
    const EDITION: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    for (second_year, same_edition, missing) in [
        (Some("2004"), false, 2),
        (None, false, 0),
        (Some("1997"), false, 0),
        (Some("2004"), true, 0),
    ] {
        let mut first = disc("/m/Box CD1/01.flac", "1", "2");
        let mut second = disc("/m/Box CD2/01.flac", "2", "2");
        second.tags.fields.remove("date");
        if let Some(year) = second_year {
            second.tags.insert("date", year);
        }
        if same_edition {
            first.tags.insert("musicbrainz_albumid", EDITION);
            second.tags.insert("musicbrainz_albumid", EDITION);
        }
        let catalog = model::build(vec![first, second], vec!["/m".into()], 0, &[]);
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(
            count(&issues, IssueKind::IncompleteAlbum),
            missing,
            "year={second_year:?}, same edition={same_edition}: {issues:?}"
        );
    }
}

#[test]
fn malformed_edition_ids_cannot_establish_or_block_sibling_disc_matches() {
    for (titles, ids, expected) in [
        (["Box", "Other set"], ["unknown", "unknown"], 2),
        (["Box", "Box"], ["unknown", "invalid"], 0),
    ] {
        let mut first = disc("/music/First copy/01.flac", "1", "2");
        let mut second = disc("/music/Second copy/01.flac", "2", "2");
        for (file, title, id) in [
            (&mut first, titles[0], ids[0]),
            (&mut second, titles[1], ids[1]),
        ] {
            file.tags.fields.remove("album");
            file.tags.insert("album", title);
            file.tags.insert("musicbrainz_albumid", id);
        }
        let catalog = model::build(vec![first, second], vec!["/music".into()], 0, &[]);
        assert_eq!(catalog.releases.len(), 2);
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(
            count(&issues, IssueKind::IncompleteAlbum),
            expected,
            "{issues:?}"
        );
    }
}

#[test]
fn folder_fallback_requires_the_same_album_title_and_a_known_album_artist() {
    use crate::sources::Sources;

    for (titles, compilation, expected) in [
        (["!!!", "???"], false, 2),
        (["!!!", "!!!"], false, 0),
        (["Summer Hits", "Summer Hits"], true, 2),
    ] {
        let mut first = disc("/music/First copy/01.flac", "1", "2");
        let mut second = disc("/music/Second copy/01.flac", "2", "2");
        for (file, title) in [(&mut first, titles[0]), (&mut second, titles[1])] {
            file.tags.fields.remove("album");
            file.tags.insert("album", title);
            if compilation {
                file.tags.insert("compilation", "1");
            }
        }
        let catalog = model::build(vec![first, second], vec!["/music".into()], 0, &[]);
        assert_eq!(catalog.releases.len(), 2);
        let issues = diagnose(&catalog, &Sources::default());
        let missing: Vec<_> = issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
            .collect();
        assert_eq!(missing.len(), expected, "{titles:?}: {missing:?}");
        if expected > 0 {
            assert_eq!(
                missing[0].detail,
                format!("\"{}\": missing disc 2 of 2", titles[0])
            );
            assert_eq!(
                missing[1].detail,
                format!("\"{}\": missing disc 1 of 2", titles[1])
            );
        }
    }
}

#[test]
fn detects_an_incomplete_album() {
    let track = |n: &'static str| {
        vec![
            ("title", "T"),
            ("artist", "A"),
            ("album", "Album"),
            ("date", "1990"),
            ("tracknumber", n),
        ]
    };
    let c = model::build(
        vec![
            file("/m/a/01.flac", &track("1"), Some(1000), "flac"),
            file("/m/a/03.flac", &track("3"), Some(2000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&c, &crate::sources::Sources::default());
    let gap = issues
        .iter()
        .find(|i| i.kind == IssueKind::IncompleteAlbum)
        .unwrap();
    assert!(gap.detail.contains('2'), "detail: {}", gap.detail);
}

#[test]
fn incomplete_discs_account_for_tracks_without_a_number() {
    let make_track = |path, title, number: Option<&str>, total: Option<&str>| {
        let mut fields = vec![("title", title), ("artist", "A"), ("album", "Album")];
        fields.extend(number.map(|n| ("tracknumber", n)));
        fields.extend(total.map(|n| ("tracktotal", n)));
        file(path, &fields, Some(1000), "flac")
    };
    let first = make_track("/m/a/alpha.flac", "Alpha", Some("1"), None);
    let third = make_track("/m/a/gamma.flac", "Gamma", Some("3"), None);
    for (numbered, total, expected) in [
        (vec![first.clone(), third], "3", None),
        (vec![first], "4", Some("at least 2 missing tracks")),
        (vec![], "2", Some("at least 1 missing track")),
    ] {
        let mut files = numbered;
        files.push(make_track("/m/a/beta.flac", "Beta", None, Some(total)));
        let catalog = model::build(files, vec!["/m".into()], 0, &[]);
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(count(&issues, IssueKind::MissingTrackNumber), 1);
        let gaps: Vec<_> = issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
            .collect();
        assert_eq!(gaps.len(), usize::from(expected.is_some()));
        if let Some(text) = expected {
            assert!(gaps[0].detail.contains(text), "{}", gaps[0].detail);
        }
    }
}

#[test]
fn a_missing_track_warning_lists_only_files_on_the_affected_disc() {
    let first = "/m/Box/Disc 1/01.flac";
    let other = "/m/Box/Disc 1/closing.flac";
    for (number, expected) in [
        (Some("3"), "disc 1: missing tracks 2"),
        (None, "disc 1: at least 1 missing track"),
    ] {
        let mut first_track = disc(first, "1", "2");
        first_track.tags.fields.remove("tracktotal");
        first_track.tags.insert("tracktotal", "3");
        let mut other_track = disc(other, "1", "2");
        other_track.tags.fields.remove("tracknumber");
        if let Some(number) = number {
            other_track.tags.insert("tracknumber", number);
        }
        let catalog = model::build(
            vec![
                first_track,
                other_track,
                disc("/m/Box/Disc 2/01.flac", "2", "2"),
            ],
            vec!["/m".into()],
            0,
            &[],
        );
        assert_eq!(catalog.releases.len(), 1);
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(count(&issues, IssueKind::IncompleteAlbum), 1, "{issues:?}");
        let missing = issues
            .iter()
            .find(|i| i.kind == IssueKind::IncompleteAlbum)
            .unwrap();
        assert!(missing.detail.contains(expected), "{missing:?}");
        assert_eq!(missing.files, [first, other]);
    }
}

#[test]
fn detects_mixed_quality() {
    let track = |n: &'static str| {
        vec![
            ("title", "T"),
            ("artist", "A"),
            ("album", "Album"),
            ("date", "1990"),
            ("tracknumber", n),
        ]
    };
    let c = model::build(
        vec![
            file("/m/a/01.flac", &track("1"), Some(1000), "flac"),
            file("/m/a/02.mp3", &track("2"), Some(2000), "mp3"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(
        count(
            &diagnose(&c, &crate::sources::Sources::default()),
            IssueKind::MixedQuality
        ),
        1
    );
}

#[test]
fn an_unknown_codec_is_not_a_second_format_in_an_album() {
    let first = file(
        "/m/a/01.flac",
        &[("title", "One"), ("album", "Album"), ("artist", "A")],
        Some(1000),
        "flac",
    );
    let mut second = file(
        "/m/a/02.flac",
        &[("title", "Two"), ("album", "Album"), ("artist", "A")],
        Some(2000),
        "",
    );
    for (container, codec, rate, expected) in [
        ("flac", "", None, None),
        ("flac", "", Some(48_000), Some("sample rates: 44100, 48000")),
        ("wav", " WAV_0xFFFE ", Some(44_100), None),
        (
            "wav",
            "wav_0xfffe",
            Some(48_000),
            Some("sample rates: 44100, 48000"),
        ),
        ("mp4", "zzzz", Some(44_100), None),
        ("mp4", "aac", Some(44_100), Some("codecs: aac, flac")),
    ] {
        second.tags.properties.container = container.into();
        second.tags.properties.codec = codec.into();
        second.tags.properties.sample_rate = rate;
        let catalog = model::build(
            vec![first.clone(), second.clone()],
            vec!["/m".into()],
            0,
            &[],
        );
        assert_eq!(catalog.releases.len(), 1);
        let issues = diagnose(&catalog, &Default::default());
        let mixed: Vec<_> = issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::MixedQuality)
            .collect();
        assert_eq!(
            mixed.len(),
            usize::from(expected.is_some()),
            "{codec:?}: {mixed:?}"
        );
        if let Some(expected) = expected {
            assert_eq!(mixed[0].detail, format!("\"Album\" — {expected}"));
        }
    }
}

#[test]
fn mixed_quality_uses_only_distinct_codec_names_and_positive_sample_rates() {
    let first = file(
        "/m/a/01.flac",
        &[("title", "One"), ("album", "Album"), ("artist", "A")],
        Some(1000),
        "flac",
    );
    let mut failures = Vec::new();
    for (codec, rate, expected) in [
        ("flac", 0, None),
        (" FLAC ", 44_100, None),
        (" FLAC ", 48_000, Some("sample rates: 44100, 48000")),
        (" PCM ", 0, Some("codecs: flac, pcm")),
    ] {
        let mut second = file(
            "/m/a/02.flac",
            &[("title", "Two"), ("album", "Album"), ("artist", "A")],
            Some(2000),
            codec,
        );
        second.tags.properties.sample_rate = Some(rate);
        let catalog = model::build(vec![first.clone(), second], vec!["/m".into()], 0, &[]);
        let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
        let issues = diagnose(&retained, &crate::sources::Sources::default());
        let mixed: Vec<_> = issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::MixedQuality)
            .map(|issue| issue.detail.as_str())
            .collect();
        if mixed.len() != usize::from(expected.is_some())
            || expected.is_some_and(|detail| mixed != [format!("\"Album\" — {detail}")])
        {
            failures.push(format!("{codec:?} at {rate} Hz: {mixed:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn healthy_library_reports_nothing() {
    let track = |title: &'static str, n: &'static str| {
        vec![
            ("title", title),
            ("artist", "A"),
            ("album", "Album"),
            ("date", "1990"),
            ("tracknumber", n),
        ]
    };
    let mut a = file("/m/a/01.flac", &track("Overture", "1"), Some(1000), "flac");
    let mut b = file("/m/a/02.flac", &track("Finale", "2"), Some(2000), "flac");
    a.tags.has_embedded_art = true;
    b.tags.has_embedded_art = true;
    let c = model::build(vec![a, b], vec!["/m".into()], 0, &[]);
    assert!(
        diagnose(&c, &crate::sources::Sources::default()).is_empty(),
        "got: {:?}",
        diagnose(&c, &crate::sources::Sources::default())
    );
}

#[test]
fn two_identical_tracks_are_not_silently_ignored() {
    // Two genuinely identical tracks must be reported — as tracks, or as
    // the album that holds them, but never passed over.
    let fields = vec![
        ("title", "Intro"),
        ("artist", "A"),
        ("album", "Album"),
        ("date", "1990"),
    ];
    let c = model::build(
        vec![
            file("/m/a/01.flac", &fields, Some(30_000), "flac"),
            file("/m/b/01.flac", &fields, Some(30_500), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&c, &crate::sources::Sources::default());
    let reported =
        count(&issues, IssueKind::DuplicateTrack) + count(&issues, IssueKind::DuplicateAlbum);
    assert_eq!(reported, 1, "reported once, one way or the other");
    assert!(
        issues
            .iter()
            .filter(|i| matches!(
                i.kind,
                IssueKind::DuplicateTrack | IssueKind::DuplicateAlbum
            ))
            .any(|i| i.files.len() == 2),
        "both copies are named"
    );
}

/// Builds a healthy one-file catalog to hang an imported analysis on.
fn catalog_of_one() -> Catalog {
    let fields = vec![
        ("title", "Intro"),
        ("artist", "A"),
        ("album", "Album"),
        ("date", "1990"),
    ];
    let mut f = file("/m/a/01.flac", &fields, Some(30_000), "flac");
    f.tags.has_embedded_art = true;
    model::build(vec![f], vec!["/m".into()], 0, &[])
}

#[test]
fn empty_or_invalid_cached_paths_do_not_count_as_cover_art() {
    let mut catalog = catalog_of_one();
    for (path, embedded, expected) in [
        ("", false, false),
        (" \t", false, false),
        ("/m/\0cover.jpg", false, false),
        ("/m/cover.jpg", false, true),
        ("", true, true),
    ] {
        catalog.releases[0].cover_path = Some(path.into());
        catalog.files[0].has_embedded_art = embedded;
        let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
        let issues = diagnose(&retained, &Default::default());
        assert_eq!(
            count(&issues, IssueKind::MissingCover),
            usize::from(!expected),
            "{path:?}"
        );
        assert_eq!(
            crate::stats::compute(&retained).cover_ratio,
            if expected { 1.0 } else { 0.0 }
        );
    }
}

fn analysis_of(c: &Catalog) -> crate::analysis::FileAnalysis {
    let f = &c.files[0];
    crate::analysis::FileAnalysis {
        path: f.path.clone(),
        source: "flaccompagnon".into(),
        source_version: 1,
        size_bytes: f.size,
        modified_unix: f.mtime,
        ..Default::default()
    }
}

#[test]
fn a_failed_md5_is_an_error_even_when_the_checksums_passed() {
    // The MD5 is stored outside the encoded frames. It can differ while
    // all encoded frames still match their checksums.
    let mut c = catalog_of_one();
    c.files[0].integrity = Some(IntegrityRecord {
        verdict: crate::audit::integrity::Verdict::Intact,
        method: crate::audit::integrity::FLAC_METHOD.into(),
        checked_at: 0,
    });
    c.analyses.push(crate::analysis::FileAnalysis {
        md5_state: Some("Mismatch".into()),
        ..analysis_of(&c)
    });

    let issues = diagnose(&c, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::Md5Mismatch), 1);
    let issue = issues
        .iter()
        .find(|i| i.kind == IssueKind::Md5Mismatch)
        .unwrap();
    assert_eq!(issue.kind.severity(), Severity::Error);
    assert!(
        issue.detail.contains("FLAC frame checksums passed"),
        "the report retains both results: {}",
        issue.detail
    );
    assert!(!issue.detail.contains("re-encoded"), "{}", issue.detail);
    assert!(
        issue.detail.contains("flaccompagnon"),
        "and attributed: {}",
        issue.detail
    );
}

#[test]
fn an_imported_verdict_dies_with_the_bytes_it_was_reached_on() {
    let mut c = catalog_of_one();
    let stale = crate::analysis::FileAnalysis {
        md5_state: Some("Mismatch".into()),
        transcoding: Some("detected".into()),
        size_bytes: c.files[0].size + 1,
        ..analysis_of(&c)
    };
    c.analyses.push(stale);
    let issues = diagnose(&c, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::Md5Mismatch), 0);
}

#[test]
fn superseded_md5_results_do_not_override_newer_results_from_the_same_source() {
    let mut catalog = catalog_of_one();
    let current = crate::analysis::FileAnalysis {
        result_at_ns: 20,
        md5_state: Some("Match".into()),
        ..analysis_of(&catalog)
    };
    catalog.analyses = vec![
        current.clone(),
        crate::analysis::FileAnalysis {
            result_at_ns: 10,
            md5_state: Some("Mismatch".into()),
            ..current.clone()
        },
        crate::analysis::FileAnalysis {
            result_at_ns: 30,
            size_bytes: catalog.files[0].size + 1,
            md5_state: Some("Mismatch".into()),
            ..current.clone()
        },
        crate::analysis::FileAnalysis {
            source: "other-tool".into(),
            md5_state: Some("Mismatch".into()),
            ..current
        },
    ];
    let stored = catalog.analyses.clone();
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert_eq!(count(&issues, IssueKind::Md5Mismatch), 1);
    let issue = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::Md5Mismatch)
        .unwrap();
    assert!(issue.detail.starts_with("other-tool "));
    assert_eq!(catalog.analyses, stored);
}

#[test]
fn a_spectral_verdict_is_stored_and_never_reported() {
    // The three detections another tool makes from the spectrum —
    // transcoding, upscaling, upsampling — are read, kept, and said
    // nowhere. They are heuristics whose own author hedges them ("could be
    // a naturally dark master"), and a report that restates a hedge as a
    // warning of its own has stopped describing the library and started
    // arguing about it. The measurements behind them stay on the file's
    // page, attributed, where the person who ran the tool can read them.
    let mut c = catalog_of_one();
    c.analyses.push(crate::analysis::FileAnalysis {
        transcoding: Some("detected".into()),
        upscaling: Some(true),
        upsampling: Some(true),
        detail: Some("cut at 16 kHz".into()),
        ..analysis_of(&c)
    });
    let issues = diagnose(&c, &crate::sources::Sources::default());
    assert!(
        issues.iter().all(|i| !i.detail.contains("cut at 16 kHz")),
        "no line may carry the verdict: {issues:#?}"
    );
    for word in ["transcod", "upscal", "upsampl", "lossy"] {
        assert!(
            issues.iter().all(|i| !i.detail.contains(word)),
            "\"{word}\" must not appear in the report: {issues:#?}"
        );
    }
    // And the record itself is untouched, so the day the tool is trusted
    // the display is all there is to write back.
    assert!(c.analyses[0].suspect_encoding(), "still stored, still true");
}

#[test]
fn an_analysis_of_a_file_the_catalog_does_not_hold_is_not_a_problem() {
    // It is waiting for its folder to be scanned, which is not a defect in
    // the library and must not be reported as one.
    let mut c = catalog_of_one();
    c.analyses.push(crate::analysis::FileAnalysis {
        path: "/elsewhere/never scanned.flac".into(),
        source: "flaccompagnon".into(),
        md5_state: Some("Mismatch".into()),
        transcoding: Some("detected".into()),
        ..Default::default()
    });
    assert!(
        diagnose(&c, &crate::sources::Sources::default()).is_empty(),
        "got: {:?}",
        diagnose(&c, &crate::sources::Sources::default())
    );
    assert_eq!(c.pending_analyses(), 1, "but it is counted as waiting");
}

#[test]
fn a_clean_analysis_adds_nothing_to_report() {
    let mut c = catalog_of_one();
    c.analyses.push(crate::analysis::FileAnalysis {
        md5_state: Some("Match".into()),
        transcoding: Some("none".into()),
        upscaling: Some(false),
        upsampling: Some(false),
        ..analysis_of(&c)
    });
    assert!(
        diagnose(&c, &crate::sources::Sources::default()).is_empty(),
        "got: {:?}",
        diagnose(&c, &crate::sources::Sources::default())
    );
}

#[test]
fn matching_fingerprints_are_reported_as_acoustic_evidence_only() {
    let mut catalog = model::build(
        vec![
            file(
                "/m/Miles/01.flac",
                &[
                    ("title", "So What"),
                    ("artist", "Miles Davis"),
                    ("album", "Kind of Blue"),
                ],
                Some(545_000),
                "flac",
            ),
            file(
                "/m/Rip/track03.flac",
                &[("title", "Track 03"), ("album", "Unknown")],
                Some(550_000),
                "flac",
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let print = crate::fingerprint::Fingerprint {
        data: "AQAAcxUmUaEk".to_string(),
        seconds: 545,
    };
    catalog.files[0].fingerprint = Some(print.clone());
    catalog.files[1].fingerprint = Some(crate::fingerprint::Fingerprint {
        seconds: 550,
        ..print
    });

    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    let same: Vec<&Issue> = issues
        .iter()
        .filter(|i| i.kind == IssueKind::SameAudio)
        .collect();
    assert_eq!(same.len(), 1, "one report for the pair, not one each");
    assert_eq!(same[0].files.len(), 2);
    assert!(
        same[0]
            .detail
            .contains("2 files share an acoustic fingerprint")
    );
    assert!(same[0].detail.contains("Confirm file or PCM equality"));
    assert!(!same[0].detail.contains("recoverable"));
    assert_eq!(
        IssueKind::SameAudio.label(),
        "matching acoustic fingerprint"
    );
}

#[test]
fn blank_retained_fingerprints_cannot_suggest_acoustic_duplicates() {
    let mut catalog = model::build(
        (0..4)
            .map(|index| file(&format!("/m/{index}.flac"), &[], Some(30_000), "flac"))
            .collect(),
        vec!["/m".into()],
        0,
        &[],
    );
    for (file, data) in
        catalog
            .files
            .iter_mut()
            .zip([" \t", " \t", " AQAAcxUmUaEk ", "AQAAcxUmUaEk"])
    {
        file.mtime = 1;
        file.fingerprint = Some(crate::fingerprint::Fingerprint {
            data: data.into(),
            seconds: 30,
        });
    }
    // Also cover the in-memory detector before the storage reader removes blanks.
    assert_eq!(
        acoustic_groups(&catalog)
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        ["AQAAcxUmUaEk"]
    );
    let saved = crate::conclusions::Conclusions::from_catalog(&catalog);
    let held = crate::conclusions::from_json(&crate::conclusions::to_json(&saved)).unwrap();
    held.attach_files(&mut catalog);
    assert!(
        catalog.files[..2]
            .iter()
            .all(|file| file.fingerprint.is_none())
    );
    assert_eq!(
        catalog.files[2].fingerprint.as_ref().unwrap().data,
        " AQAAcxUmUaEk "
    );

    let groups = acoustic_groups(&catalog);
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups["AQAAcxUmUaEk"]
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["/m/2.flac", "/m/3.flac"]
    );
    let issues = diagnose(&catalog, &Default::default());
    let matching: Vec<_> = issues
        .iter()
        .filter(|issue| issue.kind == IssueKind::SameAudio)
        .collect();
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].files, ["/m/2.flac", "/m/3.flac"]);
}

#[test]
fn a_library_nobody_has_fingerprinted_reports_no_identical_audio() {
    // A silence, not a clean bill of health — and it must not be reported as
    // one. Only files that have been fingerprinted take part.
    let catalog = model::build(
        vec![file(
            "/m/Miles/01.flac",
            &[("title", "So What"), ("artist", "Miles Davis")],
            Some(545_000),
            "flac",
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    assert!(!issues.iter().any(|i| i.kind == IssueKind::SameAudio));
}

/// A shelf of tracks, each `(path, artist, album artist, album, identifier)`.
///
/// The album artist is spelt out rather than taken from the track artist,
/// because whether two spellings share a *release* is the whole question in
/// one of these tests, and a release is keyed on its album artist: a fixture
/// that filed each spelling under its own album would answer that question by
/// construction.
fn shelf(rows: &[(&str, &str, &str, &str, Option<&str>)]) -> Catalog {
    let files = rows
        .iter()
        .map(|(path, artist, album_artist, album, mbid)| {
            let mut fields = vec![
                ("artist", *artist),
                ("albumartist", *album_artist),
                ("album", *album),
                ("title", *path),
            ];
            if let Some(id) = mbid {
                fields.push(("musicbrainz_artistid", id));
            }
            file(path, &fields, Some(180_000), "flac")
        })
        .collect();
    model::build(files, vec!["/m".into()], 0, &[])
}

fn suggestions(catalog: &Catalog) -> Vec<String> {
    diagnose(catalog, &crate::sources::Sources::default())
        .into_iter()
        .filter(|i| i.kind == IssueKind::SameArtistMaybe)
        .map(|i| i.detail)
        .collect()
}

#[test]
fn an_initial_standing_for_a_first_name_is_worth_asking_about() {
    // The case this exists for. Nothing outside the owner of the disk can know
    // the answer, so the pair is put in front of them with the command that
    // acts on it — and nothing here acts on anything.
    let found = suggestions(&shelf(&[
        (
            "/m/a/1.flac",
            "Ozzy Osbourne",
            "Ozzy Osbourne",
            "Blizzard of Ozz",
            None,
        ),
        (
            "/m/b/1.flac",
            "O. Osbourne",
            "O. Osbourne",
            "Bark at the Moon",
            None,
        ),
    ]));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("O. Osbourne"), "{found:?}");
    assert!(found[0].contains("Ozzy Osbourne"), "{found:?}");
    assert!(
        found[0].contains("aede merge -- 'O. Osbourne' 'Ozzy Osbourne'"),
        "the shorter spelling gives way, and the line is the command: {found:?}"
    );
}

#[test]
fn artist_initials_must_identify_one_consistently_shorter_spelling() {
    for (name, variant, expect_match) in [
        ("Johnny Robert Smith", "J. R. Smith", true),
        ("Johnny R. Smith", "J. Robert Smith", false),
        ("Johnny Smith", "Johnny S.", false),
    ] {
        let issues = suggestions(&shelf(&[
            ("/m/a/1.flac", name, name, "First release", None),
            ("/m/b/1.flac", variant, variant, "Second release", None),
        ]));
        if expect_match {
            assert_eq!(issues.len(), 1, "{issues:?}");
            assert!(issues[0].contains(&format!("aede merge -- '{variant}' '{name}'")));
        } else {
            assert!(issues.is_empty(), "{issues:?}");
        }
    }
}

#[test]
fn merge_suggestions_keep_quoted_and_option_like_artist_names_as_arguments() {
    let short = "-O. D'Arcy";
    let full = "\"Orla\" D'Arcy";
    let tagged_short = "O. D'Arcy";
    let mut catalog = shelf(&[
        (
            "/m/A/1.flac",
            tagged_short,
            tagged_short,
            "First release",
            None,
        ),
        ("/m/B/1.flac", full, full, "Second release", None),
    ]);
    // The tag splitter removes boundary punctuation. Use a retained display
    // name to exercise the exact arguments that doctor reads from the catalogue.
    catalog
        .artists
        .iter_mut()
        .find(|artist| artist.name == tagged_short)
        .unwrap()
        .name = short.into();
    let issues = suggestions(&catalog);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(
        issues[0].contains(r#"aede merge -- '-O. D'\''Arcy' '"Orla" D'\''Arcy'"#),
        "{issues:?}"
    );
}

#[test]
fn two_identifiers_are_never_suggested_however_alike_the_names() {
    // The fault the whole approach exists to avoid, in the one place where a
    // resemblance is allowed to be reported at all. Two identifiers are two
    // people, said so by the only authority on the question.
    let found = suggestions(&shelf(&[
        (
            "/m/a/1.flac",
            "A. Young",
            "A. Young",
            "Back in Black",
            Some("angus"),
        ),
        (
            "/m/b/1.flac",
            "Angus Young",
            "Angus Young",
            "Solo",
            Some("neil"),
        ),
    ]));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn existing_artist_rows_compare_uuid_casing_but_keep_opaque_ids_literal() {
    let mut catalog = shelf(&[
        ("/m/a/1.flac", "A. Young", "A. Young", "First release", None),
        (
            "/m/b/1.flac",
            "Angus Young",
            "Angus Young",
            "Second release",
            None,
        ),
    ]);
    assert_eq!(catalog.artists.len(), 2);
    for (short, full, expected) in [
        (
            "acdd7f1e-cb5e-44cf-ac24-9745f65c8882",
            "ACDD7F1E-CB5E-44CF-AC24-9745F65C8882",
            1,
        ),
        ("opaque-artist-id", "OPAQUE-ARTIST-ID", 0),
    ] {
        // Old snapshots can retain two rows that a current scan would merge.
        for artist in &mut catalog.artists {
            let id = if artist.name == "A. Young" {
                short
            } else {
                full
            };
            artist.mbid = Some(id.into());
        }
        let found = suggestions(&catalog);
        assert_eq!(found.len(), expected, "{found:?}");
    }
}

#[test]
fn a_dropped_first_name_is_only_suggested_when_an_album_says_so() {
    // Whole words, never a substring — a substring match merges `Young` into
    // everybody — and even then far too loose to report on its own. The
    // corroboration is a shared release: two people differing by a dropped
    // first name who appear on one record are one person tagged twice.
    let apart = suggestions(&shelf(&[
        (
            "/m/a/1.flac",
            "Ozzy Osbourne",
            "Ozzy Osbourne",
            "Blizzard of Ozz",
            None,
        ),
        (
            "/m/b/1.flac",
            "Osbourne",
            "Osbourne",
            "Some Other Record",
            None,
        ),
    ]));
    assert!(apart.is_empty(), "nothing ties them together: {apart:?}");

    // One album, signed by the full name, one of whose tracks is credited to
    // the short one — which is what a half-retagged rip actually looks like.
    let together = suggestions(&shelf(&[
        (
            "/m/a/1.flac",
            "Ozzy Osbourne",
            "Ozzy Osbourne",
            "Blizzard of Ozz",
            None,
        ),
        (
            "/m/a/2.flac",
            "Osbourne",
            "Ozzy Osbourne",
            "Blizzard of Ozz",
            None,
        ),
    ]));
    assert_eq!(together.len(), 1, "{together:?}");
    assert!(
        together[0].contains("without its first name"),
        "{together:?}"
    );
}

#[test]
fn two_people_who_merely_share_a_surname_are_left_alone() {
    // Angus Young and Neil Young, on one compilation, with nothing to tell
    // them apart but the names. Neither is the other abbreviated and neither
    // is the other shortened, so nothing is said — which is the correct
    // answer, and the reason the rules are shaped word by word.
    let found = suggestions(&shelf(&[
        (
            "/m/a/1.flac",
            "Angus Young",
            "Various Artists",
            "A Compilation",
            None,
        ),
        (
            "/m/a/2.flac",
            "Neil Young",
            "Various Artists",
            "A Compilation",
            None,
        ),
    ]));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_pair_the_scan_already_merged_is_never_suggested() {
    // Two spellings under one identifier are one row by the time this runs, so
    // there is nothing left to suggest. A report that repeated the merge it
    // had just performed would teach the reader to ignore it.
    let catalog = shelf(&[
        (
            "/m/a/1.flac",
            "Ozzy Osbourne",
            "Ozzy Osbourne",
            "Blizzard of Ozz",
            Some("ozzy"),
        ),
        (
            "/m/b/1.flac",
            "O. Osbourne",
            "O. Osbourne",
            "Bark at the Moon",
            Some("ozzy"),
        ),
    ]);
    assert_eq!(catalog.artists.len(), 1, "the scan merged them");
    assert!(suggestions(&catalog).is_empty());
}

#[test]
fn m0_audit_duplicate_diagnostics_use_selected_member_tags_without_container_fallback() {
    let image = |container_tags: bool| {
        let fields = if container_tags {
            vec![("title", "Container song"), ("artist", "Container artist")]
        } else {
            Vec::new()
        };
        let mut physical = file("/music/z-disc.iso", &fields, None, "data-image");
        physical.size = 20_000_000;
        physical.tags.properties.container = "iso".into();
        physical.tags.data_image = Some(crate::data_image::Metadata {
            filesystem: "iso9660".into(),
            entries: [
                ("A/01.flac", "First song", "First artist", "Album A", 1000),
                ("B/01.flac", "Second song", "Second artist", "Album B", 1100),
            ]
            .into_iter()
            .map(|(path, title, artist, album, duration)| {
                let mut tags = file(
                    path,
                    &[
                        ("title", title),
                        ("artist", artist),
                        ("album", album),
                        ("tracknumber", "1"),
                    ],
                    Some(duration),
                    "flac",
                )
                .tags;
                tags.properties.container = "flac".into();
                tags.properties.channels = Some(2);
                tags.properties.bit_depth = Some(16);
                crate::data_image::Entry {
                    chapter: None,
                    path: path.into(),
                    size: 1000,
                    tags,
                    cue: None,
                }
            })
            .collect(),
        });
        physical
    };
    let directory = crate::store_lock::test_support::Directory::new("doctor_member_duplicates");
    let mut failures = Vec::new();
    for with_copy in [false, true] {
        let mut scanned = vec![image(!with_copy)];
        if with_copy {
            let mut copy = file(
                "/music/a-copy.flac",
                &[
                    ("title", "First song"),
                    ("artist", "First artist"),
                    ("album", "Separate edition"),
                ],
                Some(1000),
                "flac",
            );
            copy.size = 1_000_000;
            scanned.push(copy);
        }
        let catalog = model::build(scanned, vec!["/music".into()], 100, &[]);
        assert_eq!(catalog.files.len(), if with_copy { 2 } else { 1 });
        assert_eq!(catalog.tracks.len(), if with_copy { 3 } else { 2 });
        assert_eq!(catalog.releases.len(), if with_copy { 3 } else { 2 });
        let json = crate::store::from_json(&crate::store::to_json(&catalog))
            .expect("the member selections and their inverse links must be valid");
        let folder = directory
            .path()
            .join(if with_copy { "copy" } else { "distinct" });
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join(crate::store::sqlite::FILE);
        crate::store::save_catalog_only(&catalog, &path).unwrap();
        let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        for (phase, catalog) in [("built", &catalog), ("JSON", &json), ("SQLite", &sqlite)] {
            let issues = diagnose(catalog, &crate::sources::Sources::default());
            let duplicates: Vec<_> = issues
                .iter()
                .filter(|row| row.kind == IssueKind::DuplicateTrack)
                .collect();
            if !with_copy {
                if !duplicates.is_empty() {
                    failures.push(format!("{phase}: different members inherited a duplicate from their container: {duplicates:?}"));
                }
            } else if duplicates.len() != 1 {
                failures.push(format!(
                    "{phase}: a member's real ordinary copy was not found: {duplicates:?}"
                ));
            } else {
                let row = duplicates[0];
                if row.files != ["/music/a-copy.flac", "/music/z-disc.iso"]
                    || !row.detail.contains("\"first song\" by \"first artist\"")
                    || !(row.detail.ends_with("(0 B recoverable)")
                        || row.detail.ends_with("(1.0 MB recoverable)"))
                {
                    failures.push(format!("{phase}: the selected programme must retain its identity without claiming the shared ISO is disposable: {row:?}"));
                }
            }
        }
    }
    let mut repeated = image(false);
    let entries = &mut repeated.tags.data_image.as_mut().unwrap().entries;
    entries[1].tags = entries[0].tags.clone();
    entries[1]
        .tags
        .fields
        .insert("tracknumber".into(), vec!["2".into()]);
    let catalog = model::build(vec![repeated], vec!["/music".into()], 100, &[]);
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    let repeated = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::DuplicateTrack)
        .expect("the image contains two placements of the same tagged track");
    assert_eq!(repeated.files, ["/music/z-disc.iso"]);
    assert!(repeated.detail.contains("present 2 times"));

    for mixed_codecs in [false, true] {
        let mut physical = image(false);
        let entries = &mut physical.tags.data_image.as_mut().unwrap().entries;
        entries.clear();
        for folder in ["A", "B"] {
            let codec = if mixed_codecs && folder == "B" {
                "mp3"
            } else {
                "flac"
            };
            for number in [1_u32, 2] {
                let mut tags = file(
                    "member",
                    &[
                        ("title", &format!("Shared song {number}")),
                        ("artist", "Shared artist"),
                        ("albumartist", "Shared artist"),
                        ("album", "Shared album"),
                        ("tracknumber", &number.to_string()),
                    ],
                    Some(1000 + u64::from(number) * 100),
                    codec,
                )
                .tags;
                tags.properties.container = codec.into();
                tags.properties.channels = Some(2);
                tags.properties.bit_depth = (codec == "flac").then_some(16);
                tags.properties.bitrate_kbps = (codec == "mp3").then_some(320);
                entries.push(crate::data_image::Entry {
                    chapter: None,
                    path: format!("{folder}/0{number}.{codec}"),
                    size: 1000,
                    tags,
                    cue: None,
                });
            }
        }
        // This unrelated member prevents deleting the physical ISO to retire either edition.
        let unique = image(false).tags.data_image.unwrap().entries.pop().unwrap();
        entries.push(crate::data_image::Entry {
            path: "C/unique.flac".into(),
            ..unique
        });
        let catalog = model::build(vec![physical], vec!["/music".into()], 100, &[]);
        assert_eq!(catalog.files.len(), 1);
        assert_eq!(catalog.tracks.len(), 5);
        assert_eq!(catalog.releases.len(), 3);
        let json = crate::store::from_json(&crate::store::to_json(&catalog))
            .expect("both member editions and the unrelated programme must remain valid");
        let folder = directory.path().join(if mixed_codecs {
            "other_editions"
        } else {
            "duplicate_editions"
        });
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join(crate::store::sqlite::FILE);
        crate::store::save_catalog_only(&catalog, &path).unwrap();
        let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        let legacy = mixed_codecs.then(|| {
            let mut document = crate::store::to_json(&catalog);
            document.set("relation_rules", 5_u32.into());
            let mut relations = document.get("relation").unwrap().as_arr().unwrap().to_vec();
            for relation in &mut relations {
                if relation.field_str("kind").as_deref() == Some(model::OTHER_EDITION) {
                    relation.set("kind", model::DUPLICATE.into());
                }
            }
            assert_eq!(
                relations
                    .iter()
                    .filter(|row| row.field_str("kind").as_deref() == Some(model::DUPLICATE))
                    .count(),
                2,
                "the retained version-5 snapshot contains the old symmetric misclassification"
            );
            document.set("relation", crate::json::Json::Arr(relations));
            crate::store::from_json(&document)
                .expect("an old inferred relation must remain rebuildable without rescanning")
        });
        let mut profiles = vec![("built", &catalog), ("JSON", &json), ("SQLite", &sqlite)];
        if let Some(legacy) = &legacy {
            profiles.push(("legacy JSON relation rules 5", legacy));
        }
        for (phase, catalog) in profiles {
            let issues = diagnose(catalog, &crate::sources::Sources::default());
            let duplicate: Vec<_> = issues
                .iter()
                .filter(|row| row.kind == IssueKind::DuplicateAlbum)
                .collect();
            let other: Vec<_> = issues
                .iter()
                .filter(|row| row.kind == IssueKind::OtherEdition)
                .collect();
            if mixed_codecs {
                if !duplicate.is_empty() || other.len() != 1 {
                    failures.push(format!("{phase}: FLAC/MP3 member editions must remain distinct qualities: {issues:?}"));
                } else if !other[0].detail.contains("FLAC 16/44.1")
                    || !other[0].detail.contains("MP3 320")
                    || other[0].detail.contains("DATA-IMAGE")
                {
                    failures.push(format!(
                        "{phase}: edition qualities must describe their selected members: {:?}",
                        other[0]
                    ));
                }
            } else if duplicate.len() != 1
                || !other.is_empty()
                || !duplicate[0].detail.ends_with("(0 B recoverable)")
            {
                failures.push(format!("{phase}: repeated member editions cannot make their shared physical ISO disposable: {issues:?}"));
            }
            if count(&issues, IssueKind::DuplicateTrack) != 0 {
                failures.push(format!("{phase}: the edition-level diagnosis must still cover its track duplicates: {issues:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_announced_member_track_totals_do_not_inherit_the_iso_container() {
    fn tags(album: &str, number: &str, codec: &str) -> RawTags {
        let mut tags = RawTags::default();
        for (key, value) in [
            ("artist", "Ensemble"),
            ("album", album),
            ("tracknumber", number),
            ("discnumber", "1/1"),
        ] {
            tags.insert(key, value);
        }
        tags.insert("title", format!("Song {number}"));
        tags.properties = crate::tags::AudioProperties {
            codec: codec.into(),
            container: codec.into(),
            sample_rate: Some(44_100),
            bit_depth: Some(16),
            channels: Some(2),
            duration_ms: Some(1000),
            lossless: true,
            ..Default::default()
        };
        tags
    }
    let scanned = |path: &str, tags: RawTags| ScannedFile {
        path: path.into(),
        size: 10_000_000,
        mtime: 1,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let directory = crate::store_lock::test_support::Directory::new("member_announced_tracks");
    let mut failures = Vec::new();
    for incomplete in [false, true] {
        let total = if incomplete { 3 } else { 2 };
        for container_totals in [false, true] {
            let mut iso_tags = RawTags {
                properties: crate::tags::AudioProperties {
                    codec: "data-image".into(),
                    container: "iso".into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            if container_totals {
                // A container's numbering does not announce a member edition's contents.
                iso_tags.insert("tracknumber", "0/7");
                iso_tags.insert("discnumber", "0/4");
            }
            iso_tags.data_image = Some(crate::data_image::Metadata {
                filesystem: "iso9660".into(),
                entries: (1..=2)
                    .map(|number| crate::data_image::Entry {
                        chapter: None,
                        path: format!("Album/0{number}.flac"),
                        size: 1000,
                        tags: tags("ISO album", &format!("{number}/{total}"), "flac"),
                        cue: None,
                    })
                    .collect(),
            });
            let iso = scanned("/music/disc.iso", iso_tags);
            let mut cue_tags = tags("", &format!("0/{total}"), "ape");
            cue_tags.properties.duration_ms = Some(2000);
            cue_tags.data_image = Some(crate::data_image::Metadata {
                filesystem: crate::cue::FORMAT.into(),
                entries: (1..=2_u8)
                    .map(|number| crate::data_image::Entry {
                        chapter: None,
                        path: format!("cue-track-{number:02}"),
                        size: 10_000_000,
                        // Real CUE admission numbers the child but retains track totals only on the physical APE.
                        tags: tags("CUE album", &number.to_string(), "ape"),
                        cue: Some(crate::cue::Range {
                            sheet: "disc.cue".into(),
                            number,
                            start: u64::from(number - 1) * 44_100,
                            end: u64::from(number) * 44_100,
                        }),
                    })
                    .collect(),
            });
            let cue = scanned("/music/programme.ape", cue_tags);
            let mut files = vec![iso, cue];
            for number in 1..=2 {
                files.push(scanned(
                    &format!("/music/ordinary/0{number}.flac"),
                    tags("Ordinary album", &format!("{number}/{total}"), "flac"),
                ));
            }
            let built = model::build(files, vec!["/music".into()], 100, &[]);
            let json = crate::store::from_json(&crate::store::to_json(&built))
                .expect("the numbered ISO/CUE members and ordinary tracks must form a valid graph");
            let folder = directory.path().join(format!(
                "incomplete-{incomplete}-container-{container_totals}"
            ));
            std::fs::create_dir(&folder).unwrap();
            let path = folder.join(crate::store::sqlite::FILE);
            crate::store::save_catalog_only(&built, &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
            for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
                assert_eq!(
                    (
                        catalog.files.len(),
                        catalog.tracks.len(),
                        catalog.releases.len()
                    ),
                    (4, 6, 3)
                );
                assert!(
                    catalog
                        .tracks
                        .iter()
                        .all(|track| matches!(track.track_no, Some(1 | 2)))
                );
                let mut actual: Vec<_> = diagnose(catalog, &crate::sources::Sources::default())
                    .into_iter()
                    .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
                    .map(|issue| issue.detail)
                    .collect();
                actual.sort();
                let expected: Vec<_> = if incomplete {
                    ["CUE album", "ISO album", "Ordinary album"]
                        .into_iter()
                        .map(|album| format!("\"{album}\" disc 1: missing tracks 3"))
                        .collect()
                } else {
                    Vec::new()
                };
                if actual != expected {
                    failures.push(format!("{phase}, incomplete={incomplete}, container={container_totals}: {actual:?}, expected {expected:?}"));
                }
            }
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_missing_discs_cannot_be_supplied_by_a_different_identified_edition() {
    use crate::{sources::Sources, store};

    const FIRST: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const SECOND: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    const GROUP: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let uppercase = FIRST.to_ascii_uppercase();
    let cases: &[(&str, Option<&str>, Option<&str>, bool)] = &[
        ("legacy separate disc folders", None, None, false),
        ("legacy unidentified second half", Some(FIRST), None, false),
        ("legacy unidentified first half", None, Some(SECOND), false),
        ("same exact edition", Some(FIRST), Some(FIRST), false),
        (
            "same edition UUID casing",
            Some(FIRST),
            Some(uppercase.as_str()),
            false,
        ),
        (
            "different editions in one release group",
            Some(FIRST),
            Some(SECOND),
            true,
        ),
    ];
    let mut failures = Vec::new();
    for (name, first_id, second_id, incomplete) in cases {
        for reverse in [false, true] {
            let mut first = disc("/m/Box CD1/01.flac", "1", "2");
            let mut second = disc("/m/Box CD2/01.flac", "2", "2");
            for (file, id) in [(&mut first, first_id), (&mut second, second_id)] {
                if let Some(id) = id {
                    file.tags.insert("musicbrainz_albumid", *id);
                    file.tags.insert("musicbrainz_releasegroupid", GROUP);
                }
            }
            let mut files = vec![first, second];
            if reverse {
                files.reverse();
            }
            let built = model::build(files, vec!["/m".into()], 42, &[]);
            assert_eq!(
                built.releases.len(),
                2,
                "physical placements remain separate"
            );
            assert_eq!(built.tracks.len(), 2);
            if first_id.is_some() || second_id.is_some() {
                assert_eq!(
                    built.release_groups.len(),
                    1,
                    "a shared album does not merge its editions"
                );
            }
            let raw = store::to_json(&built);
            let json = store::from_json(&raw).expect("ordinary edition metadata is valid");
            assert_eq!(store::to_json(&json), raw);
            let directory =
                crate::store_lock::test_support::Directory::new("doctor_distinct_editions");
            let path = directory.path().join(store::sqlite::FILE);
            store::save_catalog_only(&built, &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let sqlite = store::load_catalog_only(&path).unwrap().unwrap();
            let expected: Vec<(String, Vec<String>)> = if *incomplete {
                vec![
                    (
                        "\"Box\": missing disc 2 of 2".into(),
                        vec!["/m/Box CD1/01.flac".into()],
                    ),
                    (
                        "\"Box\": missing disc 1 of 2".into(),
                        vec!["/m/Box CD2/01.flac".into()],
                    ),
                ]
            } else {
                Vec::new()
            };
            for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
                let actual: Vec<_> = diagnose(catalog, &Sources::default())
                    .into_iter()
                    .filter(|issue| issue.kind == IssueKind::IncompleteAlbum)
                    .map(|issue| (issue.detail, issue.files))
                    .collect();
                if actual != expected {
                    failures.push(format!(
                        "{name}, reverse={reverse}, {phase}: {actual:?}, expected {expected:?}"
                    ));
                }
                assert_eq!(
                    store::to_json(catalog),
                    raw,
                    "diagnosis does not rewrite identities or tags"
                );
            }
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn same_named_disc_folders_cannot_fill_gaps_across_distinct_release_groups() {
    let first_group = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let other_group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let same_group = first_group.to_ascii_uppercase();
    for (second_group, expected) in [
        (None, 0),
        (Some(same_group.as_str()), 0),
        (Some(other_group), 2),
    ] {
        let mut first = disc("/m/Box CD1/01.flac", "1", "2");
        first.tags.insert("musicbrainz_releasegroupid", first_group);
        let mut second = disc("/m/Box CD2/01.flac", "2", "2");
        if let Some(group) = second_group {
            second.tags.insert("musicbrainz_releasegroupid", group);
        }
        let catalog = model::build(vec![first, second], vec!["/m".into()], 0, &[]);
        assert_eq!(catalog.releases.len(), 2);
        let issues = diagnose(&catalog, &crate::sources::Sources::default());
        assert_eq!(
            count(&issues, IssueKind::IncompleteAlbum),
            expected,
            "{issues:?}"
        );
    }
}

#[test]
fn canonical_group_uuids_keep_distinct_disc_sets_and_album_copies_apart() {
    const FIRST: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const SECOND: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    for (second_group, distinct) in [(FIRST, false), (SECOND, true)] {
        for split_discs in [false, true] {
            let (second_disc, total) = if split_discs { ("2", "2") } else { ("1", "1") };
            let mut first = disc("/m/Box A/01.flac", "1", total);
            first.tags.insert("musicbrainz_releasegroupid", FIRST);
            let mut second = disc("/m/Box B/01.flac", second_disc, total);
            second
                .tags
                .insert("musicbrainz_releasegroupid", second_group);
            let mut catalog = model::build(vec![first, second], vec!["/m".into()], 0, &[]);
            assert_eq!(catalog.releases.len(), 2);
            for release in &mut catalog.releases {
                assert!(release.release_group_id.is_some());
                release.release_group_mbid = None;
            }
            let expected = (
                if distinct && split_discs { 2 } else { 0 },
                usize::from(!distinct && !split_discs),
            );
            let findings = |catalog: &Catalog| {
                let issues = diagnose(catalog, &crate::sources::Sources::default());
                (
                    count(&issues, IssueKind::IncompleteAlbum),
                    count(&issues, IssueKind::DuplicateAlbum),
                )
            };
            model::rebuild_relations(&mut catalog);
            assert_eq!(findings(&catalog), expected);

            if distinct && !split_discs {
                // Emulate the link retained by the old inference rule.
                catalog.relations.push(model::Relation {
                    source_kind: model::EntityKind::Release,
                    source_id: catalog.releases[0].id,
                    target_kind: model::EntityKind::Release,
                    target_id: catalog.releases[1].id,
                    kind: model::DUPLICATE.into(),
                    weight: 1,
                    source: "tags".into(),
                });
            }
            let mut portable = crate::store::to_json(&catalog);
            portable.set("relation_rules", 11_u32.into());
            let retained = crate::store::from_json(&portable).unwrap();
            assert_eq!(findings(&retained), expected);
        }
    }
}

/// One recording on a studio album and on a compilation, for each title given.
fn repeated_on(album: &'static str, titles: &[&str]) -> Vec<ScannedFile> {
    titles
        .iter()
        .enumerate()
        .map(|(at, title)| {
            let number = (at + 1).to_string();
            file(
                &format!("/m/{album}/{number}.flac"),
                &[
                    ("title", title),
                    ("artist", "Alice"),
                    ("albumartist", "Alice"),
                    ("album", album),
                    ("date", "1999"),
                    ("tracknumber", &number),
                ],
                Some(200_000 + at as u64 * 10_000),
                "flac",
            )
        })
        .collect()
}

#[test]
fn tracks_shared_by_the_same_albums_are_one_finding() {
    let mut files = repeated_on("Studio", &["One", "Two", "Three", "Four"]);
    files.extend(repeated_on("Best of", &["One", "Two", "Three"]));
    files.extend(repeated_on("Live box", &["Four"]).into_iter().map(|mut f| {
        f.tags.properties.duration_ms = Some(230_000);
        f
    }));
    let catalog = model::build(files, vec!["/m".into()], 0, &[]);
    let found: Vec<_> = diagnose(&catalog, &crate::sources::Sources::default())
        .into_iter()
        .filter(|issue| issue.kind == IssueKind::DuplicateTrack)
        .collect();
    assert_eq!(found.len(), 2, "one per set of albums: {found:?}");
    let pair = found.iter().find(|issue| issue.files.len() == 6).unwrap();
    assert!(pair.detail.contains("3 tracks"), "{}", pair.detail);
    assert!(pair.detail.contains("\"Best of\""), "{}", pair.detail);
    assert!(pair.detail.contains("\"Studio\""), "{}", pair.detail);
    assert_eq!(
        pair.severity(),
        Severity::Info,
        "the same recording on two releases is ordinary"
    );
}

#[test]
fn a_billing_of_several_people_is_not_another_spelling_of_one_of_them() {
    for billing in [
        "Bob, Carol & Alice Smith",
        "Bob & Alice Smith",
        "Bob and Alice Smith",
        "Bob feat. Alice Smith",
        "Bob / Alice Smith",
    ] {
        let found = suggestions(&shelf(&[
            ("/m/a/1.flac", "Alice Smith", "Alice Smith", "Shared", None),
            ("/m/a/2.flac", billing, "Alice Smith", "Shared", None),
        ]));
        assert!(found.is_empty(), "{billing}: {found:?}");
    }
}

#[test]
fn missing_names_are_not_errors_and_a_video_need_not_carry_them() {
    let catalog = model::build(
        vec![
            file("/m/song.flac", &[], Some(1_000), "flac"),
            file("/m/Concert.MKV", &[], Some(1_000), "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let issues = diagnose(&catalog, &crate::sources::Sources::default());
    for kind in [
        IssueKind::MissingTitle,
        IssueKind::MissingArtist,
        IssueKind::MissingAlbum,
    ] {
        let severity = |path: &str| {
            issues
                .iter()
                .find(|issue| issue.kind == kind && issue.files == [path])
                .map(Issue::severity)
        };
        assert_eq!(
            severity("/m/song.flac"),
            Some(Severity::Warning),
            "{kind:?}"
        );
        assert_eq!(severity("/m/Concert.MKV"), Some(Severity::Info), "{kind:?}");
    }
    let missing_titles: Vec<_> = issues
        .into_iter()
        .filter(|issue| issue.kind == IssueKind::MissingTitle)
        .collect();
    let counts = summary(&missing_titles);
    assert_eq!(counts.get(&Severity::Warning), Some(&1));
    assert_eq!(counts.get(&Severity::Info), Some(&1));
}
