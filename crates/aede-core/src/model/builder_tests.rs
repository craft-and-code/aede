//! Tests for [`super`], split out of `builder.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model::tests::{example_catalog, first_release, track};

#[test]
fn symbol_only_genre_and_label_names_keep_distinct_members_and_references() {
    use crate::model::TitleMatch;
    use crate::user::{EntityRef, UserData};

    let files = [
        ("Record 1", "!!!"),
        ("Record 2", "???"),
        ("Record 3", "Blue Nôte"),
        ("Record 4", "blue note"),
    ]
    .into_iter()
    .map(|(record, name)| {
        track(
            &format!("/music/{record}/01.flac"),
            &[
                ("artist", "Fixture band"),
                ("album", record),
                ("title", record),
                ("label", name),
                ("genre", name),
            ],
            1000,
        )
    })
    .collect();
    let built = build(files, Vec::new(), 0, &[]);
    let directory = crate::store_lock::test_support::Directory::new("literal_catalog_facets");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let json = crate::store::from_json(&crate::store::to_json(&built)).unwrap();
    let user = UserData::default();

    for catalog in [&built, &sqlite, &json] {
        assert_eq!((catalog.genres.len(), catalog.labels.len()), (3, 3));
        let context = crate::query::Context::new(catalog, &user, "local");
        for (name, title) in [("!!!", "Record 1"), ("???", "Record 2")] {
            let track_id = catalog.find_tracks(title).0[0].id;
            let (genres, genre_match) = catalog.find_genres(&format!(" {name} "));
            let (labels, label_match) = catalog.find_labels(name);
            assert_eq!(genre_match, TitleMatch::Exact);
            assert_eq!(label_match, TitleMatch::Exact);
            assert_eq!(genres.len(), 1);
            assert_eq!(labels.len(), 1);
            assert_eq!(catalog.tracks_of_genre(genres[0].id), vec![track_id]);
            assert_eq!(catalog.tracks_of_label(labels[0].id), vec![track_id]);
            for (field, kind, id) in [
                ("genre", EntityKind::Genre, genres[0].id),
                ("label", EntityKind::Label, labels[0].id),
            ] {
                let reference = EntityRef::of(catalog, kind, id).unwrap();
                assert_eq!(reference.key, name);
                assert_eq!(reference.resolve(catalog), Some(id));
                let query = crate::query::parse(&format!(r#"{field}:="{name}""#)).unwrap();
                assert_eq!(crate::query::run(&query, &context), vec![track_id]);
            }
        }
        for name in [" ", "!"] {
            assert!(catalog.find_genres(name).0.is_empty());
            assert!(catalog.find_labels(name).0.is_empty());
        }
        let (genres, genre_match) = catalog.find_genres("BLUE NOTE");
        let (labels, label_match) = catalog.find_labels("blue");
        assert_eq!(genre_match, TitleMatch::Exact);
        assert_eq!(label_match, TitleMatch::Partial);
        assert_eq!(genres.len(), 1);
        assert_eq!(labels.len(), 1);
        assert_eq!(catalog.tracks_of_genre(genres[0].id).len(), 2);
        assert_eq!(catalog.tracks_of_label(labels[0].id).len(), 2);
    }

    // Older catalogues stored an empty key for these display names.
    let mut legacy = built;
    for genre in &mut legacy.genres {
        if genre.name == "!!!" {
            genre.key.clear();
        }
    }
    for label in &mut legacy.labels {
        if label.name == "!!!" {
            label.key.clear();
        }
    }
    assert_eq!(legacy.find_genres("!!!").0.len(), 1);
    assert_eq!(legacy.find_labels("!!!").0.len(), 1);
    assert!(legacy.find_genres("").0.is_empty());
    assert!(legacy.find_labels("").0.is_empty());
}

#[test]
fn m0_audit_later_release_metadata_fills_missing_fields_without_replacing_known_values() {
    let image_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data-images/bridge.iso");
    let original = std::fs::read(&image_path).unwrap();
    let image_tags = crate::tags::read(&image_path).unwrap();
    assert_eq!(image_tags.data_image.as_ref().unwrap().entries.len(), 2);
    let directory = crate::store_lock::test_support::Directory::new("late_release_metadata");
    let mut failures = Vec::new();
    for (field, early, later) in [
        ("barcode", "1111111111111", "2222222222222"),
        ("media", "CD", "Vinyl"),
    ] {
        for (case, values, expected) in [
            ("later value", [None, Some(later)], Some(later)),
            ("first value", [Some(early), Some(later)], Some(early)),
            ("absent", [None, None], None),
        ] {
            for image in [false, true] {
                let mut files: Vec<_> = (0..2)
                    .map(|index| {
                        let mut item = track(
                            &format!("/music/Album/{index:02}.flac"),
                            &[("artist", "Example Player"), ("album", "Album")],
                            1000,
                        );
                        if let Some(value) = values[index] {
                            item.tags.insert(field, value);
                        }
                        item
                    })
                    .collect();
                if image {
                    let mut physical = files[0].clone();
                    physical.path = image_path.to_str().unwrap().into();
                    physical.size = original.len() as u64;
                    physical.tags = image_tags.clone();
                    physical.tags.fields.clear();
                    for (entry, file) in physical
                        .tags
                        .data_image
                        .as_mut()
                        .unwrap()
                        .entries
                        .iter_mut()
                        .zip(&files)
                    {
                        entry.tags.fields = file.tags.fields.clone();
                    }
                    files = vec![physical];
                }
                for reverse in [false, true] {
                    let mut input = files.clone();
                    if reverse {
                        input.reverse();
                    }
                    let built = build(input, Vec::new(), 42, &[]);
                    assert_eq!((built.releases.len(), built.tracks.len()), (1, 2));
                    let json = crate::store::from_json(&crate::store::to_json(&built)).unwrap();
                    let path = directory.path().join(crate::store::sqlite::FILE);
                    crate::store::save_catalog_only(&built, &path).unwrap();
                    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
                    for (phase, catalog) in
                        [("built", &built), ("JSON", &json), ("SQLite", &sqlite)]
                    {
                        let release = &catalog.releases[0];
                        let actual = if field == "barcode" {
                            release.barcode.as_deref()
                        } else {
                            release.media.as_deref()
                        };
                        if actual != expected {
                            failures.push(format!(
                                "{field}/{case}/image={image}/reverse={reverse}/{phase}: {actual:?}, expected {expected:?}"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert_eq!(std::fs::read(image_path).unwrap(), original);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_member_artist_evidence_matches_ordinary_files_without_ignored_cue_tags() {
    const FIRST: &str = "12345678-1234-4234-8234-123456789abc";
    const SECOND: &str = "87654321-4321-4321-8321-cba987654321";

    #[derive(Debug, PartialEq, Eq)]
    struct Shape {
        artists: Vec<(String, String, Option<String>, Vec<String>)>,
        credits: Vec<(String, String, String)>,
        releases: Vec<(String, Option<String>)>,
    }

    fn shape(catalog: &Catalog) -> Shape {
        let mut artists: Vec<_> = catalog
            .artists
            .iter()
            .map(|artist| {
                (
                    artist.key.clone(),
                    artist.name.clone(),
                    artist.mbid.clone(),
                    artist.aliases.clone(),
                )
            })
            .collect();
        let mut credits: Vec<_> = catalog
            .credits
            .iter()
            .filter(|credit| credit.entity_kind == EntityKind::Track)
            .map(|credit| {
                (
                    catalog.tracks[credit.entity_id as usize].title.clone(),
                    credit.role.clone(),
                    catalog.artists[credit.artist_id as usize].key.clone(),
                )
            })
            .collect();
        let mut releases: Vec<_> = catalog
            .releases
            .iter()
            .map(|release| {
                (
                    release.title.clone(),
                    release
                        .album_artist_id
                        .map(|id| catalog.artists[id as usize].key.clone()),
                )
            })
            .collect();
        artists.sort();
        credits.sort();
        releases.sort();
        Shape {
            artists,
            credits,
            releases,
        }
    }

    let cases = [
        (
            "consumed image container",
            1,
            false,
            vec![
                ("Container Player", Some(FIRST)),
                ("C. Player", Some(FIRST)),
            ],
            vec!["c player"],
        ),
        (
            "frequency",
            4,
            false,
            vec![
                ("Example Performer", Some(FIRST)),
                ("Example Performer", Some(FIRST)),
                ("Example Performer", Some(FIRST)),
                ("E. Performer", Some(FIRST)),
                ("E. Performer", Some(FIRST)),
            ],
            vec!["example performer"],
        ),
        (
            "contradictory homonym",
            2,
            false,
            vec![
                ("Shared Player", Some(SECOND)),
                ("Second Player", Some(SECOND)),
                ("Shared Player", Some(FIRST)),
                ("First Player", Some(FIRST)),
            ],
            vec!["first player", "second player", "shared player"],
        ),
        (
            "ignored CUE container",
            1,
            true,
            vec![
                ("Visible Player", None),
                ("Other Player", Some(FIRST)),
                ("Hidden Alias", None),
            ],
            vec!["hidden alias", "other player", "visible player"],
        ),
    ];
    let mut observations = Vec::new();
    for (case, member_count, cue, names, expected_keys) in cases {
        let ordinary: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(index, (name, mbid))| {
                let album = if index < member_count {
                    "Member album"
                } else {
                    "Other album"
                };
                let path = if index < member_count {
                    format!("/music/0-disc.files/Members/{index:02}.flac")
                } else {
                    format!("/music/z-files/Other/{index:02}.flac")
                };
                let mut file = track(
                    &path,
                    &[
                        ("title", &format!("Placement {index}")),
                        ("artist", name),
                        ("albumartist", name),
                        ("album", album),
                        ("tracknumber", &(index + 1).to_string()),
                    ],
                    1000,
                );
                if let Some(mbid) = mbid {
                    file.tags.insert("musicbrainz_artistid", *mbid);
                    file.tags.insert("musicbrainz_albumartistid", *mbid);
                }
                file.tags.properties.container = "flac".into();
                file.tags.properties.sample_rate = Some(44_100);
                file.tags.properties.channels = Some(2);
                file.tags.properties.bit_depth = Some(16);
                file
            })
            .collect();
        let mut compared = Vec::new();
        for packed in [false, true] {
            let mut input = ordinary.clone();
            if packed {
                let mut physical = track("/music/0-disc.iso", &[], 1000);
                physical.tags.properties.container = "iso".into();
                physical.tags.properties.codec = "data-image".into();
                physical.tags.properties.duration_ms = None;
                if case == "consumed image container" {
                    // Non-CUE add_file still consumes physical artist tags.
                    // Move this member's sole MBID proof to that container.
                    for key in ["artist", "albumartist"] {
                        physical.tags.insert(key, "Container Player");
                    }
                    for key in ["musicbrainz_artistid", "musicbrainz_albumartistid"] {
                        physical.tags.insert(key, FIRST);
                    }
                }
                if cue {
                    physical.path = "/music/0-cue/disc.ape".into();
                    physical.tags.properties = ordinary[0].tags.properties.clone();
                    physical.tags.properties.container = "ape".into();
                    physical.tags.properties.codec = "ape".into();
                    // A CUE performer replaces these physical artist tags;
                    // cue::metadata does not copy their artist identifiers.
                    for key in ["artist", "albumartist"] {
                        physical.tags.insert(key, "Hidden Alias");
                    }
                    for key in ["musicbrainz_artistid", "musicbrainz_albumartistid"] {
                        physical.tags.insert(key, FIRST);
                    }
                }
                let entries = input
                    .drain(..member_count)
                    .enumerate()
                    .map(|(index, file)| {
                        let mut tags = file.tags;
                        if case == "consumed image container" {
                            tags.fields.remove("musicbrainz_artistid");
                            tags.fields.remove("musicbrainz_albumartistid");
                        }
                        if cue {
                            tags.properties = physical.tags.properties.clone();
                        }
                        crate::data_image::Entry {
                            chapter: None,
                            path: if cue {
                                "cue-track-01".into()
                            } else {
                                format!("Members/{index:02}.flac")
                            },
                            size: file.size,
                            tags,
                            cue: cue.then(|| crate::cue::Range {
                                sheet: "disc.cue".into(),
                                number: 1,
                                start: 0,
                                end: 44_100,
                            }),
                        }
                    })
                    .collect();
                physical.tags.data_image = Some(crate::data_image::Metadata {
                    filesystem: if cue { crate::cue::FORMAT } else { "iso9660" }.into(),
                    entries,
                });
                input.push(physical);
            }
            let catalog = build(input.clone(), vec!["/music".into()], 7, &[]);
            input.reverse();
            let permuted = build(input, vec!["/music".into()], 7, &[]);
            let stored = crate::store::to_json(&catalog);
            assert_eq!(
                stored,
                crate::store::to_json(&permuted),
                "{case}, packed={packed}"
            );
            let restored = crate::store::from_json(&stored).unwrap();
            assert_eq!(restored.tracks.len(), names.len());
            let actual = shape(&restored);
            if !packed {
                assert_eq!(
                    actual
                        .artists
                        .iter()
                        .map(|artist| artist.0.as_str())
                        .collect::<Vec<_>>(),
                    expected_keys,
                    "ordinary-file control for {case}"
                );
                if case == "frequency" {
                    assert_eq!(actual.artists[0].3, vec!["e performer"]);
                }
            }
            compared.push(actual);
        }
        let packed = compared.pop().unwrap();
        let ordinary = compared.pop().unwrap();
        if packed != ordinary {
            observations.push(format!(
                "{case}: ordinary={ordinary:#?}, packed={packed:#?}"
            ));
        }
    }
    assert!(observations.is_empty(), "{}", observations.join("\n"));
}

#[test]
fn cue_placement_numbers_follow_the_cached_coordinates_instead_of_the_tags() {
    let path = "/music/Album/programme.ape";
    let mut source = track(path, &[], 2000);
    source.tags.properties = crate::tags::AudioProperties {
        container: "ape".into(),
        codec: "ape".into(),
        channels: Some(2),
        bit_depth: Some(16),
        sample_rate: Some(44_100),
        duration_ms: Some(2000),
        lossless: true,
        ..Default::default()
    };
    let entries = [2u8, 4]
        .into_iter()
        .enumerate()
        .map(|(index, number)| {
            let start = index as u64 * 44_100;
            let mut tags = track("member", &[("album", "Box")], 1000).tags;
            tags.properties = source.tags.properties.clone();
            tags.properties.duration_ms = Some(1000);
            if index == 0 {
                tags.insert("tracknumber", "99");
            }
            crate::data_image::Entry {
                path: format!("cue-track-{number:02}"),
                size: source.size,
                tags,
                chapter: None,
                cue: Some(crate::cue::Range {
                    sheet: "disc.cue".into(),
                    number,
                    start,
                    end: start + 44_100,
                }),
            }
        })
        .collect();
    source.tags.data_image = Some(crate::data_image::Metadata {
        filesystem: crate::cue::FORMAT.into(),
        entries,
    });
    let catalog = build(vec![source], vec!["/music".into()], 0, &[]);
    let selected: Vec<_> = catalog.tracks.iter().map(|track| track.track_no).collect();
    assert_eq!(selected, [Some(2), Some(4)]);
    let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let numbers: Vec<_> = retained.releases[0]
        .track_ids
        .iter()
        .map(|&id| retained.track(id).unwrap().track_no)
        .collect();
    assert_eq!(numbers, selected);
    let members = &retained.files[0].data_image.as_ref().unwrap().entries;
    assert_eq!(members[0].tags.first("tracknumber"), Some("99"));
    assert_eq!(members[1].tags.first("tracknumber"), None);
}

#[test]
fn a_malformed_original_date_does_not_hide_a_usable_edition_date() {
    let path = "/music/date-fallback/01.flac";
    let catalog = build(
        vec![track(
            path,
            &[
                ("title", "Track"),
                ("artist", "Example Artist"),
                ("album", "Example Edition"),
                ("originaldate", "undated"),
                ("originaldate", "1672531200000"),
                ("date", "2001-02"),
            ],
            1000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let release = &catalog.releases[0];
    assert_eq!(release.year, Some(2001));
    assert_eq!(release.date.as_deref(), Some("2001-02"));
    assert!(
        !crate::doctor::diagnose(&catalog, &crate::sources::Sources::default())
            .iter()
            .any(|issue| {
                issue.kind == crate::doctor::IssueKind::MissingDate
                    && issue.files.iter().any(|file| file == path)
            })
    );
}

#[test]
fn the_first_usable_value_in_a_date_tag_keeps_its_priority() {
    let catalog = build(
        vec![
            track(
                "/music/archive/01.flac",
                &[
                    ("album", "Archive"),
                    ("originaldate", "unknown"),
                    ("originaldate", "1969-11-02"),
                    ("originaldate", "1968"),
                    ("date", "2001"),
                ],
                1000,
            ),
            track(
                "/music/reissue/01.flac",
                &[
                    ("album", "Reissue"),
                    ("originaldate", "unknown"),
                    ("date", "unknown"),
                    ("date", "2007-04"),
                ],
                1000,
            ),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    for (title, raw, year) in [
        ("Archive", "1969-11-02", 1969),
        ("Reissue", "2007-04", 2007),
    ] {
        let release = first_release(&catalog, title).unwrap();
        assert_eq!(release.date.as_deref(), Some(raw));
        assert_eq!(release.year, Some(year));
    }
}

#[test]
fn m2_storage_bytes_audit_image_member_dates_use_their_own_metadata_and_keep_cue_fallbacks() {
    let entries = [
        (
            "01.flac",
            "Shared member edition",
            &["1991-04"][..],
            Some("2005-01"),
        ),
        (
            "02.flac",
            "Shared member edition",
            &["1990-02"][..],
            Some("2004-01"),
        ),
        ("03.flac", "Date member edition", &[][..], Some("1992-03")),
        ("04.flac", "Original member edition", &["1993-07"][..], None),
        ("05.flac", "Undated member edition", &[][..], None),
        (
            "06.flac",
            "Malformed original member date",
            &["undated"][..],
            Some("2003-05"),
        ),
        (
            "07.flac",
            "Repeated original member dates",
            &["undated", "1989-07"][..],
            Some("2003-05"),
        ),
    ]
    .into_iter()
    .map(|(path, album, original, date)| {
        let mut tags = track(
            path,
            &[
                ("title", path),
                ("artist", "Member artist"),
                ("album", album),
            ],
            1000,
        )
        .tags;
        for &value in original {
            tags.insert("originaldate", value);
        }
        if let Some(date) = date {
            tags.insert("date", date);
        }
        tags.properties.container = "flac".into();
        crate::data_image::Entry {
            chapter: None,
            path: path.into(),
            size: 1000,
            tags,
            cue: None,
        }
    })
    .collect();
    let mut image = track(
        "/music/image/disc.iso",
        &[
            ("artist", "Container artist"),
            ("originaldate", "1960-05"),
            ("date", "1961-06"),
        ],
        5000,
    );
    image.tags.properties.container = "iso".into();
    image.tags.properties.codec = "data-image".into();
    image.tags.properties.duration_ms = None;
    image.tags.data_image = Some(crate::data_image::Metadata {
        filesystem: "iso9660".into(),
        entries,
    });
    let cue = |path, album, member_date: Option<&str>, physical_original: Option<&str>| {
        let mut physical = track(path, &[("date", "1961-06")], 1000);
        if let Some(original) = physical_original {
            physical.tags.insert("originaldate", original);
        }
        physical.tags.properties.container = "ape".into();
        physical.tags.properties.codec = "ape".into();
        physical.tags.properties.sample_rate = Some(44_100);
        physical.tags.properties.channels = Some(2);
        physical.tags.properties.bit_depth = Some(16);
        physical.tags.properties.lossless = true;
        let mut member = track(
            "member",
            &[
                ("title", "CUE song"),
                ("artist", "CUE artist"),
                ("album", album),
                ("tracknumber", "1"),
            ],
            1000,
        )
        .tags;
        member.properties = physical.tags.properties.clone();
        if let Some(date) = member_date {
            member.insert("date", date);
        }
        physical.tags.data_image = Some(crate::data_image::Metadata {
            filesystem: crate::cue::FORMAT.into(),
            entries: vec![crate::data_image::Entry {
                chapter: None,
                path: "cue-track-01".into(),
                size: physical.size,
                tags: member,
                cue: Some(crate::cue::Range {
                    sheet: "disc.cue".into(),
                    number: 1,
                    start: 0,
                    end: 44_100,
                }),
            }],
        });
        physical
    };
    let ordinary = track(
        "/music/ordinary/song.flac",
        &[
            ("artist", "Ordinary artist"),
            ("album", "Ordinary edition"),
            ("originaldate", "1987-05"),
            ("date", "1999-06"),
        ],
        1000,
    );
    let catalog = build(
        vec![
            image,
            ordinary,
            cue(
                "/music/cue-member/disc.ape",
                "CUE member edition",
                Some("2001-02"),
                Some("1960-05"),
            ),
            cue(
                "/music/cue-original/disc.ape",
                "CUE original fallback",
                None,
                Some("1960-05"),
            ),
            cue("/music/cue-date/disc.ape", "CUE date fallback", None, None),
            cue(
                "/music/cue-invalid-date/disc.ape",
                "CUE malformed date",
                Some("undated"),
                Some("1995-10"),
            ),
        ],
        vec!["/music".into()],
        7,
        &[],
    );
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let observed = catalog
        .releases
        .iter()
        .map(|release| {
            (
                release.title.as_str(),
                (release.date.as_deref(), release.year),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let expected = [
        ("Shared member edition", (Some("1990-02"), Some(1990))),
        ("Date member edition", (Some("1992-03"), Some(1992))),
        ("Original member edition", (Some("1993-07"), Some(1993))),
        ("Undated member edition", (None, None)),
        (
            "Malformed original member date",
            (Some("2003-05"), Some(2003)),
        ),
        (
            "Repeated original member dates",
            (Some("1989-07"), Some(1989)),
        ),
        ("Ordinary edition", (Some("1987-05"), Some(1987))),
        ("CUE member edition", (Some("2001-02"), Some(2001))),
        ("CUE original fallback", (Some("1960-05"), Some(1960))),
        ("CUE date fallback", (Some("1961-06"), Some(1961))),
        ("CUE malformed date", (Some("1995-10"), Some(1995))),
    ]
    .into_iter()
    .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(observed, expected);
}

#[test]
fn m1_audit_uuid_casing_groups_recording_work_and_release_group_placements_without_rewriting_tags()
{
    let id = "abcdef01-2345-4678-9abc-abcdef012345";
    let upper = id.to_uppercase();
    let other = "abcdef02-2345-4678-9abc-abcdef012345";
    for tag in [
        "musicbrainz_recordingid",
        "musicbrainz_workid",
        "musicbrainz_releasegroupid",
    ] {
        for (first, second, equivalent) in [
            (id, id, true),
            (id, upper.as_str(), true),
            (upper.as_str(), id, true),
            (id, other, false),
            ("legacy-id", "LEGACY-ID", false),
        ] {
            let make = |path, value| {
                track(
                    path,
                    &[
                        ("artist", "Shared Artist"),
                        ("album", "An Album"),
                        ("title", "Shared Song"),
                        ("grouping", "A Work"),
                        (tag, value),
                    ],
                    1_000,
                )
            };
            let catalog = build(
                vec![
                    make("/music/Second/01.flac", second),
                    make("/music/First/01.flac", first),
                ],
                vec!["/music".into()],
                0,
                &[],
            );
            assert_eq!(catalog.files.len(), 2);
            assert_eq!(catalog.tracks.len(), 2);
            for (file, original) in catalog.files.iter().zip([first, second]) {
                assert_eq!(
                    file.tags.get(tag),
                    Some(&vec![original.to_string()]),
                    "{tag}: tags stay literal"
                );
            }
            let (retained, placements, endpoints): (Vec<_>, Vec<_>, Vec<_>) = match tag {
                "musicbrainz_recordingid" => (
                    catalog
                        .recordings
                        .iter()
                        .map(|recording| recording.mbid.as_deref().unwrap())
                        .collect(),
                    catalog
                        .recordings
                        .iter()
                        .map(|recording| recording.track_ids.clone())
                        .collect(),
                    catalog
                        .tracks
                        .iter()
                        .map(|track| track.recording_id)
                        .collect(),
                ),
                "musicbrainz_workid" => (
                    catalog
                        .works
                        .iter()
                        .map(|work| work.mbid.as_str())
                        .collect(),
                    catalog
                        .works
                        .iter()
                        .map(|work| work.recording_ids.clone())
                        .collect(),
                    catalog
                        .recordings
                        .iter()
                        .map(|recording| {
                            assert_eq!(recording.work_ids.len(), 1);
                            recording.work_ids[0]
                        })
                        .collect(),
                ),
                _ => (
                    catalog
                        .release_groups
                        .iter()
                        .map(|group| group.mbid.as_str())
                        .collect(),
                    catalog
                        .release_groups
                        .iter()
                        .map(|group| group.release_ids.clone())
                        .collect(),
                    catalog
                        .releases
                        .iter()
                        .map(|release| release.release_group_id.unwrap())
                        .collect(),
                ),
            };
            let expected_ids = if equivalent {
                vec![first]
            } else {
                vec![first, second]
            };
            let expected_placements = if equivalent {
                vec![vec![0, 1]]
            } else {
                vec![vec![0], vec![1]]
            };
            assert_eq!(retained, expected_ids, "{tag}: {first}/{second}");
            assert_eq!(
                placements, expected_placements,
                "{tag}: every placement is retained"
            );
            assert_eq!(
                endpoints,
                vec![0, if equivalent { 0 } else { 1 }],
                "{tag}: both directions agree"
            );
        }
    }
}

#[test]
fn repeated_genre_spellings_do_not_duplicate_track_links() {
    let catalog = build(
        vec![track(
            "/m/Record/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Band"),
                ("album", "Record"),
                ("genre", "Rock;Rock"),
                ("genre", "rock;Jazz"),
            ],
            60_000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let names: Vec<_> = catalog
        .genres_of(EntityKind::Track, catalog.tracks[0].id)
        .into_iter()
        .map(|genre| genre.name.as_str())
        .collect();
    assert_eq!(names, ["Rock", "Jazz"]);
    assert_eq!(
        catalog
            .genres_of(EntityKind::Release, catalog.releases[0].id)
            .len(),
        2
    );
}

#[test]
fn compilation_tags_distinguish_false_true_and_absent_values() {
    for value in [
        None,
        Some("0"),
        Some("false"),
        Some("no"),
        Some("1"),
        Some("true"),
        Some("yes"),
    ] {
        let mut fields = vec![
            ("artist", "An Artist"),
            ("albumartist", "An Artist"),
            ("album", "An Album"),
        ];
        if let Some(value) = value {
            fields.push(("compilation", value));
        }
        let catalog = build(
            vec![track("/music/Album/01.flac", &fields, 1_000)],
            vec!["/music".into()],
            0,
            &[],
        );
        let expected = matches!(value, Some("1" | "true" | "yes"));
        assert_eq!(catalog.releases[0].is_compilation, expected, "{value:?}");
        assert_eq!(
            catalog.releases[0].album_artist_id.is_none(),
            expected,
            "{value:?}"
        );
    }
}

#[test]
fn windows_folders_separate_editions_and_fold_discs_without_changing_paths() {
    let make = |path: &str| {
        super::super::tests::track(
            path,
            &[("artist", "A"), ("album", "Same title"), ("title", "Song")],
            1000,
        )
    };
    let paths = [
        r"\\?\C:\Music\Original\CD1\01.flac",
        r"\\?\C:\Music\Original\CD2\01.flac",
        r"\\?\C:\Music\Remaster\01.flac",
    ];
    let catalog = crate::model::build(
        paths.iter().map(|path| make(path)).collect(),
        vec![r"\\?\C:\Music".into()],
        1,
        &[],
    );
    assert_eq!(catalog.releases.len(), 2);
    let original = catalog
        .releases
        .iter()
        .find(|release| release.folder == r"\\?\C:\Music\Original")
        .unwrap();
    assert_eq!(original.track_ids.len(), 2);
    let mut discs: Vec<_> = original
        .track_ids
        .iter()
        .map(|id| catalog.track(*id).unwrap().disc_no)
        .collect();
    discs.sort();
    assert_eq!(discs, [Some(1), Some(2)]);
    for path in paths {
        assert!(catalog.files.iter().any(|file| file.path == path));
    }
}
#[test]
fn entities_are_deduplicated() {
    let c = example_catalog();
    // Metallica appears only once despite two tracks.
    assert_eq!(
        c.artists.iter().filter(|a| a.name == "Metallica").count(),
        1
    );
    assert_eq!(c.releases.len(), 2);
    assert_eq!(c.tracks.len(), 3);
}

#[test]
fn one_musicbrainz_recording_can_have_several_local_placements() {
    // The same performance on an album and a compilation is one recording in
    // two release positions. A title alone never makes this assertion; the
    // shared MusicBrainz recording identifier does.
    let mut album = track(
        "/music/Album/01.flac",
        &[
            ("title", "So What"),
            ("artist", "Miles Davis"),
            ("album", "Kind of Blue"),
            ("musicbrainz_recordingid", "recording-so-what"),
        ],
        545_000,
    );
    album.tags.insert("tracknumber", "1");
    let compilation = track(
        "/music/Compilation/04.flac",
        &[
            ("title", "So What"),
            ("artist", "Miles Davis"),
            ("album", "Jazz Classics"),
            ("musicbrainz_recordingid", "recording-so-what"),
        ],
        545_000,
    );

    let catalog = build(vec![album, compilation], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.tracks.len(), 2);
    assert_eq!(catalog.recordings.len(), 1);
    let recording = &catalog.recordings[0];
    assert_eq!(recording.mbid.as_deref(), Some("recording-so-what"));
    assert_eq!(recording.track_ids, vec![0, 1]);
    assert_eq!(catalog.tracks[0].recording_id, recording.id);
    assert_eq!(catalog.tracks[1].recording_id, recording.id);
}

#[test]
fn a_later_recording_placement_supplies_an_isrc_only_when_it_is_missing() {
    let id = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let uppercase = id.to_ascii_uppercase();
    for (first_isrc, expected) in [
        (None, "USABC2600002"),
        (Some("USABC2600001"), "USABC2600001"),
    ] {
        let mut first = track(
            "/music/First edition/01.flac",
            &[("title", "Track"), ("musicbrainz_recordingid", id)],
            1000,
        );
        if let Some(isrc) = first_isrc {
            first.tags.insert("isrc", isrc);
        }
        let second = track(
            "/music/Second edition/01.flac",
            &[
                ("title", "Track"),
                ("musicbrainz_recordingid", &uppercase),
                ("isrc", "USABC2600002"),
            ],
            1000,
        );
        let catalog = build(vec![second, first], vec!["/music".into()], 0, &[]);
        assert_eq!(catalog.recordings.len(), 1);
        assert_eq!(catalog.recordings[0].isrc.as_deref(), Some(expected));
        assert_eq!(catalog.recordings[0].track_ids, [0, 1]);
        assert_eq!(catalog.tracks[0].isrc.as_deref(), first_isrc);
        assert_eq!(catalog.tracks[1].isrc.as_deref(), Some("USABC2600002"));
    }
}

#[test]
fn equal_titles_without_an_identifier_stay_different_recordings() {
    let first = track(
        "/music/Studio/01.flac",
        &[
            ("title", "Changes"),
            ("artist", "Black Sabbath"),
            ("album", "Vol. 4"),
        ],
        280_000,
    );
    let live = track(
        "/music/Live/01.flac",
        &[
            ("title", "Changes"),
            ("artist", "Black Sabbath"),
            ("album", "Live"),
        ],
        280_000,
    );

    let catalog = build(vec![first, live], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.recordings.len(), 2, "a title is not identity");
    assert_ne!(
        catalog.tracks[0].recording_id,
        catalog.tracks[1].recording_id
    );
}

#[test]
fn blank_cached_recording_tags_cannot_merge_placements_or_hide_an_identifier() {
    let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let files = [
        vec![" \t\0"],
        vec![" \t\0"],
        vec![" \t\0", mbid],
        vec![mbid],
    ]
    .into_iter()
    .enumerate()
    .map(|(index, values)| {
        let mut file = track(
            &format!("/music/Album/{index:02}.flac"),
            &[("title", "Song")],
            1000,
        );
        file.tags.fields.insert(
            "musicbrainz_recordingid".into(),
            values.into_iter().map(str::to_owned).collect(),
        );
        file
    })
    .collect();
    let catalog = build(files, vec!["/music".into()], 0, &[]);
    let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();

    assert_eq!(retained.recordings.len(), 3);
    for (index, expected) in [None, None, Some(mbid), Some(mbid)].into_iter().enumerate() {
        let track = &retained.tracks[index];
        assert_eq!(track.mbid.as_deref(), expected);
        assert_eq!(
            retained
                .recording(track.recording_id)
                .unwrap()
                .mbid
                .as_deref(),
            expected
        );
    }
    assert_ne!(
        retained.tracks[0].recording_id,
        retained.tracks[1].recording_id
    );
    assert_eq!(
        retained.tracks[2].recording_id,
        retained.tracks[3].recording_id
    );
    assert_eq!(
        retained.files[2].tags["musicbrainz_recordingid"],
        [" \t\0", mbid]
    );
}

#[test]
fn recordings_with_one_musicbrainz_work_identifier_share_a_work() {
    let studio = track(
        "/music/Studio/01.flac",
        &[
            ("title", "All Along the Watchtower"),
            ("artist", "Jimi Hendrix"),
            ("album", "Electric Ladyland"),
            ("musicbrainz_recordingid", "hendrix-recording"),
            ("musicbrainz_workid", "dylan-work"),
            ("work", "All Along the Watchtower"),
        ],
        240_000,
    );
    let cover = track(
        "/music/Cover/01.flac",
        &[
            ("title", "All Along the Watchtower"),
            ("artist", "Bob Dylan"),
            ("album", "John Wesley Harding"),
            ("musicbrainz_recordingid", "dylan-recording"),
            ("musicbrainz_workid", "dylan-work"),
            ("work", "All Along the Watchtower"),
        ],
        150_000,
    );

    let catalog = build(vec![studio, cover], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.recordings.len(), 2);
    assert_eq!(catalog.works.len(), 1);
    let work = &catalog.works[0];
    assert_eq!(work.mbid, "dylan-work");
    assert_eq!(work.recording_ids, vec![0, 1]);
    assert_eq!(catalog.recordings[0].work_ids, vec![work.id]);
    assert_eq!(catalog.recordings[1].work_ids, vec![work.id]);
}

#[test]
fn a_work_uses_the_first_title_tagged_for_its_own_identifier() {
    let second_id = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let uppercase = second_id.to_ascii_uppercase();
    let files = vec![
        track(
            "/music/03.flac",
            &[
                ("title", "Third recording"),
                ("musicbrainz_workid", second_id),
                ("work", "Another title for the second work"),
            ],
            1000,
        ),
        track(
            "/music/01.flac",
            &[
                ("title", "Medley recording"),
                ("musicbrainz_workid", "first-work"),
                ("musicbrainz_workid", &uppercase),
                ("musicbrainz_workid", "third-work"),
                ("work", "First composition"),
            ],
            1000,
        ),
        track(
            "/music/02.flac",
            &[
                ("title", "Second recording"),
                ("musicbrainz_workid", second_id),
                ("work", "Second composition"),
            ],
            1000,
        ),
    ];
    let built = build(files, vec!["/music".into()], 0, &[]);
    let restored = crate::store::from_json(&crate::store::to_json(&built)).unwrap();
    for catalog in [&built, &restored] {
        let first = catalog.find_works("First composition");
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].mbid, "first-work");
        let second = catalog.find_works("Second composition");
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].mbid, uppercase);
        assert_eq!(second[0].recording_ids, [0, 1, 2]);
        let third = catalog.find_works("third-work");
        assert_eq!(third.len(), 1);
        assert_eq!(third[0].title, "Medley recording");
    }
}

#[test]
fn work_titles_without_identifiers_do_not_create_or_merge_works() {
    let first = track(
        "/music/First/01.flac",
        &[
            ("title", "Changes"),
            ("artist", "Black Sabbath"),
            ("album", "Vol. 4"),
            ("work", "Changes"),
        ],
        280_000,
    );
    let second = track(
        "/music/Second/01.flac",
        &[
            ("title", "Changes"),
            ("artist", "David Bowie"),
            ("album", "Hunky Dory"),
            ("work", "Changes"),
        ],
        210_000,
    );

    let catalog = build(vec![first, second], vec!["/music".into()], 0, &[]);
    assert!(catalog.works.is_empty(), "a title is not a work identity");
}

#[test]
fn editions_with_one_release_group_identifier_share_a_group() {
    let original = track(
        "/music/Original/01.flac",
        &[
            ("title", "War Pigs"),
            ("artist", "Black Sabbath"),
            ("album", "Paranoid"),
            ("musicbrainz_releasegroupid", "paranoid-group"),
        ],
        470_000,
    );
    let remaster = track(
        "/music/Remaster/01.flac",
        &[
            ("title", "War Pigs"),
            ("artist", "Black Sabbath"),
            ("album", "Paranoid (Remaster)"),
            ("musicbrainz_releasegroupid", "paranoid-group"),
        ],
        470_000,
    );

    let catalog = build(vec![original, remaster], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.release_groups.len(), 1);
    let group = &catalog.release_groups[0];
    assert_eq!(group.mbid, "paranoid-group");
    assert_eq!(group.release_ids, vec![0, 1]);
    assert_eq!(catalog.releases[0].release_group_id, Some(group.id));
    assert_eq!(catalog.releases[1].release_group_id, Some(group.id));
}

#[test]
fn featuring_creates_two_artists_and_one_link() {
    let c = example_catalog();
    let garou = c.find_artist("Garou").expect("Garou present");
    let celine = c.find_artist("Céline Dion").expect("Céline Dion present");
    let neighbours = c.neighbours_of_artist(garou.id);
    assert_eq!(neighbours.len(), 1);
    assert_eq!(neighbours[0].0.id, celine.id);
    assert_eq!(neighbours[0].1, 1, "one track in common");
    // The link is indeed symmetric.
    assert_eq!(c.neighbours_of_artist(celine.id)[0].0.id, garou.id);
}

#[test]
fn various_artists_is_not_an_artist() {
    let c = build(
        vec![track(
            "/m/Various/Hits/01 Song.flac",
            &[
                ("title", "Song"),
                ("artist", "Performer"),
                ("album", "Hits"),
                ("albumartist", "Various Artists"),
            ],
            60_000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    assert!(c.find_artist("Various Artists").is_none());
    assert_eq!(c.artists.len(), 1, "only the performer must exist");
    let hits = first_release(&c, "Hits").unwrap();
    assert!(hits.is_compilation);
    assert_eq!(hits.album_artist_id, None);
}

#[test]
fn a_box_set_in_disc_folders_is_one_album() {
    // The layout every box set and every game soundtrack uses:
    // `Album/Disc 1`, `Album/Disc 2`. Keyed on the folder they landed in,
    // one release became two of the same name, each numbering its tracks
    // from one — and nothing on screen said which disc was which except
    // the path. A disc folder is a subdivision of a release, not another
    // edition of it.
    let mut files = Vec::new();
    for disc in 1..=2 {
        for track in 1..=2 {
            let mut tags = RawTags::default();
            tags.insert("title", format!("D{disc} T{track}"));
            tags.insert("artist", "Nobuo Uematsu");
            tags.insert("albumartist", "Nobuo Uematsu");
            tags.insert("album", "FINAL FANTASY VII");
            tags.insert("date", "1997");
            tags.insert("tracknumber", track.to_string());
            tags.insert("discnumber", disc.to_string());
            files.push(ScannedFile {
                path: format!("/m/Uematsu/FF7/Disc {disc}/{track:02}.flac"),
                size: 100,
                mtime: 0,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            });
        }
    }
    let c = build(files, vec!["/m".into()], 0, &[]);
    assert_eq!(c.releases.len(), 1, "one album, not one per disc");
    assert_eq!(c.releases[0].track_ids.len(), 4);
    // The release lives where the album does, not in one of its discs —
    // which is also what `copy` reproduces and what `doctor` names.
    assert_eq!(c.releases[0].folder, "/m/Uematsu/FF7");
    let discs: Vec<Option<u32>> = c.tracks.iter().map(|t| t.disc_no).collect();
    assert_eq!(discs, vec![Some(1), Some(1), Some(2), Some(2)]);
}

#[test]
fn a_disc_folder_supplies_the_number_the_tags_forgot() {
    // A rip that split the discs into folders and left `discnumber` empty
    // is common. Merged without this, both discs would be disc one and the
    // release would hold two track 1s — worse than the split it replaces.
    let mut files = Vec::new();
    for disc in 1..=2 {
        let mut tags = RawTags::default();
        tags.insert("title", format!("D{disc}"));
        tags.insert("artist", "A");
        tags.insert("albumartist", "A");
        tags.insert("album", "Box");
        tags.insert("tracknumber", "1");
        files.push(ScannedFile {
            path: format!("/m/A/Box/CD{disc}/01.flac"),
            size: 100,
            mtime: 0,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        });
    }
    let c = build(files, vec!["/m".into()], 0, &[]);
    assert_eq!(c.releases.len(), 1);
    let discs: Vec<Option<u32>> = c.tracks.iter().map(|t| t.disc_no).collect();
    assert_eq!(discs, vec![Some(1), Some(2)], "read from the folder");
}

#[test]
fn two_editions_in_two_folders_are_still_two_albums() {
    // The folder is in the release key to tell two editions apart — a CD
    // rip beside a vinyl rip. Folding disc folders in must not fold those.
    let edition = |folder: &str| {
        let mut tags = RawTags::default();
        tags.insert("title", "T");
        tags.insert("artist", "A");
        tags.insert("albumartist", "A");
        tags.insert("album", "Album");
        tags.insert("tracknumber", "1");
        ScannedFile {
            path: format!("/m/A/{folder}/01.flac"),
            size: 100,
            mtime: 0,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };
    let c = build(
        vec![edition("Album (CD rip)"), edition("Album (vinyl rip)")],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(c.releases.len(), 2, "two editions stay two");
}

#[test]
fn compilation_has_no_album_artist() {
    let c = example_catalog();
    let duos = first_release(&c, "Duos").expect("compilation found");
    assert!(duos.is_compilation);
    assert_eq!(duos.album_artist_id, None);
}

#[test]
fn interning_reuses_entities_and_keeps_ids_contiguous() {
    let mut b = Builder::new(vec!["/m".into()], 0, Default::default());
    let first = b.intern_artist("The Beatles");
    assert_eq!(
        first,
        b.intern_artist("Beatles, The"),
        "normalization matches them"
    );
    assert_eq!(b.intern_artist("Björk"), 1, "a new name takes the next id");
    assert_eq!(b.intern_label("Columbia", None), 0);
    assert_eq!(b.intern_genre("Jazz"), 0);
    let catalog = b.finish();
    assert_eq!(catalog.artists.len(), 2);
    for (index, artist) in catalog.artists.iter().enumerate() {
        assert_eq!(artist.id as usize, index, "ids index the vector");
    }
}

#[test]
fn an_explicit_label_identifier_becomes_canonical_without_name_matching() {
    let item = track(
        "/music/Album/01.flac",
        &[
            ("title", "Song"),
            ("artist", "Artist"),
            ("album", "Album"),
            ("label", "Columbia"),
            ("musicbrainz_labelid", "label-id"),
        ],
        60_000,
    );
    let catalog = build(vec![item], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.labels.len(), 1);
    assert_eq!(catalog.labels[0].mbid.as_deref(), Some("label-id"));
}

#[test]
fn an_unpaired_label_identifier_is_not_reused_for_other_labels() {
    let item = track(
        "/music/Album/01.flac",
        &[
            ("title", "Song"),
            ("artist", "Artist"),
            ("album", "Album"),
            ("label", "First Label"),
            ("label", "Second Label"),
            ("musicbrainz_labelid", "first-label-id"),
        ],
        60_000,
    );
    let catalog = build(vec![item], vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.labels.len(), 2);
    assert_eq!(catalog.labels[0].mbid.as_deref(), Some("first-label-id"));
    assert_eq!(catalog.labels[1].mbid, None);
}

#[test]
fn blank_cached_label_slots_preserve_pairing_without_creating_a_label() {
    let mut first = track(
        "/music/Album/01.flac",
        &[("artist", "Band"), ("album", "Album")],
        1000,
    );
    first.tags.fields.insert(
        "label".into(),
        [" \t\0", "Primary Label", "Second Label"]
            .map(str::to_owned)
            .to_vec(),
    );
    first.tags.fields.insert(
        "musicbrainz_labelid".into(),
        ["unused-id", " \t\0", "second-label-id"]
            .map(str::to_owned)
            .to_vec(),
    );
    let second = track(
        "/music/Album/02.flac",
        &[
            ("artist", "Band"),
            ("album", "Album"),
            ("label", "Primary Label"),
            ("musicbrainz_labelid", "primary-label-id"),
        ],
        1000,
    );
    let catalog = build(vec![first, second], vec!["/music".into()], 0, &[]);
    let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let labels: Vec<_> = retained.releases[0]
        .label_ids
        .iter()
        .map(|&id| {
            let label = retained.label(id).unwrap();
            (label.name.as_str(), label.mbid.as_deref())
        })
        .collect();
    assert_eq!(
        labels,
        [
            ("Primary Label", Some("primary-label-id")),
            ("Second Label", Some("second-label-id")),
        ]
    );
    assert_eq!(retained.labels.len(), 2);
    assert_eq!(retained.files[0].tags["label"][0], " \t\0");
    assert_eq!(
        retained.files[0].tags["musicbrainz_labelid"][0],
        "unused-id"
    );
}

#[test]
fn a_later_track_can_supply_the_release_group_identifier() {
    let files = [
        ("/music/Album/01.flac", None),
        ("/music/Album/02.flac", Some("group-id")),
        ("/music/Album/03.flac", Some("different-group-id")),
    ]
    .into_iter()
    .map(|(path, group)| {
        let mut fields = vec![("artist", "Band"), ("album", "Album")];
        if let Some(group) = group {
            fields.push(("musicbrainz_releasegroupid", group));
        }
        track(path, &fields, 60_000)
    })
    .collect();
    let catalog = build(files, vec!["/music".into()], 0, &[]);
    assert_eq!(catalog.releases.len(), 1);
    assert_eq!(
        catalog.release_groups.len(),
        1,
        "later conflicts do not replace the first identity"
    );
    let release = &catalog.releases[0];
    let group = catalog
        .release_group(release.release_group_id.unwrap())
        .unwrap();
    assert_eq!(group.mbid, "group-id");
    assert_eq!(
        release.release_group_mbid.as_deref(),
        Some(group.mbid.as_str())
    );
    let restored = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    assert_eq!(
        restored.releases[0].release_group_mbid,
        release.release_group_mbid
    );
}

#[test]
fn the_same_credit_is_never_recorded_twice() {
    let mut b = Builder::new(vec![], 0, Default::default());
    let artist = b.intern_artist("Miles Davis");
    b.push_credit(artist, EntityKind::Track, 0, "main");
    b.push_credit(artist, EntityKind::Track, 0, "main");
    b.push_credit(artist, EntityKind::Track, 0, "composer");
    let catalog = b.finish();
    assert_eq!(
        catalog.credits.len(),
        2,
        "same role once, different role kept"
    );
}

#[test]
fn placeholder_album_artists_are_recognised() {
    for name in ["Various Artists", "various", "VA", "Artistes divers"] {
        assert!(is_various_artists(name), "{name} should be a placeholder");
    }
    for name in ["Various Cruelties", "Miles Davis"] {
        assert!(!is_various_artists(name), "{name} is a real artist");
    }
}

#[test]
fn title_inferred_from_filename() {
    assert_eq!(filename_track("/m/01 - So What.flac"), (Some(1), "So What"));
    assert_eq!(filename_track("/m/So What.flac"), (None, "So What"));
    assert_eq!(
        filename_track("/m/07 - Blue in Green.flac"),
        (Some(7), "Blue in Green")
    );
    assert_eq!(
        filename_track("/m/Blue in Green.flac"),
        (None, "Blue in Green")
    );
}

#[test]
fn the_first_usable_declared_position_precedes_path_inference() {
    let first = track(
        "/music/Album/Disc 2/01 - Intro.flac",
        &[
            ("album", "Album"),
            ("tracknumber", "/12"),
            ("tracknumber", "04/12"),
            ("tracknumber", "5"),
            ("discnumber", "unknown"),
            ("discnumber", "3/4"),
        ],
        1000,
    );
    let second = track(
        "/music/Album/Disc 2/02 - Pregap.flac",
        &[
            ("album", "Album"),
            ("tracknumber", "unknown"),
            ("tracknumber", "0"),
            ("tracknumber", "2"),
        ],
        1000,
    );
    let catalog = build(vec![first, second], Vec::new(), 0, &[]);
    assert_eq!(
        (catalog.tracks[0].track_no, catalog.tracks[0].disc_no),
        (Some(4), Some(3))
    );
    assert_eq!(
        (catalog.tracks[1].track_no, catalog.tracks[1].disc_no),
        (Some(0), Some(2))
    );
}

#[test]
fn numeric_title_prefixes_are_only_track_numbers_when_separated() {
    let cases = [
        ("/m/100gecs.flac", "100gecs", None),
        ("/m/3ème édition.flac", "3ème édition", None),
        ("/m/01 - Intro.flac", "Intro", Some(1)),
        ("/m/07_Epilogue.flac", "Epilogue", Some(7)),
        ("/m/69.flac", "69", Some(69)),
    ];
    let catalog = build(
        cases
            .iter()
            .map(|(path, _, _)| track(path, &[], 1000))
            .collect(),
        vec!["/m".into()],
        0,
        &[],
    );
    for (path, title, number) in cases {
        let placement = catalog
            .tracks
            .iter()
            .find(|row| catalog.files[row.file_id as usize].path == path)
            .unwrap();
        assert_eq!(placement.title, title, "{path}");
        assert_eq!(placement.track_no, number, "{path}");
    }
}

#[test]
fn deterministic_build() {
    let original = example_catalog();
    let mut input: Vec<ScannedFile> = original
        .files
        .iter()
        .map(|file| ScannedFile {
            path: file.path.clone(),
            size: file.size,
            mtime: file.mtime,
            tags: RawTags {
                data_image: None,
                sacd: None,
                fields: file.tags.clone(),
                properties: file.properties.clone(),
                has_embedded_art: file.has_embedded_art,
            },
            folder_cover: None,
            sidecar: file.lyrics_path.clone(),
            integrity: file.integrity.clone(),
            fingerprint: file.fingerprint.clone(),
        })
        .collect();
    let expected = crate::store::to_json(&build(input.clone(), original.roots.clone(), 0, &[]));
    for _ in 0..input.len() {
        input.rotate_left(1);
        let reordered = build(input.clone(), original.roots.clone(), 0, &[]);
        assert_eq!(
            crate::store::to_json(&reordered),
            expected,
            "all entity identifiers and relationships must be stable"
        );
    }
    input.reverse();
    assert_eq!(
        crate::store::to_json(&build(input, original.roots, 0, &[])),
        expected
    );
}

#[test]
fn two_spellings_under_one_musicbrainz_id_build_one_artist() {
    // The half of artist identity that needs no heuristic. Before this, a
    // library holding `Ozzy Osbourne` on one album and `O. Osbourne` on another
    // held two musicians, and every count, every listing and every page was
    // wrong by one.
    let file = |album: &str, artist: &str, mbid: Option<&str>| {
        let mut tags = RawTags::default();
        tags.insert("artist", artist);
        tags.insert("albumartist", artist);
        tags.insert("album", album);
        tags.insert("title", "A track");
        if let Some(mbid) = mbid {
            tags.insert("musicbrainz_artistid", mbid);
            tags.insert("musicbrainz_albumartistid", mbid);
        }
        ScannedFile {
            path: format!("/music/{artist}/{album}/01.flac"),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };

    let catalog = build(
        vec![
            file("Blizzard of Ozz", "Ozzy Osbourne", Some("ozzy")),
            file("Diary of a Madman", "Ozzy Osbourne", Some("ozzy")),
            file("Bark at the Moon", "O. Osbourne", Some("ozzy")),
        ],
        vec!["/music".to_string()],
        1,
        &[],
    );

    assert_eq!(catalog.artists.len(), 1, "one man, {:?}", catalog.artists);
    let ozzy = &catalog.artists[0];
    assert_eq!(
        ozzy.name, "Ozzy Osbourne",
        "and named by the spelling that names the most tracks, not by the \
         matching key and not by whichever file was read first"
    );
    assert_eq!(ozzy.key, "ozzy osbourne");
    assert_eq!(
        ozzy.mbid.as_deref(),
        Some("ozzy"),
        "the identifier that merged them is kept"
    );
    // Three albums, all his: the merge has to reach the credits and not only
    // the artist list, or a page would show one man with one album.
    assert_eq!(catalog.releases.len(), 3);
    assert!(
        catalog
            .releases
            .iter()
            .all(|r| r.album_artist_id == Some(ozzy.id))
    );
}

#[test]
fn without_an_identifier_two_spellings_stay_two_artists() {
    // The other half, and it is not this module's to solve: nobody on earth
    // knows that a particular `O. Osbourne` is Ozzy except the person whose
    // disk it is. Guessing from the strings is what would merge Angus Young
    // with Neil Young.
    let file = |artist: &str| {
        let mut tags = RawTags::default();
        tags.insert("artist", artist);
        tags.insert("albumartist", artist);
        tags.insert("album", "An album");
        tags.insert("title", "A track");
        ScannedFile {
            path: format!("/music/{artist}/01.flac"),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };
    let catalog = build(
        vec![file("Ozzy Osbourne"), file("O. Osbourne")],
        vec!["/music".to_string()],
        1,
        &[],
    );
    assert_eq!(catalog.artists.len(), 2, "{:?}", catalog.artists);
}

#[test]
fn two_artists_on_one_track_leave_their_identifiers_unpaired() {
    // A tag naming two artists arrives as one string that `split_artists` cuts
    // in two — on a semicolon here, one of the separators it treats as hard —
    // while the identifiers arrive as their own list in an order nothing
    // guarantees to match. Pairing by position would file an identifier against
    // whichever name sorted first: an invention, and the kind this program
    // refuses rather than arbitrates.
    let mut tags = RawTags::default();
    tags.insert("artist", "Queen; David Bowie");
    tags.insert("albumartist", "Queen; David Bowie");
    tags.insert("album", "Hot Space");
    tags.insert("title", "Under Pressure");
    tags.insert("musicbrainz_artistid", "queen-id");
    tags.insert("musicbrainz_artistid", "bowie-id");
    let catalog = build(
        vec![ScannedFile {
            path: "/music/Queen/Hot Space/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );
    assert_eq!(catalog.artists.len(), 2, "{:?}", catalog.artists);
    assert!(
        catalog.artists.iter().all(|a| a.mbid.is_none()),
        "neither is given an identifier on the strength of its position: {:?}",
        catalog.artists
    );
}

#[test]
fn a_collaboration_credit_is_two_artists_when_the_tags_say_which_two() {
    // `Rob Zombie & Ozzy Osbourne` reached the shelf as an *artist*, with one
    // track and one album, beside the real Ozzy — and four such rows made
    // `aede artist ozzy` an ambiguity between five. They are not artists; they
    // are credits nobody split, because `&` cannot be split safely from the
    // string alone: `Simon & Garfunkel` is one band.
    //
    // `ARTISTS` is the tag written for this, one value per artist, and a file
    // that carries it has already answered the question.
    let mut tags = RawTags::default();
    tags.insert("artist", "Rob Zombie & Ozzy Osbourne");
    tags.insert("artists", "Rob Zombie");
    tags.insert("artists", "Ozzy Osbourne");
    tags.insert("albumartist", "Rob Zombie");
    tags.insert("album", "Educated Horses");
    tags.insert("title", "Iron Head");

    let catalog = build(
        vec![ScannedFile {
            path: "/music/Rob Zombie/Educated Horses/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );

    let names: Vec<&str> = catalog.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["Rob Zombie", "Ozzy Osbourne"], "{names:?}");
    assert!(
        !names.iter().any(|n| n.contains('&')),
        "the joined credit is not an artist: {names:?}"
    );
}

#[test]
fn a_band_whose_name_holds_an_ampersand_is_still_one_band() {
    // The other side of the same coin, and the reason `&` is not a separator:
    // splitting the string would shatter Simon & Garfunkel, Earth, Wind & Fire
    // and every band like them. With no `ARTISTS` tag to say otherwise, the
    // name stands.
    let mut tags = RawTags::default();
    tags.insert("artist", "Simon & Garfunkel");
    tags.insert("albumartist", "Simon & Garfunkel");
    tags.insert("album", "Bookends");
    tags.insert("title", "America");
    let catalog = build(
        vec![ScannedFile {
            path: "/music/Simon & Garfunkel/Bookends/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );
    let names: Vec<&str> = catalog.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["Simon & Garfunkel"], "{names:?}");
}

#[test]
fn a_performer_tag_that_names_the_pair_and_then_each_of_them_names_two_people() {
    // Measured on a real file, and the last of the five rows `aede artist ozzy`
    // had to refuse between. `War Pigs (charity version)` carries
    // `PERFORMER=Ozzy Osbourne; Judas Priest; Judas Priest & Ozzy Osbourne`:
    // the pair, then each of them. `ARTISTS` cannot help here — this is not the
    // artist tag — but the list answers for itself, because the third value is
    // made of the first two and nothing else.
    let mut tags = RawTags::default();
    tags.insert("artist", "Judas Priest featuring Ozzy Osbourne");
    tags.insert("artists", "Judas Priest");
    tags.insert("artists", "Ozzy Osbourne");
    tags.insert("albumartist", "Judas Priest featuring Ozzy Osbourne");
    tags.insert(
        "performer",
        "Ozzy Osbourne; Judas Priest; Judas Priest & Ozzy Osbourne",
    );
    tags.insert("album", "War Pigs (charity version)");
    tags.insert("title", "War Pigs (charity version)");

    let catalog = build(
        vec![ScannedFile {
            path: "/music/War Pigs/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );

    let names: Vec<&str> = catalog.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        !names.iter().any(|n| n.contains('&')),
        "the joint credit is the same two people said again: {names:?}"
    );
}

#[test]
fn an_instrument_named_in_a_performer_tag_stays_on_the_credit() {
    let mut tags = RawTags::default();
    tags.insert("artist", "A Band");
    tags.insert("albumartist", "A Band");
    tags.insert("album", "An Album");
    tags.insert("title", "A Song");
    tags.insert("performer:electric guitar", "Alice Player");
    tags.insert("performer:bass", "Bob Player");
    let catalog = build(
        vec![ScannedFile {
            path: "/music/Album/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );

    let rich: Vec<_> = catalog
        .credits
        .iter()
        .filter(|credit| !credit.attributes.is_empty())
        .collect();
    assert_eq!(rich.len(), 2);
    assert_eq!(rich[0].role, "performer");
    assert_eq!(rich[0].attributes[0].name, "bass");
    assert_eq!(rich[0].source, "tags");
    assert_eq!(rich[1].attributes[0].name, "electric guitar");
}

#[test]
fn personnel_tags_preserve_track_and_explicit_edition_scopes() {
    let mut tags = RawTags::default();
    tags.insert("artist", "A Band");
    tags.insert("albumartist", "A Band");
    tags.insert("album", "An Album");
    tags.insert("title", "A Song");
    tags.insert("executive producer", "Jane Producer");
    tags.insert("assistant engineer", "Sam Engineer");
    tags.insert("album producer", "Rita Album");
    let catalog = build(
        vec![ScannedFile {
            path: "/music/Album/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );
    let named = |name: &str, role: &str, kind| {
        catalog.credits.iter().any(|credit| {
            credit.role == role
                && credit.entity_kind == kind
                && catalog
                    .artist(credit.artist_id)
                    .is_some_and(|artist| artist.name == name)
        })
    };
    assert!(named(
        "Jane Producer",
        "executive_producer",
        EntityKind::Track
    ));
    assert!(named(
        "Sam Engineer",
        "assistant_engineer",
        EntityKind::Track
    ));
    assert!(named("Rita Album", "producer", EntityKind::Release));
    assert!(!named(
        "Jane Producer",
        "executive_producer",
        EntityKind::Release
    ));
}

#[test]
fn classical_personnel_keeps_distinct_performance_roles() {
    let mut tags = RawTags::default();
    tags.insert("artist", "An Orchestra");
    tags.insert("albumartist", "An Orchestra");
    tags.insert("album", "A Symphony");
    tags.insert("title", "I. Allegro");
    tags.insert("orchestra", "An Orchestra");
    tags.insert("choir", "A Choir");
    tags.insert("soloists", "A Soloist");
    tags.insert("conductor", "A Conductor");
    tags.insert("composer", "A Composer");
    let catalog = build(
        vec![ScannedFile {
            path: "/music/Symphony/01.flac".into(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        1,
        &[],
    );
    for (name, role) in [
        ("An Orchestra", "orchestra"),
        ("A Choir", "choir"),
        ("A Soloist", "soloist"),
        ("A Conductor", "conductor"),
        ("A Composer", "composer"),
    ] {
        assert!(
            catalog.credits.iter().any(|credit| {
                credit.role == role
                    && credit.entity_kind == EntityKind::Track
                    && catalog
                        .artist(credit.artist_id)
                        .is_some_and(|artist| artist.name == name)
            }),
            "{name} as {role}"
        );
    }
    assert!(super::super::is_performing_role("orchestra"));
    assert!(super::super::is_performing_role("choir"));
    assert!(super::super::is_performing_role("soloist"));
    assert!(!super::super::is_performing_role("composer"));
}

#[test]
fn m0_audit_filename_titles_only_drop_an_admitted_track_prefix() {
    let cases = [
        (
            "2024 - Retrospective.flac",
            None,
            "2024 - Retrospective",
            None,
        ),
        ("0000 - Silence.flac", None, "0000 - Silence", None),
        ("- Interlude.flac", None, "- Interlude", None),
        ("_Prelude.flac", None, "_Prelude", None),
        ("01 - Intro.flac", None, "Intro", Some(1)),
        ("007_Theme.flac", None, "Theme", Some(7)),
        ("123 - Finale.flac", None, "Finale", Some(123)),
        ("123Finale.flac", None, "123Finale", None),
        ("2024.flac", None, "2024", None),
        ("01.flac", None, "01", Some(1)),
        ("Ordinary.flac", None, "Ordinary", None),
        (
            "2025 - Tagged.flac",
            Some("Declared title"),
            "Declared title",
            None,
        ),
    ];
    let scanned = cases
        .iter()
        .map(|(name, title, _, _)| {
            let mut tags = RawTags::default();
            tags.insert("artist", "Ensemble");
            tags.insert("album", "Album");
            if let Some(title) = title {
                tags.insert("title", *title);
            }
            ScannedFile {
                path: format!("/music/Album/{name}"),
                size: 20_000,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalog = build(scanned, vec!["/music".into()], 7, &[]);
    let json = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("filename-title-prefix");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&catalog, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let mut failures = Vec::new();
    for (phase, current) in [("built", &catalog), ("JSON", &json), ("SQLite", &sqlite)] {
        assert_eq!(current.tracks.len(), cases.len());
        for (name, _, title, number) in cases {
            let file = current
                .files
                .iter()
                .find(|file| file.path == format!("/music/Album/{name}"))
                .unwrap();
            let track = current
                .tracks
                .iter()
                .find(|track| track.file_id == file.id)
                .unwrap();
            let recording = current.recording(track.recording_id).unwrap();
            if track.title != title || recording.title != title || track.track_no != number {
                failures.push(format!("{phase}/{name}: track={:?}, recording={:?}, number={:?}; expected {title:?}/{number:?}", track.title, recording.title, track.track_no));
            }
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_background_vocals_remain_performances_in_queries_relations_and_legacy_graphs() {
    use crate::{model, query, store, user};

    fn check(catalog: &Catalog, phase: &str, failures: &mut Vec<String>) {
        let backing = catalog.find_artist("Backing Voice").unwrap().id;
        let band = catalog.find_artist("A Band").unwrap().id;
        let lead = catalog.find_artist("Lead Voice").unwrap().id;
        for id in 0..2 {
            assert!(
                catalog
                    .credits
                    .iter()
                    .any(|credit| credit.artist_id == backing
                        && credit.entity_kind == EntityKind::Track
                        && credit.entity_id == id
                        && credit.role == "background_vocals")
            );
        }
        for (what, actual, expected) in [
            (
                "performed tracks",
                catalog.performed_tracks_of_artist(backing),
                vec![0, 1],
            ),
            (
                "guest releases",
                catalog.guest_appearances(backing),
                vec![0, 1],
            ),
            (
                "non-performing contributions",
                catalog.writing_tracks_of_artist(backing),
                vec![],
            ),
            (
                "shared performances",
                catalog.tracks_in_common(backing, band),
                vec![0, 1],
            ),
        ] {
            if actual != expected {
                failures.push(format!(
                    "{phase}: {what}: {actual:?}, expected {expected:?}"
                ));
            }
        }
        // Existing vocal performances and non-performing personnel keep their scope.
        assert!(model::is_performing_role("vocal"));
        assert_eq!(catalog.performed_tracks_of_artist(lead), [0, 1]);
        assert_eq!(catalog.tracks_in_common(lead, band), [0, 1]);
        for name in ["Writer Only", "Producer Only"] {
            let id = catalog.find_artist(name).unwrap().id;
            assert!(catalog.performed_tracks_of_artist(id).is_empty());
            assert_eq!(catalog.writing_tracks_of_artist(id), [0, 1]);
            assert!(catalog.tracks_in_common(id, band).is_empty());
        }
        let neighbours: std::collections::BTreeSet<_> = catalog
            .neighbours_of_artist(backing)
            .into_iter()
            .map(|(artist, weight, _)| (artist.id, weight))
            .collect();
        let expected = [(band, 2), (lead, 2)].into_iter().collect();
        if neighbours != expected {
            failures.push(format!(
                "{phase}: collaborators {neighbours:?}, expected {expected:?}"
            ));
        }
        for release in &catalog.releases {
            let wanted = if release.is_compilation {
                model::COMPILATION_APPEARANCE
            } else {
                model::APPEARS_ON
            };
            for (source_kind, source_id, target_kind, target_id) in [
                (EntityKind::Artist, backing, EntityKind::Release, release.id),
                (EntityKind::Release, release.id, EntityKind::Artist, backing),
            ] {
                let kinds: Vec<_> = catalog
                    .relations
                    .iter()
                    .filter(|relation| {
                        relation.source_kind == source_kind
                            && relation.source_id == source_id
                            && relation.target_kind == target_kind
                            && relation.target_id == target_id
                    })
                    .map(|relation| relation.kind.as_str())
                    .collect();
                if kinds != [wanted] {
                    failures.push(format!("{phase}: {source_kind:?}->{target_kind:?} release{}: {kinds:?}, expected {wanted}", release.id));
                }
            }
        }
        let data = user::UserData::default();
        let context = query::Context::new(catalog, &data, user::LOCAL_USER);
        let cases: &[(&str, &[Id])] = &[
            ("artist:\"Backing Voice\"", &[0, 1]),
            ("performing:\"Backing Voice\"", &[0, 1]),
            ("guest:\"Backing Voice\"", &[0]),
            ("compilationartist:\"Backing Voice\"", &[1]),
            ("contributor:\"Backing Voice\"", &[]),
            ("with:\"Backing Voice\"", &[0, 1]),
            ("performing:\"Lead Voice\"", &[0, 1]),
            ("performing:\"Writer Only\"", &[]),
            ("performing:\"Producer Only\"", &[]),
            ("contributor:\"Writer Only\"", &[0, 1]),
            ("contributor:\"Producer Only\"", &[0, 1]),
        ];
        for (expression, expected) in cases {
            let actual = query::run(&query::parse(expression).unwrap(), &context);
            if actual != *expected {
                failures.push(format!(
                    "{phase}: {expression}: {actual:?}, expected {expected:?}"
                ));
            }
        }
    }

    let files = [false, true]
        .into_iter()
        .enumerate()
        .map(|(index, compilation)| {
            let mut item = track(
                &format!("/music/{index}/01.flac"),
                &[
                    ("artist", "A Band"),
                    (
                        "album",
                        if compilation {
                            "Compilation"
                        } else {
                            "Regular Album"
                        },
                    ),
                    (
                        "albumartist",
                        if compilation {
                            "Various Artists"
                        } else {
                            "A Band"
                        },
                    ),
                    ("title", "A Song"),
                    ("composer", "Writer Only"),
                    ("producer", "Producer Only"),
                    ("performer:vocals", "Lead Voice"),
                ],
                1000,
            );
            item.tags.insert(
                if compilation {
                    "backgroundvocals"
                } else {
                    "background vocals"
                },
                "Backing Voice",
            );
            if compilation {
                item.tags.insert("compilation", "1");
            }
            item
        })
        .collect();
    let built = build(files, vec!["/music".into()], 42, &[]);
    let directory = crate::store_lock::test_support::Directory::new("background_vocals_graph");
    let json = store::from_json(&store::to_json(&built)).unwrap();
    let path = directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&built, &path).unwrap();
    let sqlite = store::load_catalog_only(&path).unwrap().unwrap();
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        check(catalog, phase, &mut failures);
    }

    // Rule 6 classified this known local credit as writing and omitted its
    // collaborations. Loading that retained graph must rebuild the summaries.
    let backing = built.find_artist("Backing Voice").unwrap().id;
    let mut legacy = built.clone();
    legacy.relations.retain(|relation| {
        !(relation.kind == "collaborated"
            && ((relation.source_kind == EntityKind::Artist && relation.source_id == backing)
                || (relation.target_kind == EntityKind::Artist && relation.target_id == backing)))
    });
    for relation in &mut legacy.relations {
        if [model::APPEARS_ON, model::COMPILATION_APPEARANCE].contains(&relation.kind.as_str())
            && ((relation.source_kind == EntityKind::Artist && relation.source_id == backing)
                || (relation.target_kind == EntityKind::Artist && relation.target_id == backing))
        {
            relation.kind = model::CONTRIBUTED_TO.into();
        }
    }
    let mut document = store::to_json(&legacy);
    document.set("relation_rules", 6u32.into());
    let legacy_json = store::from_json(&document).unwrap();
    check(&legacy_json, "legacy rule6 JSON", &mut failures);
    store::save_catalog_only(&legacy, &path).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    let payload: String = connection
        .query_row("SELECT payload FROM catalog_header", [], |row| row.get(0))
        .unwrap();
    let mut header = crate::json::parse(&payload).unwrap();
    header.set("relation_rules", 6u32.into());
    connection
        .execute(
            "UPDATE catalog_header SET payload=?",
            [header.to_string_compact()],
        )
        .unwrap();
    connection.close().unwrap();
    let snapshot = std::fs::read(&path).unwrap();
    let legacy_sqlite = store::load_catalog_only(&path).unwrap().unwrap();
    check(&legacy_sqlite, "legacy rule6 SQLite", &mut failures);
    assert_eq!(std::fs::read(&path).unwrap(), snapshot);
    assert_eq!(
        store::to_json(&built).get("credit"),
        store::to_json(&legacy_json).get("credit")
    );
    assert_eq!(
        store::to_json(&built).get("credit"),
        store::to_json(&legacy_sqlite).get("credit")
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
