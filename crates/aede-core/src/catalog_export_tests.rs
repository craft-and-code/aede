use super::*;

#[test]
fn table_json_preserves_wide_integer_cells_and_existing_scalar_types() {
    let header = [
        "duration_ms",
        "size_bytes",
        "tracks",
        "lossless",
        "title",
        "year",
    ];
    let mut failures = Vec::new();
    for expected in [
        0,
        42,
        (1u64 << 53) - 1,
        1u64 << 53,
        (1u64 << 53) + 1,
        (1u64 << 53) + 3,
        i64::MAX as u64,
        u64::MAX,
    ] {
        let rows = vec![vec![
            expected.to_string(),
            expected.to_string(),
            expected.to_string(),
            "false".into(),
            "Song \"quoted\"\n\u{1b}[31mred".into(),
            String::new(),
        ]];
        let output = rows_json(&header, &rows);
        let parsed: serde_json::Value = serde_json::from_str(&output).unwrap();
        for field in ["duration_ms", "size_bytes", "tracks"] {
            if parsed[0][field].as_u64() != Some(expected) {
                failures.push(format!(
                    "{field} expected {expected}, exported {}",
                    parsed[0][field]
                ));
            }
        }
        assert_eq!(parsed[0]["lossless"].as_bool(), Some(false));
        assert_eq!(parsed[0]["title"].as_str(), Some(rows[0][4].as_str()));
        assert!(parsed[0]["year"].is_null());
        assert!(csv(&header, &rows, ',').contains(&expected.to_string()));
    }
    let rows = vec![vec![
        "1.5".into(),
        "-2".into(),
        "text".into(),
        "true".into(),
    ]];
    let parsed: serde_json::Value = serde_json::from_str(&rows_json(
        &["duration_ms", "year", "tracks", "lossless"],
        &rows,
    ))
    .unwrap();
    assert_eq!(parsed[0]["duration_ms"].as_f64(), Some(1.5));
    assert_eq!(parsed[0]["year"].as_i64(), Some(-2));
    assert_eq!(parsed[0]["tracks"].as_str(), Some("text"));
    assert_eq!(parsed[0]["lossless"].as_bool(), Some(true));
    assert_eq!(rows_json(&header, &[]), "[]");
    assert!(
        failures.is_empty(),
        "table JSON rounded integer cells: {failures:#?}"
    );
}

