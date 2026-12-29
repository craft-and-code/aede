//! Less common personal commands keep their output and mutation contracts.

#[path = "annotation_command_support/mod.rs"]
mod support;

use aede_core::json::{self, Json};
use aede_core::model::EntityKind;
use aede_core::user::{EntityRef, LOCAL_USER};
use support::PersonalLibrary;

#[test]
fn history_pages_native_and_client_declared_tracks_in_timestamp_order() {
    use aede_core::user::{Play, Scrobble};

    let library = PersonalLibrary::new();
    let mut store = library.data();
    store.record_play(Play {
        owner: LOCAL_USER.into(),
        track: library.track.clone(),
        at: 100,
        ms_played: 2000,
        position_ms: None,
        completed: true,
    });
    for (owner, filename, at_ms) in [
        (LOCAL_USER, "older-client.flac", 99_999),
        (LOCAL_USER, "newer-client.flac", 100_001),
        ("other", "private-client.flac", 101_000),
    ] {
        store
            .record_scrobble(Scrobble {
                owner: owner.into(),
                track: EntityRef::new(EntityKind::Track, format!("/music/{filename}")),
                at_ms,
            })
            .unwrap();
    }
    library.save(&store);
    let before = library.bytes();

    for (offset, title, declared) in [
        ("0", "newer-client.flac", true),
        ("1", "Song", false),
        ("2", "older-client.flac", true),
    ] {
        let output = library.run(&["history", "--limit", "1", "--offset", offset]);
        assert!(output.status.success(), "{output:?}");
        let shown = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<_> = shown
            .lines()
            .filter(|line| {
                !line.contains("most played")
                    && ["Song", "newer-client.flac", "older-client.flac"]
                        .iter()
                        .any(|name| line.contains(*name))
            })
            .collect();
        assert_eq!(lines.len(), 1, "{shown}");
        assert!(lines[0].contains(title), "{shown}");
        assert_eq!(lines[0].contains("declared by client"), declared, "{shown}");
        assert!(!shown.contains("private-client.flac"), "{shown}");
    }
    assert_eq!(library.bytes(), before);

    store.plays.clear();
    library.save(&store);
    let output = library.run(&["history", "--all"]);
    assert!(output.status.success(), "{output:?}");
    let shown = String::from_utf8(output.stdout).unwrap();
    assert_eq!(shown.matches("declared by client").count(), 2, "{shown}");
    assert!(
        !shown.contains("no individual track listens retained"),
        "{shown}"
    );
}

