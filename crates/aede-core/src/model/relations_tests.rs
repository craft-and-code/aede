use super::*;
use crate::model::build;
use crate::model::tests::track;

#[test]
fn repeated_work_and_label_memberships_create_one_link_in_each_direction() {
    let mut catalog = build(
        vec![track(
            "/music/Album/01.flac",
            &[
                ("artist", "Artist"),
                ("album", "Album"),
                ("title", "Track"),
                ("musicbrainz_workid", "11111111-1111-4111-8111-111111111111"),
                ("label", "Independent"),
            ],
            60_000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let work = catalog.recordings[0].work_ids[0];
    let label = catalog.releases[0].label_ids[0];
    catalog.recordings[0].work_ids.push(work);
    catalog.releases[0].label_ids.push(label);
    let mut previous = crate::store::to_json(&catalog);
    previous.set("relation_rules", 13u32.into());
    let mut previous_relations = previous.get("relation").unwrap().as_arr().unwrap().to_vec();
    let duplicated: Vec<_> = previous_relations
        .iter()
        .filter(|relation| {
            relation.field_str("kind").is_some_and(|kind| {
                [PERFORMANCE_OF, HAS_RECORDING, RELEASED_BY, RELEASED].contains(&kind.as_str())
            })
        })
        .cloned()
        .collect();
    assert_eq!(duplicated.len(), 4);
    previous_relations.extend(duplicated);
    previous.set("relation", crate::json::Json::Arr(previous_relations));
    let loaded = crate::store::from_json(&previous).unwrap();

    assert_eq!(loaded.recordings[0].work_ids, [work, work]);
    assert_eq!(loaded.releases[0].label_ids, [label, label]);
    for kind in [PERFORMANCE_OF, HAS_RECORDING, RELEASED_BY, RELEASED] {
        let weights: Vec<_> = loaded
            .relations
            .iter()
            .filter(|relation| relation.kind == kind)
            .map(|relation| relation.weight)
            .collect();
        assert_eq!(weights, [1], "{kind}");
    }
}

#[test]
fn the_same_album_twice_is_linked_and_qualified() {
    // Same album in two folders: a copy when the encoding matches, another
    // edition when it does not. The model keeps both — they are two sets of
    // files — and says which case it is.
    let make = |folder: &str, codec: &str, rate: u32| {
        let mut f = track(
            &format!("{folder}/01.flac"),
            &[
                ("title", "Brand New God"),
                ("artist", "Danzig"),
                ("albumartist", "Danzig"),
                ("album", "Danzig 4"),
                ("tracknumber", "1"),
            ],
            120_000,
        );
        f.tags.properties.codec = codec.to_string();
        f.tags.properties.sample_rate = Some(rate);
        f.tags.properties.bit_depth = Some(if rate > 48_000 { 24 } else { 16 });
        f
    };
    let c = build(
        vec![
            make("/m/A", "flac", 44_100),
            make("/m/B", "flac", 44_100),
            make("/m/C", "flac", 96_000),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(c.releases.len(), 3, "three folders, three releases");
    let a = c.releases[0].id;
    let copies = c.related_releases(a, DUPLICATE);
    assert_eq!(copies.len(), 1, "one identical copy");
    let others = c.related_releases(a, OTHER_EDITION);
    assert_eq!(others.len(), 1, "one differently encoded copy");
    assert_ne!(copies[0], others[0]);
    // Symmetric: the link is navigable from either side.
    assert!(c.related_releases(copies[0], DUPLICATE).contains(&a));
}

#[test]
fn compilation_links_require_compatible_performers_or_a_shared_recording() {
    let recording = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    for (right_artist, shared_recording, linked) in [
        ("Cover Artist", false, false),
        ("Original Artist", false, true),
        ("Cover Artist", true, true),
        ("", false, true),
    ] {
        let files = [("original", "Original Artist"), ("other", right_artist)]
            .into_iter()
            .map(|(folder, artist)| {
                let mut file = track(
                    &format!("/music/{folder}/01.flac"),
                    &[
                        ("album", "Tribute"),
                        ("title", "Song"),
                        ("tracknumber", "1"),
                        ("compilation", "1"),
                        ("artist", artist),
                    ],
                    60_000,
                );
                if shared_recording {
                    file.tags.insert("musicbrainz_recordingid", recording);
                }
                file
            })
            .collect();
        let catalog = build(files, vec!["/music".into()], 0, &[]);
        assert_eq!(catalog.releases.len(), 2);
        assert!(
            catalog
                .releases
                .iter()
                .all(|release| release.is_compilation)
        );
        assert_eq!(
            catalog.related_releases(0, DUPLICATE),
            if linked { vec![1] } else { vec![] }
        );
        assert!(catalog.related_releases(0, OTHER_EDITION).is_empty());

        if !linked {
            let mut stale = catalog.clone();
            for (source_id, target_id) in [(0, 1), (1, 0)] {
                stale.relations.push(Relation {
                    source_kind: EntityKind::Release,
                    source_id,
                    target_kind: EntityKind::Release,
                    target_id,
                    kind: DUPLICATE.into(),
                    weight: 1,
                    source: "tags".into(),
                });
            }
            let mut document = crate::store::to_json(&stale);
            document.set("relation_rules", 14u32.into());
            let reloaded = crate::store::from_json(&document).unwrap();
            assert!(reloaded.related_releases(0, DUPLICATE).is_empty());
        }
    }
}

#[test]
fn edition_quality_normalizes_cached_encoding_placeholders() {
    let make = |folder: &str, placeholders: bool, bitrate_kbps| {
        let mut file = track(
            &format!("/m/{folder}/Song.flac"),
            &[("artist", "Band"), ("album", "Record"), ("title", "Song")],
            60_000,
        );
        let properties = &mut file.tags.properties;
        if placeholders {
            properties.codec = " FLAC\t".into();
            properties.sample_rate = Some(0);
            properties.bit_depth = Some(0);
            properties.channels = Some(0);
        }
        properties.bitrate_kbps = bitrate_kbps;
        file
    };
    let catalog = build(
        vec![
            make("A", true, Some(320)),
            make("B", false, Some(320)),
            make("C", true, Some(480)),
            make("D", true, Some(0)),
            make("E", false, None),
        ],
        vec!["/m".into()],
        0,
        &[],
    );

    assert_eq!(catalog.related_releases(0, DUPLICATE), [1]);
    assert!(catalog.related_releases(2, DUPLICATE).is_empty());
    assert_eq!(catalog.related_releases(3, DUPLICATE), [4]);
    assert!(catalog.related_releases(0, OTHER_EDITION).contains(&2));
}

#[test]
fn album_links_keep_track_zero_distinct_from_an_unnumbered_track() {
    let make = |folder: &str, number: Option<&str>| {
        let mut file = track(
            &format!("/m/{folder}/Song.flac"),
            &[("artist", "Band"), ("album", "Record"), ("title", "Song")],
            60_000,
        );
        if let Some(number) = number {
            file.tags.insert("tracknumber", number);
        }
        file
    };
    let catalog = build(
        vec![make("A", Some("0")), make("B", None), make("C", Some("0"))],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(catalog.tracks[0].track_no, Some(0));
    assert_eq!(catalog.tracks[1].track_no, None);

    let mut stale = catalog.clone();
    for (source_id, target_id) in [(0, 1), (1, 0)] {
        stale.relations.push(Relation {
            source_kind: EntityKind::Release,
            source_id,
            target_kind: EntityKind::Release,
            target_id,
            kind: DUPLICATE.into(),
            weight: 1,
            source: "tags".into(),
        });
    }
    let mut document = crate::store::to_json(&stale);
    document.set("relation_rules", 12u32.into());
    let reloaded = crate::store::from_json(&document).unwrap();

    for catalog in [&catalog, &reloaded] {
        assert_eq!(catalog.related_releases(0, DUPLICATE), [2]);
        assert!(catalog.related_releases(1, DUPLICATE).is_empty());
        assert!(catalog.related_releases(0, OTHER_EDITION).is_empty());
    }
}

#[test]
fn explicit_release_groups_constrain_tag_based_album_links() {
    let group = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let other_group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let same_group = group.to_ascii_uppercase();
    for (right_group, right_rate, expected) in [
        (Some(other_group), 44_100, None),
        (Some(other_group), 96_000, None),
        (Some(same_group.as_str()), 44_100, Some(DUPLICATE)),
        (None, 96_000, Some(OTHER_EDITION)),
    ] {
        let files = [("a", Some(group), 44_100), ("b", right_group, right_rate)]
            .into_iter()
            .map(|(folder, group, rate)| {
                let mut file = track(
                    &format!("/music/{folder}/01.flac"),
                    &[
                        ("album", "Record"),
                        ("title", "Song"),
                        ("artist", "Band"),
                        ("tracknumber", "1"),
                    ],
                    60_000,
                );
                if let Some(group) = group {
                    file.tags.insert("musicbrainz_releasegroupid", group);
                }
                file.tags.properties.sample_rate = Some(rate);
                file
            })
            .collect();
        let built = build(files, vec!["/music".into()], 0, &[]);
        assert_eq!(built.releases.len(), 2);

        let mut legacy = built.clone();
        if expected.is_none() {
            let old_kind = if right_rate == 44_100 {
                DUPLICATE
            } else {
                OTHER_EDITION
            };
            for (source_id, target_id) in [(0, 1), (1, 0)] {
                legacy.relations.push(Relation {
                    source_kind: EntityKind::Release,
                    source_id,
                    target_kind: EntityKind::Release,
                    target_id,
                    kind: old_kind.into(),
                    weight: 1,
                    source: "tags".into(),
                });
            }
        }
        let mut document = crate::store::to_json(&legacy);
        document.set("relation_rules", 8u32.into());
        let reloaded = crate::store::from_json(&document).unwrap();
        for catalog in [&built, &reloaded] {
            for (source, target) in [(0, 1), (1, 0)] {
                for kind in [DUPLICATE, OTHER_EDITION] {
                    let links = if expected == Some(kind) {
                        vec![target]
                    } else {
                        Vec::new()
                    };
                    assert_eq!(catalog.related_releases(source, kind), links);
                }
            }
        }
    }
}

#[test]
fn a_compilation_is_not_a_copy_of_an_ordinary_album_with_no_album_artist() {
    let make = |folder: &str, compilation: bool| {
        let mut file = track(
            &format!("/music/{folder}/01.flac"),
            &[("album", "Record"), ("title", "Song"), ("tracknumber", "1")],
            60_000,
        );
        if compilation {
            file.tags.insert("compilation", "1");
        }
        file
    };
    let catalog = build(
        vec![make("A", false), make("B", true), make("C", true)],
        vec!["/music".into()],
        0,
        &[],
    );
    assert_eq!(catalog.releases.len(), 3);
    assert!(
        catalog
            .releases
            .iter()
            .all(|release| release.album_artist_id.is_none())
    );

    let mut legacy = catalog.clone();
    for (source_id, target_id) in [(0, 1), (1, 0)] {
        legacy.relations.push(Relation {
            source_kind: EntityKind::Release,
            source_id,
            target_kind: EntityKind::Release,
            target_id,
            kind: DUPLICATE.into(),
            weight: 1,
            source: "tags".into(),
        });
    }
    let mut raw = crate::store::to_json(&legacy);
    raw.set("relation_rules", 9u32.into());
    let reloaded = crate::store::from_json(&raw).unwrap();
    for graph in [&catalog, &reloaded] {
        assert!(graph.related_releases(0, DUPLICATE).is_empty());
        assert!(graph.related_releases(0, OTHER_EDITION).is_empty());
        assert_eq!(graph.related_releases(1, DUPLICATE), [2]);
        assert_eq!(graph.related_releases(2, DUPLICATE), [1]);
    }
}

#[test]
fn duplicate_album_inference_respects_each_recording_identity() {
    let first = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let other = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let upper = first.to_ascii_uppercase();
    for (right_uuid, right_rate, expected) in [
        (Some(other), 44_100, None),
        (Some(other), 96_000, None),
        (Some(upper.as_str()), 44_100, Some(DUPLICATE)),
        (Some(upper.as_str()), 96_000, Some(OTHER_EDITION)),
        (None, 44_100, Some(DUPLICATE)),
        (Some("unknown"), 44_100, Some(DUPLICATE)),
    ] {
        let scanned = [("a", Some(first), 44_100), ("b", right_uuid, right_rate)]
            .into_iter()
            .map(|(folder, uuid, rate)| {
                let mut file = track(
                    &format!("/music/{folder}/01.flac"),
                    &[
                        ("album", "Record"),
                        ("title", "Song"),
                        ("artist", "Band"),
                        ("tracknumber", "1"),
                    ],
                    60_000,
                );
                if let Some(uuid) = uuid {
                    file.tags.insert("musicbrainz_recordingid", uuid);
                }
                file.tags.properties.sample_rate = Some(rate);
                file
            })
            .collect();
        let built = build(scanned, vec!["/music".into()], 0, &[]);
        assert_eq!(built.releases.len(), 2);

        let mut legacy = built.clone();
        if expected.is_none() {
            let old_kind = if right_rate == 44_100 {
                DUPLICATE
            } else {
                OTHER_EDITION
            };
            legacy
                .relations
                .retain(|relation| relation.kind != old_kind);
            for (source_id, target_id) in [(0, 1), (1, 0)] {
                legacy.relations.push(Relation {
                    source_kind: EntityKind::Release,
                    source_id,
                    target_kind: EntityKind::Release,
                    target_id,
                    kind: old_kind.into(),
                    weight: 1,
                    source: "tags".into(),
                });
            }
        }
        let mut document = crate::store::to_json(&legacy);
        document.set("relation_rules", 10u32.into());
        let reloaded = crate::store::from_json(&document).unwrap();
        let directory = crate::store_lock::test_support::Directory::new("doctor_recording_uuids");
        let path = directory.path().join(crate::store::sqlite::FILE);
        crate::store::save_catalog_only(&legacy, &path).unwrap();
        let connection = rusqlite::Connection::open(&path).unwrap();
        let payload: String = connection
            .query_row("SELECT payload FROM catalog_header", [], |row| row.get(0))
            .unwrap();
        let mut header = crate::json::parse(&payload).unwrap();
        header.set("relation_rules", 10u32.into());
        connection
            .execute(
                "UPDATE catalog_header SET payload=?",
                [header.to_string_compact()],
            )
            .unwrap();
        connection.close().unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), snapshot);

        for catalog in [&built, &reloaded, &sqlite] {
            for (source, target) in [(0, 1), (1, 0)] {
                for kind in [DUPLICATE, OTHER_EDITION] {
                    let links = if expected == Some(kind) {
                        vec![target]
                    } else {
                        Vec::new()
                    };
                    assert_eq!(catalog.related_releases(source, kind), links);
                }
            }
        }
    }
}

#[test]
fn album_duplicate_suggestions_require_known_positive_durations() {
    for (left, right) in [
        (None, None),
        (None, Some(60_000)),
        (Some(0), Some(0)),
        (Some(1_000), Some(0)),
        (Some(60_000), Some(62_000)),
    ] {
        let files = [("A", left), ("B", right)]
            .into_iter()
            .map(|(edition, duration)| {
                let mut file = track(
                    &format!("/music/{edition}/01.flac"),
                    &[("artist", "Band"), ("album", "Record"), ("title", "Song")],
                    60_000,
                );
                file.tags.properties.duration_ms = duration;
                file
            })
            .collect();
        let catalog = build(files, vec!["/music".into()], 0, &[]);
        let expected = matches!((left, right), (Some(a), Some(b)) if a > 0 && b > 0);
        let mut old = catalog.clone();
        old.relations.retain(|relation| relation.kind != DUPLICATE);
        for (source_id, target_id) in [(0, 1), (1, 0)] {
            old.relations.push(Relation {
                source_kind: EntityKind::Release,
                source_id,
                target_kind: EntityKind::Release,
                target_id,
                kind: DUPLICATE.into(),
                weight: 1,
                source: "tags".into(),
            });
        }
        let mut saved = crate::store::to_json(&old);
        saved.set("relation_rules", 3u32.into());
        let loaded = crate::store::from_json(&saved).unwrap();
        for current in [&catalog, &loaded] {
            assert_eq!(
                !current.related_releases(0, DUPLICATE).is_empty(),
                expected,
                "{left:?} and {right:?}"
            );
            assert_eq!(current.files.len(), 2);
            assert_eq!(current.tracks[0].duration_ms, left);
            assert_eq!(current.tracks[1].duration_ms, right);
        }
    }
}

#[test]
fn edition_links_use_literal_symbols_and_treat_disc_zero_as_disc_one() {
    let scenarios = [
        (["!!!", "???"], ["Song", "Song"], ["1", "1"], false),
        (["Record", "Record"], ["!", "?"], ["1", "1"], false),
        (["!!!", "!!!"], ["!", "!"], ["0", "1"], true),
        (["Record", "Récórd"], ["Song", "song"], ["1", "1"], true),
        (["Record", "Record"], ["Song", "Song"], ["1", "2"], false),
    ];
    let directory = crate::store_lock::test_support::Directory::new("edition_link_titles");
    let path = directory.path().join(crate::store::sqlite::FILE);
    for (albums, titles, discs, expected) in scenarios {
        let files = (0..2)
            .map(|index| {
                track(
                    &format!("/music/copy-{index}/01.flac"),
                    &[
                        ("album", albums[index]),
                        ("title", titles[index]),
                        ("artist", "Band"),
                        ("tracknumber", "1"),
                        ("discnumber", discs[index]),
                    ],
                    60_000,
                )
            })
            .collect();
        let built = build(files, vec!["/music".into()], 10, &[]);
        assert_eq!(built.releases.len(), 2);

        let mut legacy = built.clone();
        legacy
            .relations
            .retain(|relation| relation.kind != DUPLICATE);
        if !expected {
            for (source_id, target_id) in [(0, 1), (1, 0)] {
                legacy.relations.push(Relation {
                    source_kind: EntityKind::Release,
                    source_id,
                    target_kind: EntityKind::Release,
                    target_id,
                    kind: DUPLICATE.into(),
                    weight: 1,
                    source: "tags".into(),
                });
            }
        }
        let mut document = crate::store::to_json(&legacy);
        document.set("relation_rules", 7u32.into());
        let prior_json = crate::store::from_json(&document).unwrap();
        crate::store::save_catalog_only(&legacy, &path).unwrap();
        let sql = rusqlite::Connection::open(&path).unwrap();
        let payload: String = sql
            .query_row("SELECT payload FROM catalog_header", [], |row| row.get(0))
            .unwrap();
        let mut header = crate::json::parse(&payload).unwrap();
        header.set("relation_rules", 7u32.into());
        sql.execute(
            "UPDATE catalog_header SET payload=?",
            [header.to_string_compact()],
        )
        .unwrap();
        sql.close().unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        let prior_sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), snapshot);

        for (phase, catalog) in [
            ("build", &built),
            ("older JSON", &prior_json),
            ("older SQLite", &prior_sqlite),
        ] {
            for (source, target) in [(0, 1), (1, 0)] {
                assert_eq!(
                    catalog.related_releases(source, DUPLICATE),
                    if expected { vec![target] } else { Vec::new() },
                    "{phase}: {albums:?}, {titles:?}, {discs:?}"
                );
                assert!(catalog.related_releases(source, OTHER_EDITION).is_empty());
                assert_eq!(
                    catalog.track(source).unwrap().disc_no,
                    discs[source as usize].parse().ok()
                );
            }
        }
    }
}

#[test]
fn empty_editions_do_not_supply_evidence_of_a_duplicate() {
    let mut catalog = Catalog {
        releases: (0..2)
            .map(|id| super::super::Release {
                id,
                title: "Record".into(),
                key: "record".into(),
                folder: format!("/music/copy-{id}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    rebuild_relations(&mut catalog);
    assert!(catalog.related_releases(0, DUPLICATE).is_empty());
    assert!(catalog.related_releases(0, OTHER_EDITION).is_empty());
}

#[test]
fn two_editions_in_two_folders_stay_two_releases() {
    // Same title, same artist, different folder: two pressings of one
    // record must not be merged into a single release.
    let fields = [
        ("title", "So What"),
        ("artist", "Miles Davis"),
        ("albumartist", "Miles Davis"),
        ("album", "Kind of Blue"),
    ];
    let c = build(
        vec![
            track("/m/Miles Davis/Kind of Blue/01.flac", &fields, 1000),
            track(
                "/m/Miles Davis/Kind of Blue (2011 remaster)/01.flac",
                &fields,
                1000,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(c.releases.len(), 2, "the folder tells the editions apart");
    assert_eq!(c.artists.len(), 1, "but the artist is shared");
}

#[test]
fn albums_with_different_disc_positions_are_not_duplicate_track_lists() {
    let make = |edition: &str, disc: u32, title: &str| {
        let disc_tag = disc.to_string();
        track(
            &format!("/m/{edition}/Disc {disc}/01.flac"),
            &[
                ("title", title),
                ("artist", "Band"),
                ("albumartist", "Band"),
                ("album", "Record"),
                ("tracknumber", "1"),
                ("discnumber", &disc_tag),
            ],
            60_000,
        )
    };
    let catalog = build(
        vec![
            make("A", 1, "First"),
            make("A", 2, "Second"),
            make("B", 1, "Second"),
            make("B", 2, "First"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(catalog.releases.len(), 2);
    // Loading rules from before disc positions were compared repairs the old
    // false positive without rescanning the files.
    let mut previous = catalog.clone();
    for (source_id, target_id) in [(0, 1), (1, 0)] {
        previous.relations.push(Relation {
            source_kind: EntityKind::Release,
            source_id,
            target_kind: EntityKind::Release,
            target_id,
            kind: DUPLICATE.into(),
            weight: 1,
            source: "tags".into(),
        });
    }
    let mut saved = crate::store::to_json(&previous);
    saved.set("relation_rules", 2u32.into());
    let loaded = crate::store::from_json(&saved).expect("upgrade the inferred relations");
    for catalog in [&catalog, &loaded] {
        for release in &catalog.releases {
            assert!(catalog.related_releases(release.id, DUPLICATE).is_empty());
            assert!(
                catalog
                    .related_releases(release.id, OTHER_EDITION)
                    .is_empty()
            );
        }
    }
}

#[test]
fn encoding_quality_is_compared_per_track_instead_of_per_album_set() {
    let make = |edition: &str, number: u32, codec: &str| {
        let number = number.to_string();
        let mut file = track(
            &format!("/m/{edition}/{number}.{codec}"),
            &[
                ("title", &format!("Song {number}")),
                ("artist", "Band"),
                ("albumartist", "Band"),
                ("album", "Record"),
                ("tracknumber", &number),
            ],
            60_000,
        );
        file.tags.properties.codec = codec.into();
        file.tags.properties.lossless = codec == "flac";
        file.tags.properties.sample_rate = Some(44_100);
        file.tags.properties.bit_depth = (codec == "flac").then_some(16);
        file.tags.properties.bitrate_kbps = (codec == "mp3").then_some(320);
        file
    };
    let catalog = build(
        vec![
            make("A", 1, "flac"),
            make("A", 2, "mp3"),
            make("B", 1, "mp3"),
            make("B", 2, "flac"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    assert_eq!(catalog.releases.len(), 2);
    let mut previous = catalog.clone();
    for relation in &mut previous.relations {
        if relation.kind == OTHER_EDITION {
            relation.kind = DUPLICATE.into();
        }
    }
    let mut saved = crate::store::to_json(&previous);
    saved.set("relation_rules", 2u32.into());
    let loaded = crate::store::from_json(&saved).expect("upgrade per-track quality comparisons");
    for catalog in [&catalog, &loaded] {
        for release in &catalog.releases {
            assert!(catalog.related_releases(release.id, DUPLICATE).is_empty());
            assert_eq!(catalog.related_releases(release.id, OTHER_EDITION).len(), 1);
        }
    }
}

#[test]
fn encoding_follows_corresponding_tracks_even_when_their_title_and_number_match() {
    let make = |folder: &str, position: u32, duration, rate| {
        let mut file = track(
            &format!("/library/{folder}/{position}.flac"),
            &[
                ("artist", "Band"),
                ("album", "Edited Takes"),
                ("title", "Take"),
                ("tracknumber", "1"),
            ],
            duration,
        );
        file.tags.properties.sample_rate = Some(rate);
        file
    };
    let built = build(
        vec![
            make("A", 1, 30_000, 44_100),
            make("A", 2, 60_000, 96_000),
            make("B", 1, 30_000, 96_000),
            make("B", 2, 60_000, 44_100),
            make("C", 1, 60_000, 96_000),
            make("C", 2, 30_000, 44_100),
        ],
        vec!["/library".into()],
        1,
        &[],
    );
    let mut previous = built.clone();
    for relation in &mut previous.relations {
        if relation.kind == OTHER_EDITION {
            relation.kind = DUPLICATE.into();
        }
    }
    let mut saved = crate::store::to_json(&previous);
    saved.set("relation_rules", 15u32.into());
    let loaded = crate::store::from_json(&saved).unwrap();
    for catalog in [&built, &loaded] {
        assert_eq!(catalog.related_releases(0, DUPLICATE), [2]);
        assert_eq!(catalog.related_releases(0, OTHER_EDITION), [1]);
    }
}

#[test]
fn different_channels_or_exact_sample_rates_are_other_editions() {
    for (left, right) in [
        ((1, 44_100), (2, 44_100)),
        ((2, 44_100), (6, 44_100)),
        ((2, 44_090), (2, 44_110)),
        ((2, 44_100), (2, 44_100)),
    ] {
        let files = [("A", left), ("B", right)]
            .into_iter()
            .map(|(edition, (channels, rate))| {
                let mut file = track(
                    &format!("/music/{edition}/01.flac"),
                    &[
                        ("artist", "Band"),
                        ("album", "Record"),
                        ("title", "Song"),
                        ("tracknumber", "1"),
                    ],
                    60_000,
                );
                file.tags.properties.codec = "flac".into();
                file.tags.properties.lossless = true;
                file.tags.properties.sample_rate = Some(rate);
                file.tags.properties.bit_depth = Some(16);
                file.tags.properties.channels = Some(channels);
                file
            })
            .collect();
        let catalog = build(files, vec!["/music".into()], 0, &[]);
        assert_eq!(
            catalog.files[0].properties.quality_label(),
            catalog.files[1].properties.quality_label(),
            "a display label can hide a difference in audio properties"
        );
        let mut previous = catalog.clone();
        for relation in &mut previous.relations {
            if relation.kind == OTHER_EDITION {
                relation.kind = DUPLICATE.into();
            }
        }
        let mut saved = crate::store::to_json(&previous);
        saved.set("relation_rules", 4u32.into());
        let loaded = crate::store::from_json(&saved).unwrap();
        for current in [&catalog, &loaded] {
            let different_quality = left != right;
            assert_eq!(
                current.related_releases(0, DUPLICATE).len(),
                usize::from(!different_quality),
                "{left:?} and {right:?}"
            );
            assert_eq!(
                current.related_releases(0, OTHER_EDITION).len(),
                usize::from(different_quality)
            );
            let issues = crate::doctor::diagnose(current, &crate::sources::Sources::default());
            assert_eq!(
                issues
                    .iter()
                    .filter(|issue| issue.kind == crate::doctor::IssueKind::DuplicateAlbum)
                    .count(),
                usize::from(!different_quality)
            );
            assert_eq!(
                issues
                    .iter()
                    .filter(|issue| issue.kind == crate::doctor::IssueKind::OtherEdition)
                    .count(),
                usize::from(different_quality)
            );
            assert_eq!(current.files.len(), 2);
            for (file, (channels, rate)) in current.files.iter().zip([left, right]) {
                assert_eq!(file.properties.channels, Some(channels));
                assert_eq!(file.properties.sample_rate, Some(rate));
                assert_eq!(file.properties.duration_ms, Some(60_000));
                assert_eq!(
                    file.path,
                    format!("/music/{}/01.flac", if file.id == 0 { "A" } else { "B" })
                );
                assert_eq!(file.size, catalog.files[file.id as usize].size);
                assert_eq!(file.mtime, catalog.files[file.id as usize].mtime);
            }
        }
    }
}

#[test]
fn every_canonical_object_link_is_navigable_both_ways() {
    let c = build(
        vec![track(
            "/m/Band/Record/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Band"),
                ("albumartist", "Band"),
                ("album", "Record"),
                ("label", "A Label"),
                ("musicbrainz_recordingid", "recording-id"),
                ("musicbrainz_workid", "work-id"),
                ("musicbrainz_releasegroupid", "group-id"),
                ("performer", "Guest"),
                ("composer", "Writer"),
            ],
            1000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let track = &c.tracks[0];
    let recording = &c.recordings[0];
    let release = &c.releases[0];
    let work = &c.works[0];
    let group = &c.release_groups[0];
    let label = &c.labels[0];
    let band = c.find_artist("Band").expect("band");
    let guest = c.find_artist("Guest").expect("guest");
    let writer = c.find_artist("Writer").expect("writer");

    assert_eq!(
        c.related_entities(
            EntityKind::Track,
            track.id,
            PLACEMENT_OF,
            EntityKind::Recording
        ),
        vec![recording.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Recording,
            recording.id,
            PLACED_AS,
            EntityKind::Track
        ),
        vec![track.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Recording,
            recording.id,
            PERFORMANCE_OF,
            EntityKind::Work
        ),
        vec![work.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Work,
            work.id,
            HAS_RECORDING,
            EntityKind::Recording
        ),
        vec![recording.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Release,
            release.id,
            EDITION_OF,
            EntityKind::ReleaseGroup
        ),
        vec![group.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::ReleaseGroup,
            group.id,
            HAS_EDITION,
            EntityKind::Release
        ),
        vec![release.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Release,
            release.id,
            RELEASED_BY,
            EntityKind::Label
        ),
        vec![label.id]
    );
    assert_eq!(
        c.related_entities(EntityKind::Label, label.id, RELEASED, EntityKind::Release),
        vec![release.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Artist,
            band.id,
            DISCOGRAPHY,
            EntityKind::Release
        ),
        vec![release.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Artist,
            guest.id,
            APPEARS_ON,
            EntityKind::Release
        ),
        vec![release.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Artist,
            writer.id,
            CONTRIBUTED_TO,
            EntityKind::Release
        ),
        vec![release.id]
    );
    assert_eq!(
        c.related_entities(
            EntityKind::Artist,
            writer.id,
            "credit:composer",
            EntityKind::Recording
        ),
        vec![recording.id]
    );
}

#[test]
fn a_compilation_appearance_is_not_a_discography_or_guest_album() {
    let c = build(
        vec![track(
            "/m/Various/Collection/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Guest"),
                ("albumartist", "Various Artists"),
                ("album", "Collection"),
                ("compilation", "1"),
            ],
            1000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let guest = c.find_artist("Guest").expect("guest");
    let release = &c.releases[0];
    assert_eq!(
        c.related_entities(
            EntityKind::Artist,
            guest.id,
            COMPILATION_APPEARANCE,
            EntityKind::Release
        ),
        vec![release.id]
    );
    assert!(
        c.related_entities(
            EntityKind::Artist,
            guest.id,
            APPEARS_ON,
            EntityKind::Release
        )
        .is_empty()
    );
    assert!(
        c.related_entities(
            EntityKind::Artist,
            guest.id,
            DISCOGRAPHY,
            EntityKind::Release
        )
        .is_empty()
    );
}