#[test]
fn track_exports_prefer_the_tracks_own_year_and_use_the_edition_as_a_fallback() {
    use crate::model::{AudioFile, Release};

    let catalog = Catalog {
        releases: vec![Release {
            year: Some(2000),
            ..Default::default()
        }],
        tracks: [Some(0), Some(0), None, None]
            .into_iter()
            .enumerate()
            .map(|(id, release_id)| Track {
                id: id as Id,
                file_id: id as Id,
                release_id,
                ..Default::default()
            })
            .collect(),
        files: [Some("1972-06"), None, Some("1993"), Some("unknown")]
            .into_iter()
            .enumerate()
            .map(|(id, date)| AudioFile {
                id: id as Id,
                tags: date
                    .map(|date| ("date".into(), vec![date.into()]))
                    .into_iter()
                    .collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };

    let (header, rows) = track_rows(&catalog, &[0, 1, 2, 3]);
    let year = header.iter().position(|&name| name == "year").unwrap();
    let cells: Vec<_> = rows.iter().map(|row| row[year].as_str()).collect();
    assert_eq!(cells, ["1972", "2000", "1993", ""]);
    let json: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
    assert_eq!(json[0]["year"], 1972);
    assert_eq!(json[1]["year"], 2000);
    assert_eq!(json[2]["year"], 1993);
    assert!(json[3]["year"].is_null());

    let (header, rows) = album_rows(&catalog, &[0]);
    let year = header.iter().position(|&name| name == "year").unwrap();
    assert_eq!(rows[0][year], "2000");
}

#[test]
fn lossless_export_is_unknown_without_audio_properties() {
    use crate::model::{AudioFile, Release, Track};
    use crate::tags::AudioProperties;

    let catalog = Catalog {
        releases: vec![
            Release {
                id: 0,
                title: "Empty edition".into(),
                ..Default::default()
            },
            Release {
                id: 1,
                track_ids: vec![0],
                ..Default::default()
            },
            Release {
                id: 2,
                track_ids: vec![0, 1],
                ..Default::default()
            },
            Release {
                id: 3,
                track_ids: vec![0, 1, 2],
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                file_id: 0,
                ..Default::default()
            },
            Track {
                id: 1,
                file_id: 2,
                ..Default::default()
            },
            Track {
                id: 2,
                file_id: 1,
                ..Default::default()
            },
        ],
        files: vec![
            AudioFile {
                id: 0,
                properties: AudioProperties {
                    codec: "flac".into(),
                    lossless: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            AudioFile {
                id: 1,
                properties: AudioProperties {
                    codec: "mp3".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    for ((header, rows), expected) in [
        (
            album_rows(&catalog, &[0, 1, 2, 3]),
            vec![None, Some(true), None, Some(false)],
        ),
        (
            track_rows(&catalog, &[0, 1, 2]),
            vec![Some(true), None, Some(false)],
        ),
    ] {
        let column = header.iter().position(|&name| name == "lossless").unwrap();
        let json: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
        for (index, expected) in expected.into_iter().enumerate() {
            assert_eq!(rows[index][column], number(expected));
            assert_eq!(json[index]["lossless"], serde_json::json!(expected));
        }
    }
}

#[test]
fn album_exports_keep_label_order_without_repeating_the_same_association() {
    use crate::model::{Label, Release};

    let catalog = Catalog {
        releases: vec![Release {
            title: "Album".into(),
            key: "album".into(),
            label_ids: vec![1, 0, 1, 2, 0],
            ..Default::default()
        }],
        labels: [("Other", "first"), ("Label", "second"), ("Label", "third")]
            .into_iter()
            .enumerate()
            .map(|(id, (name, mbid))| Label {
                id: id as Id,
                name: name.into(),
                key: name.to_ascii_lowercase(),
                mbid: Some(mbid.into()),
            })
            .collect(),
        ..Default::default()
    };
    let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    assert_eq!(retained.releases[0].label_ids, [1, 0, 1, 2, 0]);
    let (header, rows) = album_rows(&retained, &[0]);
    let column = header.iter().position(|&name| name == "label").unwrap();
    assert_eq!(rows[0][column], "Label / Other / Label");
    let json: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
    assert_eq!(json[0]["label"].as_str(), Some("Label / Other / Label"));
}

#[test]
fn album_tables_distinguish_unknown_duration_from_zero_and_partial_totals() {
    let catalog = Catalog {
        releases: [vec![0], vec![1], vec![2, 3], vec![]]
            .into_iter()
            .enumerate()
            .map(|(id, track_ids)| crate::model::Release {
                id: id as Id,
                track_ids,
                ..Default::default()
            })
            .collect(),
        tracks: [None, Some(0), None, Some(1250)]
            .into_iter()
            .enumerate()
            .map(|(id, duration_ms)| Track {
                id: id as Id,
                duration_ms,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let (header, rows) = album_rows(&catalog, &[0, 1, 2, 3]);
    let column = header
        .iter()
        .position(|&name| name == "duration_ms")
        .unwrap();
    let displayed: Vec<_> = rows.iter().map(|row| row[column].as_str()).collect();
    assert_eq!(displayed, ["", "0", "1250", "0"]);
    let json: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
    assert!(json[0]["duration_ms"].is_null());
    assert_eq!(json[1]["duration_ms"].as_u64(), Some(0));
    assert_eq!(json[2]["duration_ms"].as_u64(), Some(1250));
    assert_eq!(json[3]["duration_ms"].as_u64(), Some(0));
}

#[test]
fn album_and_track_tables_treat_zero_stream_properties_as_unknown() {
    let source = |path, album, (rate, depth, channels), bitrate| {
        let mut file = crate::model::tests::track(path, &[("album", album)], 1000);
        file.tags.properties.sample_rate = Some(rate);
        file.tags.properties.bit_depth = Some(depth);
        file.tags.properties.channels = Some(channels);
        file.tags.properties.bitrate_kbps = bitrate;
        file
    };
    let catalog = crate::model::build(
        vec![
            source("/music/Mixed/01.flac", "Mixed", (0, 0, 0), Some(0)),
            source("/music/Mixed/02.flac", "Mixed", (48_000, 24, 2), Some(320)),
            source("/music/Unknown/01.flac", "Unknown", (0, 0, 0), None),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let (header, rows) = track_rows(&retained, &[0, 1, 2]);
    let json: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
    for (field, known) in [
        ("sample_rate_hz", 48_000),
        ("bit_depth", 24),
        ("channels", 2),
        ("bitrate_kbps", 320),
    ] {
        let column = header.iter().position(|&name| name == field).unwrap();
        assert!(rows[0][column].is_empty(), "{field}");
        assert!(json[0][field].is_null(), "{field}");
        assert_eq!(json[1][field].as_u64(), Some(known));
    }
    assert!(json[2]["bitrate_kbps"].is_null());

    let (header, rows) = album_rows(&retained, &[0, 1]);
    let json: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
    for (field, known) in [("sample_rates_hz", "48000"), ("bit_depths", "24")] {
        let column = header.iter().position(|&name| name == field).unwrap();
        assert_eq!(rows[0][column], known);
        assert_eq!(json[0][field].as_str(), Some(known));
        assert!(rows[1][column].is_empty(), "{field}");
        assert!(json[1][field].is_null(), "{field}");
    }
}

#[test]
fn graph_personal_scope_never_includes_another_owners_physical_collection() {
    let mut data = user::UserData::default();
    for (owner, digit) in [("one", '1'), ("two", '2')] {
        crate::physical::put(
            &mut data,
            owner,
            &digit.to_string().repeat(64),
            0,
            crate::physical::Item {
                title: format!("Private copy for {owner}"),
                format: "cd".into(),
                status: "owned".into(),
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }
    let scoped = personal_for_owner(&data, "one");
    assert_eq!(scoped.physical_items.len(), 1);
    assert_eq!(scoped.physical_items[0].owner, "one");
    assert!(
        !user::to_json(&scoped)
            .to_string_compact()
            .contains("Private copy for two")
    );
}

#[test]
fn graph_personal_scope_keeps_own_annotations_without_exporting_another_account() {
    let target = user::EntityRef {
        kind: EntityKind::Release,
        key: "edition".into(),
    };
    let mut data = user::UserData::default();
    data.entry("one", &target, 1).note = Some("own note".into());
    data.entry("two", &target, 2).note = Some("other private note".into());
    let scoped = personal_for_owner(&data, "one");
    let text = user::to_json(&scoped).to_string_compact();
    assert!(text.contains("own note"));
    assert!(!text.contains("other private note"));
    assert_eq!(data.annotations.len(), 2);
}

#[test]
fn raw_exports_list_each_related_identity_once_in_source_order() {
    use crate::{model, store, tags::RawTags};

    let source = |album: &str, title, artists: &[&str], genre| {
        let mut tags = RawTags::default();
        tags.insert("album", album);
        tags.insert("title", title);
        for &artist in artists {
            tags.insert("artist", artist);
        }
        tags.insert("genre", genre);
        tags.insert("producer", "Producer");
        model::ScannedFile {
            path: format!("/music/{album}/01.flac"),
            size: 100,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };
    let mut built = model::build(
        vec![
            source("First album", "First song", &["Zeta", "Alpha"], "Soul;Jazz"),
            source("Second album", "Second song", &["Solo"], "Folk"),
        ],
        vec!["/music".into()],
        1,
        &[],
    );
    let first = &built.tracks[0];
    let second = &built.tracks[1];
    let releases = [second.release_id.unwrap(), first.release_id.unwrap()];
    let tracks = [second.id, first.id, second.id];

    let mut repeated_credit = built
        .credits
        .iter()
        .find(|credit| {
            credit.entity_kind == EntityKind::Track
                && credit.entity_id == first.id
                && credit.role == "main"
        })
        .unwrap()
        .clone();
    repeated_credit.credited_as = Some("Alternate credit spelling".into());
    built.credits.push(repeated_credit);
    let repeated_genre = built
        .genre_links
        .iter()
        .find(|link| link.entity_kind == EntityKind::Release && link.entity_id == releases[1])
        .unwrap()
        .clone();
    built.genre_links.push(repeated_genre);

    let json = store::from_json(&store::to_json(&built)).unwrap();
    let fixture = crate::store_lock::test_support::Directory::new("export_relationship_names");
    let path = fixture.path().join(store::sqlite::FILE);
    store::save_catalog_only(&built, &path).unwrap();
    let sqlite = store::load_catalog_only(&path).unwrap().unwrap();
    for catalogue in [&built, &json, &sqlite] {
        let (header, rows) = album_rows(catalogue, &releases);
        let albums: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
        assert_eq!(albums[0]["album"], "Second album");
        assert_eq!(albums[0]["genres"], "Folk");
        assert_eq!(albums[1]["album"], "First album");
        assert_eq!(albums[1]["genres"], "Soul / Jazz");

        let (header, rows) = track_rows(catalogue, &tracks);
        let tracks: Value = serde_json::from_str(&rows_json(&header, &rows)).unwrap();
        assert_eq!(tracks[0]["title"], "Second song");
        assert_eq!(tracks[0]["artist"], "Solo");
        assert_eq!(tracks[1]["title"], "First song");
        assert_eq!(tracks[1]["artist"], "Zeta / Alpha");
        assert_eq!(tracks[2], tracks[0]);
    }
}

#[test]
fn m0_audit_query_exports_preserve_selected_programme_formats_and_physical_evidence() {
    use crate::{
        model, query,
        tags::{AudioProperties, RawTags},
    };
    fn source(
        path: &str,
        album: &str,
        properties: AudioProperties,
        size: u64,
    ) -> model::ScannedFile {
        let mut tags = RawTags {
            properties,
            ..Default::default()
        };
        for (key, value) in [
            ("title", path),
            ("artist", "Ensemble"),
            ("album", album),
            ("tracknumber", "1"),
        ] {
            tags.insert(key, value);
        }
        model::ScannedFile {
            path: path.into(),
            size,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: Some(model::IntegrityRecord {
                verdict: crate::audit::integrity::Verdict::Intact,
                method: "retained-container-check".into(),
                checked_at: 1,
            }),
            fingerprint: None,
        }
    }
    let properties = |codec: &str, rate, depth, channels, duration, bitrate| AudioProperties {
        codec: codec.into(),
        container: if codec == "pcm" { "wav" } else { codec }.into(),
        sample_rate: Some(rate),
        bit_depth: depth,
        channels: Some(channels),
        duration_ms: Some(duration),
        bitrate_kbps: bitrate,
        lossless: codec != "mp3",
    };
    let flac = properties("flac", 96_000, Some(24), 2, 1000, None);
    let mp3 = properties("mp3", 44_100, None, 1, 2000, Some(320));
    let ape = properties("ape", 44_100, Some(16), 2, 1000, None);
    let mut image = source(
        "/music/disc.iso",
        "",
        AudioProperties {
            codec: "data-image".into(),
            container: "iso".into(),
            ..Default::default()
        },
        20_000,
    );
    image.tags.data_image = Some(crate::data_image::Metadata {
        filesystem: "iso9660".into(),
        entries: vec![
            crate::data_image::Entry {
                path: "Album/01.flac".into(),
                size: 500,
                tags: source("First", "Image album", flac, 500).tags,
                cue: None,
                chapter: None,
            },
            crate::data_image::Entry {
                path: "Album/02.mp3".into(),
                size: 600,
                tags: source("Second", "Image album", mp3, 600).tags,
                cue: None,
                chapter: None,
            },
        ],
    });
    let mut cue = source("/music/programme.ape", "", ape.clone(), 30_000);
    cue.tags.data_image = Some(crate::data_image::Metadata {
        filesystem: crate::cue::FORMAT.into(),
        entries: vec![crate::data_image::Entry {
            chapter: None,
            path: "cue-track-01".into(),
            size: 30_000,
            tags: source("CUE song", "CUE album", ape, 30_000).tags,
            cue: Some(crate::cue::Range {
                sheet: "disc.cue".into(),
                number: 1,
                start: 0,
                end: 44_100,
            }),
        }],
    });
    let ordinary = source(
        "/music/wide.wav",
        "Ordinary album",
        properties("pcm", 48_000, Some(32), 6, 4000, None),
        40_000,
    );
    let built = model::build(vec![image, cue, ordinary], vec!["/music".into()], 100, &[]);
    let json = crate::store::from_json(&crate::store::to_json(&built))
        .expect("all source selections are valid");
    let directory = crate::store_lock::test_support::Directory::new("programme_export_formats");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let mut failures = Vec::new();
    // Catalogue-only persistence intentionally excludes the separate conclusions store.
    for (phase, catalog, integrity) in [
        ("built", &built, "intact"),
        ("JSON", &json, "not_verified"),
        ("SQLite", &sqlite, "not_verified"),
    ] {
        assert_eq!(
            (
                catalog.files.len(),
                catalog.tracks.len(),
                catalog.releases.len()
            ),
            (3, 4, 3)
        );
        let personal = user::UserData::default();
        let context = query::Context::new(catalog, &personal, user::LOCAL_USER);
        for (
            expression,
            codec,
            container,
            rate,
            depth,
            channels,
            bitrate,
            lossless,
            physical_path,
            bytes,
        ) in [
            (
                "codec:flac",
                "flac",
                "flac",
                "96000",
                "24",
                "2",
                "",
                "true",
                "/music/disc.iso",
                "20000",
            ),
            (
                "codec:mp3",
                "mp3",
                "mp3",
                "44100",
                "",
                "1",
                "320",
                "false",
                "/music/disc.iso",
                "20000",
            ),
            (
                "codec:ape",
                "ape",
                "ape",
                "44100",
                "16",
                "2",
                "",
                "true",
                "/music/programme.ape",
                "30000",
            ),
            (
                "codec:pcm",
                "pcm",
                "wav",
                "48000",
                "32",
                "6",
                "",
                "true",
                "/music/wide.wav",
                "40000",
            ),
        ] {
            let selected = query::run(&query::parse(expression).unwrap(), &context);
            assert_eq!(
                selected.len(),
                1,
                "{phase}: {expression} must select one programme"
            );
            let (header, rows) = track_rows(catalog, &selected);
            for (field, expected) in [
                ("codec", codec),
                ("container", container),
                ("sample_rate_hz", rate),
                ("bit_depth", depth),
                ("channels", channels),
                ("bitrate_kbps", bitrate),
                ("lossless", lossless),
                ("path", physical_path),
                ("size_bytes", bytes),
                ("integrity", integrity),
            ] {
                let actual = &rows[0][header.iter().position(|name| *name == field).unwrap()];
                if actual != expected {
                    failures.push(format!(
                        "{phase} {expression} track {field}: {actual:?}, expected {expected:?}"
                    ));
                }
            }
        }
        for (title, formats, rates, depths, lossless, bytes) in [
            (
                "Image album",
                "flac / mp3",
                "44100 / 96000",
                "24",
                "false",
                "20000",
            ),
            ("CUE album", "ape", "44100", "16", "true", "30000"),
            ("Ordinary album", "pcm", "48000", "32", "true", "40000"),
        ] {
            let id = catalog
                .releases
                .iter()
                .find(|release| release.title == title)
                .unwrap()
                .id;
            let (header, rows) = album_rows(catalog, &[id]);
            for (field, expected) in [
                ("formats", formats),
                ("sample_rates_hz", rates),
                ("bit_depths", depths),
                ("lossless", lossless),
                ("size_bytes", bytes),
                ("integrity", integrity),
            ] {
                let actual = &rows[0][header.iter().position(|name| *name == field).unwrap()];
                if actual != expected {
                    failures.push(format!(
                        "{phase} {title} album {field}: {actual:?}, expected {expected:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_album_rows_count_zero_disc_tags_as_unnumbered_positions() {
    let cases = [
        ("Zero with absent", Some("0"), None, 1usize),
        ("Zero with one", Some("0"), Some("1"), 1),
        ("Present discs one and three", Some("1"), Some("3"), 2),
    ];
    let files = cases
        .iter()
        .flat_map(|(album, first, second, _)| {
            [*first, *second]
                .into_iter()
                .enumerate()
                .map(move |(index, disc)| {
                    let mut file = crate::model::tests::track(
                        &format!("/music/{album}/{index:02}.flac"),
                        &[
                            ("artist", "Ensemble"),
                            ("albumartist", "Ensemble"),
                            ("album", album),
                        ],
                        1000,
                    );
                    if let Some(disc) = disc {
                        file.tags.insert("discnumber", disc);
                    }
                    file
                })
        })
        .collect();
    let built = crate::model::build(files, vec!["/music".into()], 1, &[]);
    let json = crate::store::from_json(&crate::store::to_json(&built)).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("zero_disc_album_rows");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let sqlite = crate::store::load(&path).unwrap().unwrap();
    let mut failures = Vec::new();
    for (storage, catalog) in [("built", &built), ("json", &json), ("sqlite", &sqlite)] {
        for (album, _, _, expected) in cases {
            let release = catalog
                .releases
                .iter()
                .find(|release| release.title == album)
                .unwrap();
            assert_eq!(
                catalog.release_disc_count(release.id),
                expected,
                "existing zero/unknown and present-disc contract"
            );
            let (header, rows) = album_rows(catalog, &[release.id]);
            let discs = header.iter().position(|field| *field == "discs").unwrap();
            if rows[0][discs] != expected.to_string() {
                failures.push(format!(
                    "{storage} {album}: discs={} expected={expected}",
                    rows[0][discs]
                ));
            }
        }
        assert_eq!(
            catalog
                .tracks
                .iter()
                .filter(|track| track.disc_no == Some(0))
                .count(),
            2,
            "raw zero tags remain explicit in the graph"
        );
    }
    assert!(
        failures.is_empty(),
        "album rows must count present normalized discs: {failures:#?}"
    );
}