#[test]
fn album_json_retains_exact_totals_after_loading_and_windowing() {
    use aede_core::{model, store, tags};
    let first = (1u64 << 53) - 2;
    let expected = first + 3;
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        let sources = [first, 3]
            .into_iter()
            .enumerate()
            .map(|(index, size)| {
                let mut tags = tags::RawTags {
                    fields: library.catalog.files[0].tags.clone(),
                    ..Default::default()
                };
                tags.properties.duration_ms = Some(size);
                tags.insert("tracknumber", (index + 1).to_string());
                model::ScannedFile {
                    path: format!("/music/Album/{:02}.flac", index + 1),
                    size,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect();
        let catalog = model::build(sources, vec!["/music".into()], 100, &[]);
        let path = library.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save(&catalog, &path).unwrap();
        let loaded = store::load(&path).unwrap().unwrap();
        assert_eq!(
            loaded.files.iter().map(|file| file.size).sum::<u64>(),
            expected
        );
        assert_eq!(
            loaded
                .tracks
                .iter()
                .filter_map(|track| track.duration_ms)
                .sum::<u64>(),
            expected
        );
        let snapshots = || {
            [
                store::CATALOG_FILE,
                store::sqlite::FILE,
                "conclusions.json",
                "user.json",
                "sources.json",
            ]
            .map(|name| std::fs::read(library.dir.join(name)).ok())
        };
        let before = snapshots();
        for window in [vec!["--all"], vec!["--limit", "1", "--offset", "0"]] {
            for output_file in [false, true] {
                let report = library.dir.join("albums-report.json");
                let mut words = vec!["albums", "--json"];
                words.extend(&window);
                if output_file {
                    words.extend(["--output", report.to_str().unwrap()]);
                }
                let result = library.run(&words);
                assert!(result.status.success(), "{words:?}: {result:?}");
                assert!(result.stderr.is_empty(), "{result:?}");
                let text = if output_file {
                    std::fs::read_to_string(&report).unwrap()
                } else {
                    String::from_utf8(result.stdout).unwrap()
                };
                // Parse the integer token directly: the legacy JSON reader also
                // uses a float and would hide the output's precision loss.
                for field in ["size_bytes", "duration_ms"] {
                    let prefix = format!("\"{field}\": ");
                    let values: Vec<_> = text
                        .lines()
                        .filter_map(|line| line.trim().strip_prefix(&prefix))
                        .map(|value| value.trim_end_matches(',').parse::<u64>().ok())
                        .collect();
                    if values != [Some(expected)] {
                        failures.push(format!("sqlite={sqlite}, window={window:?}, file={output_file}: {field}={values:?}, expected {expected}"));
                    }
                }
                assert_eq!(snapshots(), before);
            }
        }
        let csv = library.run(&["albums", "--csv", "--all"]);
        assert!(csv.status.success(), "{csv:?}");
        assert!(
            String::from_utf8(csv.stdout)
                .unwrap()
                .contains(&expected.to_string())
        );
        assert_eq!(snapshots(), before);
        assert_eq!(
            library
                .data()
                .find(LOCAL_USER, &library.track)
                .unwrap()
                .note
                .as_deref(),
            Some("preserve this note")
        );
    }
    assert!(
        failures.is_empty(),
        "album JSON changed exact totals: {failures:#?}"
    );
}

#[test]
fn albums_accepts_saved_selection_formats_and_combines_them_with_named_filters() {
    let library = PersonalLibrary::new();
    let browse = r#"browse-v1:{"view":"tracks","reverse":true,"mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":"Song"}"#;
    let manual = aede_core::collections::ManualCollection {
        tracks: [library.track.clone()].into(),
        ..Default::default()
    }
    .encode()
    .unwrap();
    for expression in [browse, manual.as_str(), "title:Song OR title:Other"] {
        for (filter, count) in [
            (None, 1),
            (Some("--no-compilations"), 1),
            (Some("--compilations"), 0),
        ] {
            let mut args = vec!["albums", "--query", expression, "--json"];
            args.extend(filter);
            let result = library.run(&args);
            assert!(result.status.success(), "{expression}: {result:?}");
            let output = json::parse(&String::from_utf8_lossy(&result.stdout)).unwrap();
            let rows = output.as_arr().unwrap();
            assert_eq!(rows.len(), count, "{expression}: {filter:?}");
            if let Some(row) = rows.first() {
                assert_eq!(row.field_str("album").as_deref(), Some("Album"));
            }
        }
    }
}

#[test]
fn collection_query_edit_refuses_a_raw_manual_definition_before_writing() {
    let library = PersonalLibrary::new();
    let mut current = library.data();
    current
        .save_collection(LOCAL_USER, "Road", "title:Song", 1)
        .unwrap();
    library.save(&current);
    let before = library.bytes();
    let manual = aede_core::collections::ManualCollection {
        tracks: [library.track.clone()].into(),
        ..Default::default()
    }
    .encode()
    .unwrap();

    for name in ["Road", "New"] {
        let result = library.run(&["collection", name, "--query", &manual]);
        assert!(!result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("intelligent rule"));
        assert_eq!(library.bytes(), before);
    }
}

#[test]
fn nested_all_conditions_keep_query_exports_and_saved_collections_consistent() {
    use aede_core::store;
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        if sqlite {
            store::save_catalog_only(&library.catalog, &library.dir.join(store::sqlite::FILE))
                .unwrap();
        }
        let expression = r#"("") AND title:Song"#;
        let created = library.run(&["collection", "All conditions", "--query", expression]);
        if !created.status.success() {
            failures.push(format!(
                "sqlite={sqlite}: nested all collection was refused: {}",
                String::from_utf8_lossy(&created.stderr)
            ));
        }
        let snapshots = || {
            [
                store::CATALOG_FILE,
                store::sqlite::FILE,
                "conclusions.json",
                "user.json",
                "sources.json",
            ]
            .map(|name| std::fs::read(library.dir.join(name)).ok())
        };
        let before = snapshots();
        for (expression, expected) in [
            (r#"("")"#, 1),
            (r#"NOT ("")"#, 0),
            (r#"-"""#, 0),
            (r#"("") AND title:Song"#, 1),
            (r#"title:Song OR ("")"#, 1),
            (r#"("") AND NOT title:Song"#, 0),
        ] {
            for format in ["--json", "--csv"] {
                let result = library.run(&["query", expression, format, "--all"]);
                if !result.status.success() {
                    failures.push(format!(
                        "sqlite={sqlite}: nested all query {expression} {format} failed: {}",
                        String::from_utf8_lossy(&result.stderr)
                    ));
                    continue;
                }
                let output = String::from_utf8(result.stdout).unwrap();
                if format == "--json" {
                    let rows = json::parse(&output).unwrap();
                    assert_eq!(rows.as_arr().unwrap().len(), expected, "{expression}");
                } else {
                    assert_eq!(output.lines().count(), expected + 1, "{expression}");
                    assert!(output.lines().next().unwrap().contains("title"));
                }
            }
        }
        if created.status.success() {
            let result = library.run(&["collection", "All conditions", "--json", "--all"]);
            assert!(result.status.success(), "{result:?}");
            let output = String::from_utf8(result.stdout).unwrap();
            assert_eq!(json::parse(&output).unwrap().as_arr().unwrap().len(), 1);
        }
        assert_eq!(snapshots(), before, "read-only queries changed a store");
        assert_eq!(
            library
                .data()
                .find(LOCAL_USER, &library.track)
                .unwrap()
                .note
                .as_deref(),
            Some("preserve this note")
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn import_reports_display_literal_folders_and_sources_without_rewriting_their_data() {
    use aede_core::{analysis::FileAnalysis, model, store, tags};
    use std::process::{Command, Stdio};

    let folder = "/music/analysis\u{1b}[31mred\u{1b}[0m";
    let source = "tool\u{1b}[32mgreen\u{1b}[0m";
    let escaped_folder = folder.replace('\u{1b}', "\\u{1b}");
    let escaped_source = source.replace('\u{1b}', "\\u{1b}");
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        for color in [false, true] {
            let library = PersonalLibrary::new();
            let known = format!("{folder}/known.flac");
            let waiting = format!("{folder}/waiting.flac");
            let original_file = &library.catalog.files[0];
            let mut catalog = model::build(
                vec![model::ScannedFile {
                    path: known.clone(),
                    size: 1,
                    mtime: 1,
                    tags: tags::RawTags {
                        fields: original_file.tags.clone(),
                        properties: original_file.properties.clone(),
                        ..Default::default()
                    },
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }],
                vec!["/music".into()],
                100,
                &[],
            );
            let path = library.dir.join(if sqlite {
                store::sqlite::FILE
            } else {
                store::CATALOG_FILE
            });
            store::save(&catalog, &path).unwrap();
            let run = |words: &[&str]| {
                let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
                command
                    .args(words)
                    .env("AEDE_HOME", &library.dir)
                    .stdin(Stdio::null());
                for (key, _) in std::env::vars_os() {
                    if key.to_string_lossy().starts_with("AEDE_DELEGATED_") {
                        command.env_remove(key);
                    }
                }
                if color {
                    command
                        .env_remove("NO_COLOR")
                        .env("AEDE_DELEGATED_CHILD", "1")
                        .env("AEDE_DELEGATED_STDOUT_TTY", "1");
                } else {
                    command.env("NO_COLOR", "1");
                }
                let result = command.output().unwrap();
                assert!(result.status.success(), "{words:?}: {result:?}");
                assert!(result.stderr.is_empty(), "{words:?}: {result:?}");
                let output = String::from_utf8(result.stdout).unwrap();
                if color {
                    assert!(output.contains("\u{1b}[36m"), "application colour missing");
                }
                output
            };
            let report = library.dir.join("report.json");
            let mut document = Json::obj();
            document.set("format", "flaccompagnon-report".into());
            document.set("version", 1u32.into());
            let mut payload = Json::obj();
            payload.set(
                "files",
                Json::Arr(
                    [(known, 2u64), (waiting.clone(), 3)]
                        .into_iter()
                        .map(|(path, size)| {
                            let mut row = Json::obj();
                            row.set("path", path.into());
                            row.set("size_bytes", size.into());
                            row.set("modified_unix", 1u64.into());
                            row
                        })
                        .collect(),
                ),
            );
            document.set("report", payload);
            let report_bytes = document.to_string_pretty();
            std::fs::write(&report, &report_bytes).unwrap();
            let private_before = library.bytes();
            let imported = run(&["import", report.to_str().unwrap()]);
            assert!(
                imported.contains("Changed since the report")
                    && imported.contains("Waiting for a scan"),
                "{imported}"
            );
            if imported.matches(&escaped_folder).count() != 2 {
                failures.push(format!("sqlite={sqlite}, color={color}: import summary lost literal folders: {imported:?}"));
            }
            catalog = store::load(&path).unwrap().unwrap();
            assert_eq!(catalog.analyses.len(), 1);
            assert_eq!(catalog.analyses[0].path, waiting);
            catalog.analyses.push(FileAnalysis {
                path: waiting.clone(),
                source: source.into(),
                ..Default::default()
            });
            store::save(&catalog, &path).unwrap();
            let snapshots = || {
                [
                    store::CATALOG_FILE,
                    store::sqlite::FILE,
                    "conclusions.json",
                    "user.json",
                    "sources.json",
                ]
                .map(|name| std::fs::read(library.dir.join(name)).ok())
            };
            let before = snapshots();
            for mode in ["--list", "--pending"] {
                for filtered in [false, true] {
                    let mut words = vec!["import", mode, "--all"];
                    if filtered {
                        words.extend(["--source", source]);
                    }
                    let output = run(&words);
                    if !output.contains(&escaped_folder) || !output.contains(&escaped_source) {
                        failures.push(format!("sqlite={sqlite}, color={color}, {mode}, filtered={filtered}: import listing lost literal fields: {output:?}"));
                    }
                    assert_eq!(snapshots(), before);
                }
            }
            assert_eq!(library.bytes(), private_before);
            assert_eq!(std::fs::read_to_string(&report).unwrap(), report_bytes);
            let retained = store::load(&path).unwrap().unwrap();
            assert_eq!(retained.analyses.len(), 2);
            assert!(retained.analyses.iter().all(|row| row.path == waiting));
            assert!(retained.analyses.iter().any(|row| row.source == source));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn doctor_reports_only_the_local_owners_waiting_relation_annotations() {
    let library = PersonalLibrary::new();
    let local = aede_core::graph::RelationRef {
        source: EntityRef::new(EntityKind::Track, "/missing/local-only.flac"),
        kind: "composer".into(),
        target: EntityRef::new(EntityKind::Artist, "local-only"),
        provenance: "manual".into(),
        source_id: None,
    };
    let foreign = aede_core::graph::RelationRef {
        source: EntityRef::new(EntityKind::Track, "/missing/foreign-only.flac"),
        target: EntityRef::new(EntityKind::Artist, "foreign-only"),
        ..local.clone()
    };
    let live = aede_core::graph::edges(&library.catalog, &Default::default())
        .into_iter()
        .next()
        .expect("the fixture has a main-artist credit")
        .reference;
    let snapshots = || {
        [
            "catalog.json",
            "conclusions.json",
            "sources.json",
            "user.json",
        ]
        .map(|name| std::fs::read(library.dir.join(name)).ok())
    };
    for (own, other) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut data = library.data();
        data.relation_annotations.clear();
        data.relation_entry(LOCAL_USER, &live, 1).note = Some("a live annotation".into());
        data.relation_entry("another-owner", &live, 1).note = Some("another live note".into());
        if own {
            data.relation_entry(LOCAL_USER, &local, 1).note = Some("keep my waiting note".into());
        }
        if other {
            data.relation_entry("another-owner", &foreign, 1).note =
                Some("keep another owner's waiting note".into());
        }
        library.save(&data);
        let before = snapshots();
        for machine in [false, true] {
            let args = if machine {
                vec!["doctor", "--all", "--json"]
            } else {
                vec!["doctor", "--all"]
            };
            let output = library.run(&args);
            assert!(output.status.success(), "{output:?}");
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(!text.contains("foreign-only"), "{text}");
            assert_eq!(text.contains("local-only"), own, "{text}");
            if machine {
                let value = json::parse(&text).unwrap();
                let waiting = value
                    .as_arr()
                    .unwrap()
                    .iter()
                    .filter(|issue| {
                        issue.field_str("type").as_deref() == Some("relation annotation is waiting")
                    })
                    .count();
                assert_eq!(waiting, usize::from(own), "{text}");
            }
            assert_eq!(snapshots(), before, "doctor changed stores for {args:?}");
        }
    }
}

#[test]
fn flag_values_are_refused_before_confirmation_help_or_personal_mutation() {
    let library = PersonalLibrary::new();
    assert!(library.run(&["played", "Song"]).status.success());
    let before = library.bytes();
    let catalog_path = aede_core::store::catalog_path(&library.dir);
    let catalog_before = std::fs::read(&catalog_path).unwrap();
    for args in [
        vec!["history", "--remove", "--yes=false"],
        vec!["history", "--remove", "--yes=true"],
        vec!["history", "--remove", "--yes="],
        vec!["history", "--remove=false", "--yes"],
        vec!["history", "--help=false"],
        vec!["--help=false"],
        vec!["--version=false"],
        vec!["stats", "--json=false"],
        vec!["stats", "-j=false"],
        vec!["stats", "--no-color=false"],
    ] {
        let result = library.run(&args);
        assert_eq!(result.status.code(), Some(2), "accepted {args:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains("does not accept a value"), "{error}");
        assert_eq!(library.bytes(), before, "changed personal data: {args:?}");
        assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_before);
    }
    for args in [vec!["--help"], vec!["stats", "--json", "--limit=1"]] {
        assert!(library.run(&args).status.success(), "refused {args:?}");
        assert_eq!(library.bytes(), before);
    }
    assert!(
        library
            .run(&["history", "--remove", "--yes"])
            .status
            .success()
    );
    let remaining = library.data();
    assert!(remaining.plays.is_empty());
    assert_eq!(
        remaining
            .find(LOCAL_USER, &library.track)
            .unwrap()
            .note
            .as_deref(),
        Some("preserve this note")
    );
}

#[test]
fn unchanged_marks_do_not_refresh_the_annotation_timestamp() {
    let library = PersonalLibrary::new();
    let mut personal = library.data();
    let entry = personal.entry(LOCAL_USER, &library.track, 1);
    entry.loved = true;
    entry.rating = Some(4);
    entry.tags.insert("vinyl".into());
    let album = EntityRef::of(&library.catalog, EntityKind::Release, 0).unwrap();
    personal.entry(LOCAL_USER, &album, 1).rating = Some(3);
    library.save(&personal);
    let before = library.bytes();
    for args in [
        vec!["love", "track", "Song"],
        vec!["love", "album", "Album", "--remove"],
        vec!["rate", "track", "Song", "--stars=4"],
        vec!["tag", "track", "Song", "vinyl"],
        vec!["tag", "track", "Song", "unknown", "--remove"],
        vec!["tag", "album", "Album", "--remove"],
        vec!["note", "track", "Song", "--text=preserve this note"],
        vec!["note", "album", "Album", "--remove"],
    ] {
        let result = library.run(&args);
        assert!(result.status.success(), "{args:?}: {result:?}");
        assert_eq!(library.bytes(), before, "{args:?}");
    }
    let changed = library.run(&["rate", "track", "Song", "--remove"]);
    assert!(changed.status.success(), "{changed:?}");
    let personal = library.data();
    let entry = personal.find(LOCAL_USER, &library.track).unwrap();
    assert_eq!(entry.rating, None);
    assert!(entry.updated_at > 1);
    assert_eq!(entry.note.as_deref(), Some("preserve this note"));
}

#[test]
fn played_remove_without_a_listen_does_not_create_personal_data() {
    let library = PersonalLibrary::new();
    let personal = aede_core::user::user_path(&library.dir);
    std::fs::remove_file(&personal).unwrap();

    let result = library.run(&["played", "Song", "--remove"]);
    assert!(result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stdout).contains("has no listen on record"));
    assert!(!personal.exists());
}

#[test]
fn history_shows_retained_counts_without_individual_listens() {
    use aede_core::user::PlayCount;

    let library = PersonalLibrary::new();
    let mut personal = library.data();
    personal.counts.push(PlayCount {
        owner: LOCAL_USER.into(),
        track: library.track.clone(),
        count: 2,
        last_played: 1,
        ..Default::default()
    });
    personal.counts.push(PlayCount {
        owner: "another-owner".into(),
        track: library.track.clone(),
        count: 99,
        last_played: 1,
        ..Default::default()
    });
    library.save(&personal);
    let before = library.bytes();
    let result = library.run(&["history"]);
    assert!(result.status.success(), "{result:?}");
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("most played: Song (2 times)"), "{text}");
    assert!(
        !text.contains("99 times") && !text.contains("nothing has been played"),
        "{text}"
    );
    assert_eq!(library.bytes(), before);
}

#[test]
fn history_removal_refuses_paging_and_preserves_every_listen() {
    let library = PersonalLibrary::new();
    for _ in 0..2 {
        assert!(library.run(&["played", "Song"]).status.success());
    }
    let before = library.bytes();
    for option in ["--limit=1", "--offset=0", "--all"] {
        let listing = library.run(&["history", option]);
        assert!(listing.status.success(), "{option}: {listing:?}");

        let removal = library.run(&["history", "--remove", "--yes", option]);
        assert!(!removal.status.success(), "{option}: {removal:?}");
        let error = String::from_utf8(removal.stderr).unwrap();
        assert!(error.contains("pagination"), "{error}");
        assert_eq!(library.bytes(), before, "{option}");
    }
}

#[test]
fn an_empty_favourites_export_keeps_its_shape_and_excludes_other_owners() {
    let library = PersonalLibrary::new();
    let mut data = library.data();
    data.entry("other", &library.track, 1).loved = true;
    library.save(&data);
    let before = library.bytes();
    for command in ["favourites", "favorites"] {
        let result = library.run(&[command, "--json"]);
        assert!(result.status.success());
        let text = String::from_utf8(result.stdout).unwrap();
        assert!(
            matches!(json::parse(&text), Ok(Json::Arr(rows)) if rows.is_empty()),
            "{text}"
        );
        let result = library.run(&[command, "--csv"]);
        assert!(result.status.success());
        let text = String::from_utf8(result.stdout).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.starts_with("kind,name,reference,"), "{text}");
    }
    let path = library.dir.join("empty.json");
    let result = library.run(&["favourites", "--json", "--output", path.to_str().unwrap()]);
    assert!(result.status.success());
    assert!(
        matches!(json::parse(&std::fs::read_to_string(path).unwrap()), Ok(Json::Arr(rows)) if rows.is_empty())
    );
    assert_eq!(library.bytes(), before);
    let invalid_window = library.run(&["favourites", "--limit=0"]);
    assert!(!invalid_window.status.success());
}

#[test]
fn favourites_use_the_first_exact_annotation_for_each_target() {
    let library = PersonalLibrary::new();
    let mut data = library.data();
    let mut duplicate = data.find(LOCAL_USER, &library.track).unwrap().clone();
    duplicate.loved = true;
    duplicate.note = Some("later duplicate".into());
    duplicate.mark_updated(100);
    data.annotations.push(duplicate);
    data.entry("other", &library.track, 1).loved = true;

    for first_loved in [false, true] {
        data.entry(LOCAL_USER, &library.track, 1).loved = first_loved;
        library.save(&data);
        let before = library.bytes();
        let result = library.run(&["favourites", "--json"]);
        assert!(result.status.success(), "{result:?}");
        let text = std::str::from_utf8(&result.stdout).unwrap();
        let response = json::parse(text).unwrap();
        let rows = response.as_arr().unwrap();
        assert_eq!(rows.len(), usize::from(first_loved), "{text}");
        if first_loved {
            assert_eq!(
                rows[0].get("note").and_then(Json::as_str),
                Some("preserve this note")
            );
        }
        assert_eq!(library.bytes(), before);
    }
}

#[test]
fn manual_listens_refuse_non_track_references_before_changing_the_store() {
    let library = PersonalLibrary::new();
    let before = library.bytes();
    for kind in [
        EntityKind::Release,
        EntityKind::Artist,
        EntityKind::Recording,
    ] {
        let reference = EntityRef::of(&library.catalog, kind, 0).unwrap();
        for removal in [false, true] {
            let token = reference.to_token();
            let mut args = vec!["played", &token];
            if removal {
                args.push("--remove");
            }
            let result = library.run(&args);
            assert!(
                !result.status.success(),
                "accepted {:?} as a track",
                reference
            );
            assert_eq!(library.bytes(), before);
        }
    }
    let result = library.run(&["played", &library.track.to_token()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let data = library.data();
    assert_eq!(data.play_count(LOCAL_USER, &library.track), 1);
    assert_eq!(data.plays[0].track.kind, EntityKind::Track);
}

#[test]
fn collection_edits_refuse_listing_options_instead_of_silently_ignoring_them() {
    let library = PersonalLibrary::new();
    let mut data = library.data();
    data.save_collection(LOCAL_USER, "Été — 音楽", "title:Song", 1)
        .unwrap();
    library.save(&data);
    let before = library.bytes();
    let output = library.dir.join("ignored.json");
    let output_option = format!("--output={}", output.display());
    for option in [
        "--json",
        "--csv",
        "--m3u",
        "--limit=1",
        "--offset=1",
        "--all",
        "--sort=title",
        "--separator=;",
        output_option.as_str(),
    ] {
        for operation in ["--query=title:Other", "--remove"] {
            let result = library.run(&["collection", "Été — 音楽", operation, option]);
            assert!(
                !result.status.success(),
                "ignored {option} during {operation}"
            );
            assert_eq!(library.bytes(), before);
            assert!(!output.exists());
        }
    }
    let result = library.run(&["collection", "été 音楽", "--json"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        matches!(json::parse(&String::from_utf8(result.stdout).unwrap()), Ok(Json::Arr(rows)) if rows.len() == 1)
    );
}

#[test]
fn collection_listing_distinguishes_unavailable_rules_from_empty_selections() {
    let library = PersonalLibrary::new();
    for (name, rule) in [
        ("Unavailable", "genre:Absent OR title:Song"),
        ("Empty", "title:Missing"),
        ("Available", "title:Song"),
    ] {
        let saved = library.run(&["collection", name, "--query", rule]);
        assert!(saved.status.success(), "{saved:?}");
    }
    let before = library.bytes();
    let result = library.run(&["collections"]);
    assert!(result.status.success(), "{result:?}");
    let listing = String::from_utf8(result.stdout).unwrap();
    for (name, expected) in [("Unavailable", "?"), ("Empty", "0"), ("Available", "1")] {
        let row = listing
            .lines()
            .find(|line| line.split_whitespace().next() == Some(name))
            .unwrap();
        assert_eq!(row.split_whitespace().nth(1), Some(expected), "{listing}");
    }
    let refused = library.run(&["collection", "Unavailable", "--json"]);
    assert!(!refused.status.success(), "{refused:?}");
    assert_eq!(library.bytes(), before);
}

#[test]
fn favourites_show_a_filled_heart_and_removed_favourites_show_no_heart() {
    let library = PersonalLibrary::new();
    for (kind, command, name) in [
        (EntityKind::Artist, "artist", "Artist"),
        (EntityKind::Release, "album", "Album"),
        (EntityKind::Track, "track", "Song"),
    ] {
        let reference = EntityRef::of(&library.catalog, kind, 0).unwrap().to_token();
        let added = library.run(&["love", &reference]);
        assert!(added.status.success());
        assert!(String::from_utf8_lossy(&added.stdout).contains('❤'));
        let shown = library.run(&[command, name]);
        assert!(shown.status.success());
        assert!(String::from_utf8_lossy(&shown.stdout).contains('❤'));
        let listed = library.run(&["favourites"]);
        assert!(listed.status.success());
        assert!(String::from_utf8_lossy(&listed.stdout).contains('❤'));
        assert!(
            library
                .run(&["love", &reference, "--remove"])
                .status
                .success()
        );
        let removed = library.run(&[command, name]);
        assert!(removed.status.success());
        assert!(!String::from_utf8_lossy(&removed.stdout).contains('❤'));
        assert_eq!(
            library
                .data()
                .find(LOCAL_USER, &library.track)
                .unwrap()
                .note
                .as_deref(),
            Some("preserve this note")
        );
    }
}

#[test]
fn query_and_collection_exports_honour_and_validate_the_requested_window() {
    let library = PersonalLibrary::new();
    let mut data = library.data();
    data.save_collection(LOCAL_USER, "All songs", "title:Song", 1)
        .unwrap();
    library.save(&data);
    let before = library.bytes();

    for command in [["query", "title:Song"], ["collection", "All songs"]] {
        let result = library.run(&[command[0], command[1], "--json", "--offset=1", "--limit=1"]);
        assert!(result.status.success());
        assert!(
            matches!(json::parse(&String::from_utf8(result.stdout).unwrap()), Ok(Json::Arr(rows)) if rows.is_empty()),
            "{} ignored the export offset",
            command[0]
        );
        let result = library.run(&[command[0], command[1], "--csv", "--offset=1", "--limit=1"]);
        assert!(result.status.success());
        assert_eq!(String::from_utf8(result.stdout).unwrap().lines().count(), 1);
        let result = library.run(&[command[0], command[1], "--m3u", "--offset=1"]);
        assert!(!result.status.success(), "an empty M3U must be refused");
        assert!(String::from_utf8_lossy(&result.stderr).contains("nothing to put"));

        for option in ["--limit=0", "--offset=invalid"] {
            for format in ["--json", "--csv", "--m3u"] {
                let result = library.run(&[command[0], command[1], format, option]);
                assert!(
                    !result.status.success(),
                    "{} {format} accepted {option}",
                    command[0]
                );
                assert!(result.stdout.is_empty());
            }
        }
    }
    assert_eq!(library.bytes(), before);
}

#[test]
fn a_scope_hint_keeps_grouped_values_and_explicit_artist_filters() {
    let library = PersonalLibrary::new();
    for args in [
        ["note", "album", "Album", "--text=evening draft"],
        ["tag", "artist", "Artist", "keep"],
    ] {
        let result = library.run(&args);
        assert!(result.status.success(), "{result:?}");
    }

    let asked = r#"(note:"evening draft") AND artist.tag:keep"#;
    let result = library.run(&["query", asked]);
    assert!(result.status.success(), "{result:?}");
    let output = String::from_utf8(result.stdout).unwrap();
    let expression = output
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("aede query -- '")?
                .strip_suffix('\'')
        })
        .expect("a runnable scoped query");
    let result = library.run(&["query", expression, "--json"]);
    assert!(result.status.success(), "{result:?}");
    let rows = json::parse(&String::from_utf8(result.stdout).unwrap()).unwrap();
    assert_eq!(rows.as_arr().unwrap().len(), 1);

    let asked = r#"note:"evening draft" AND artist.note:"evening draft""#;
    let result = library.run(&["query", asked]);
    assert!(result.status.success(), "{result:?}");
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("nothing matches"), "{output}");
    assert!(!output.contains("that is where you wrote it"), "{output}");
}

#[test]
fn explicit_empty_labels_do_not_remove_every_tag() {
    let library = PersonalLibrary::new();
    let reference = library.track.to_token();
    let added = library.run(&["tag", &reference, "jazz,evening"]);
    assert!(added.status.success(), "{added:?}");
    let before = library.bytes();

    for target in [&[reference.as_str()][..], &["track", "Song"][..]] {
        for empty in ["", ",", ", , "] {
            let mut args = vec!["tag"];
            args.extend_from_slice(target);
            args.extend([empty, "--remove"]);
            let result = library.run(&args);
            assert!(!result.status.success(), "{args:?}: {result:?}");
            assert_eq!(library.bytes(), before, "{args:?}");
        }
    }

    let cleared = library.run(&["tag", &reference, "--remove"]);
    assert!(cleared.status.success(), "{cleared:?}");
    let data = library.data();
    let entry = data.find(LOCAL_USER, &library.track).unwrap();
    assert!(entry.tags.is_empty());
    assert_eq!(entry.note.as_deref(), Some("preserve this note"));
}

#[test]
fn a_title_ending_in_a_comma_keeps_its_named_personal_labels_separate() {
    let mut library = PersonalLibrary::new();
    library.catalog.tracks[0].title = "Title,".into();
    aede_core::store::save(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    let added = library.run(&["tag", "track", "Title,", "jazz,", "evening"]);
    assert!(added.status.success(), "{added:?}");
    let removed = library.run(&["tag", "track", "Title,", "jazz", "--remove"]);
    assert!(removed.status.success(), "{removed:?}");
    let data = library.data();
    let entry = data.find(LOCAL_USER, &library.track).unwrap();
    assert_eq!(
        entry.tags.iter().map(String::as_str).collect::<Vec<_>>(),
        ["evening"]
    );

    let cleared = library.run(&["tag", "track", "Title,", "--remove"]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert!(
        library
            .data()
            .find(LOCAL_USER, &library.track)
            .unwrap()
            .tags
            .is_empty()
    );
}

#[test]
fn annotation_tag_filters_distinguish_symbol_labels() {
    let library = PersonalLibrary::new();
    let mut data = library.data();
    for (kind, tag, note) in [
        (EntityKind::Track, "?", "question"),
        (EntityKind::Release, "!", "exclamation"),
        (EntityKind::Artist, "Été", "summer"),
    ] {
        let target = EntityRef::of(&library.catalog, kind, 0).unwrap();
        let entry = data.entry(LOCAL_USER, &target, 1);
        entry.tags.insert(tag.into());
        entry.note = Some(note.into());
    }
    let edge = aede_core::graph::edges(&library.catalog, &Default::default())
        .into_iter()
        .next()
        .unwrap()
        .reference;
    let entry = data.relation_entry(LOCAL_USER, &edge, 1);
    entry.tags.extend(["?", "Été"].map(String::from));
    library.save(&data);
    let before = library.bytes();
    let id = edge.id();

    for (tag, note, relation) in [
        ("?", Some("question"), Some(id.as_str())),
        ("!", Some("exclamation"), None),
        ("ete", Some("summer"), Some(id.as_str())),
        ("★", None, None),
    ] {
        let filter = format!("--tag={tag}");
        for (command, key, expected) in [("notes", "note", note), ("relations", "id", relation)] {
            let result = library.run(&[command, &filter, "--json"]);
            assert!(result.status.success(), "{command} {filter}: {result:?}");
            let rows = json::parse(&String::from_utf8(result.stdout).unwrap()).unwrap();
            let rows = rows.as_arr().unwrap();
            assert_eq!(
                rows.len(),
                usize::from(expected.is_some()),
                "{command} {filter}"
            );
            let first = rows.first().and_then(|row| row.field_str(key));
            assert_eq!(first.as_deref(), expected, "{command} {filter}");
        }
    }
    assert_eq!(library.bytes(), before);
}

#[test]
fn relation_tag_removal_distinguishes_symbols_and_preserves_the_note() {
    let library = PersonalLibrary::new();
    let edge = aede_core::graph::edges(&library.catalog, &Default::default())
        .into_iter()
        .next()
        .unwrap()
        .reference;
    let mut data = library.data();
    let entry = data.relation_entry(LOCAL_USER, &edge, 1);
    entry.tags.extend(["?", "!", "★", "Été"].map(String::from));
    entry.note = Some("Keep this relationship note".into());
    data.relation_entry("another-owner", &edge, 1)
        .tags
        .insert("?".into());
    library.save(&data);

    let id = edge.id();
    for (label, expected) in [
        ("--tag=?", &["!", "Été", "★"][..]),
        ("--tag=ete", &["!", "★"]),
    ] {
        let result = library.run(&["relation", &id, label, "--remove"]);
        assert!(result.status.success(), "{result:?}");
        let data = library.data();
        let saved = data
            .find_relation_in(&library.catalog, LOCAL_USER, &edge)
            .unwrap();
        assert_eq!(saved.note.as_deref(), Some("Keep this relationship note"));
        assert_eq!(
            saved.tags.iter().map(String::as_str).collect::<Vec<_>>(),
            expected
        );
        let other = data
            .find_relation_in(&library.catalog, "another-owner", &edge)
            .unwrap();
        assert!(other.tags.contains("?"));
    }
}

#[test]
fn note_copy_resolves_source_names_and_preserves_exact_waiting_references() {
    let library = PersonalLibrary::new();
    let album = EntityRef::of(&library.catalog, EntityKind::Release, 0).unwrap();
    let artist = EntityRef::of(&library.catalog, EntityKind::Artist, 0).unwrap();
    let waiting = EntityRef::new(EntityKind::Track, "/missing/source.flac");
    for (source, token) in [
        (library.track.clone(), "track:Song".into()),
        (artist.clone(), "artist:Artist".into()),
        (album.clone(), "album:Album".into()),
        (album.clone(), "release:Album".into()),
        (library.track.clone(), library.track.to_token()),
        (artist.clone(), artist.to_token()),
        (album.clone(), album.to_token()),
        (waiting.clone(), waiting.to_token()),
    ] {
        let mut data = aede_core::user::UserData::default();
        data.entry(LOCAL_USER, &album, 1).note = Some("replace this destination".into());
        let annotation = data.entry(LOCAL_USER, &source, 1);
        annotation.note = Some("source wording\r\n\r\n".into());
        annotation.rating = Some(4);
        annotation.loved = true;
        annotation.tags.insert("source tag".into());
        data.entry("other", &source, 1).note = Some("other owner's source".into());
        data.entry("other", &album, 1).note = Some("other owner's destination".into());
        let other = data
            .annotations
            .iter()
            .filter(|annotation| annotation.owner == "other")
            .cloned()
            .collect::<Vec<_>>();
        library.save(&data);

        let result = library.run(&["note", "album", "Album", &format!("--from={token}")]);
        assert!(
            result.status.success(),
            "source {token}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let copied = library.data();
        let destination = copied.find(LOCAL_USER, &album).unwrap();
        assert_eq!(destination.note.as_deref(), Some("source wording\r\n\r\n"));
        assert_eq!(destination.rating, Some(4));
        assert!(destination.loved);
        assert!(destination.tags.contains("source tag"));
        assert_eq!(
            copied
                .annotations
                .into_iter()
                .filter(|annotation| annotation.owner == "other")
                .collect::<Vec<_>>(),
            other
        );
    }
}

#[test]
fn note_copy_refuses_ambiguous_or_unknown_source_names_without_mutation() {
    let library = PersonalLibrary::new();
    let mut files = Vec::new();
    for path in ["/music/Album/01.flac", "/music/Other/01.flac"] {
        let mut tags = aede_core::tags::RawTags::default();
        tags.insert("title", "Song");
        tags.insert("artist", "Artist");
        tags.insert("album", "Album");
        files.push(aede_core::model::ScannedFile {
            path: path.into(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        });
    }
    let catalog = aede_core::model::build(files, vec!["/music".into()], 1, &[]);
    aede_core::store::save(&catalog, &aede_core::store::catalog_path(&library.dir)).unwrap();
    let before = library.bytes();
    for (source, diagnostic) in [
        ("track:Song", "matches 2 tracks"),
        ("artist:Missing", "no artist matches"),
        ("unknown:Song", "not a kind of thing"),
        ("Song", "--from takes"),
    ] {
        let result = library.run(&[
            "note",
            &library.track.to_token(),
            &format!("--from={source}"),
        ]);
        assert!(!result.status.success(), "accepted source {source}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(diagnostic),
            "source {source}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(library.bytes(), before);
    }
}

#[test]
fn note_uses_the_exact_waiting_reference_of_the_local_owner() {
    let library = PersonalLibrary::new();
    let waiting = EntityRef::new(EntityKind::Track, "/away/01.flac");
    let remote = EntityRef::new(EntityKind::Track, "/away/02.flac");
    let unknown = EntityRef::new(EntityKind::Track, "/away/03.flac");
    let mut data = library.data();
    data.entry(LOCAL_USER, &waiting, 1).note = Some("Keep until the drive is back".into());
    data.entry("other-owner", &waiting, 1).note = Some("Other note on the same track".into());
    data.entry("other-owner", &remote, 1).note = Some("Private note".into());
    library.save(&data);
    let before = library.bytes();

    for target in [&remote, &unknown] {
        let refused = library.run(&["note", &target.to_token(), "--text=Refused edit"]);
        assert!(!refused.status.success(), "{refused:?}");
        assert_eq!(library.bytes(), before);
    }
    let reference = waiting.to_token();
    let held = library.run(&["note", &reference]);
    assert!(held.status.success(), "{held:?}");
    assert!(String::from_utf8_lossy(&held.stdout).contains("Keep until the drive is back"));
    assert_eq!(library.bytes(), before);

    let edited = library.run(&["note", &reference, "--text=Updated note"]);
    assert!(edited.status.success(), "{edited:?}");
    let data = library.data();
    assert_eq!(
        data.find(LOCAL_USER, &waiting).unwrap().note.as_deref(),
        Some("Updated note")
    );

    let removed = library.run(&["note", &reference, "--remove"]);
    assert!(removed.status.success(), "{removed:?}");
    let data = library.data();
    assert!(data.find(LOCAL_USER, &waiting).is_none());
    assert_eq!(
        data.find("other-owner", &waiting).unwrap().note.as_deref(),
        Some("Other note on the same track")
    );
    assert_eq!(
        data.find("other-owner", &remote).unwrap().note.as_deref(),
        Some("Private note")
    );
}

#[test]
fn note_append_requires_supplied_text_and_refuses_removal_without_mutation() {
    let library = PersonalLibrary::new();
    let before = library.bytes();
    for options in [vec!["--append", "--remove"], vec!["--append"]] {
        let token = library.track.to_token();
        let mut args = vec!["note", &token];
        args.extend(options);
        let result = library.run(&args);
        assert!(
            !result.status.success(),
            "accepted {args:?}: {}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("--append"));
        assert_eq!(library.bytes(), before);
    }
}

#[test]
fn catalog_selections_refuse_an_output_file_without_a_machine_format() {
    let library = PersonalLibrary::new();
    let mut data = library.data();
    data.save_collection(LOCAL_USER, "All songs", "title:Song", 1)
        .unwrap();
    library.save(&data);
    let before = library.bytes();
    let path = library.dir.join("should-not-be-ignored.json");
    for command in [
        vec!["albums"],
        vec!["artists"],
        vec!["genres"],
        vec!["labels"],
        vec!["years"],
        vec!["favourites"],
        vec!["query", "title:Song"],
        vec!["collection", "All songs"],
        vec!["album", "Album"],
        vec!["artist", "Artist"],
        vec!["track", "Song"],
        vec!["search", "Song"],
    ] {
        let mut args = command.clone();
        args.extend(["--output", path.to_str().unwrap()]);
        let result = library.run(&args);
        assert!(
            !result.status.success(),
            "{command:?} silently ignored --output"
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("--output"));
        assert!(!path.exists());
        assert_eq!(library.bytes(), before);
    }
}
