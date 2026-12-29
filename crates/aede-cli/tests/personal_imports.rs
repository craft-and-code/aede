//! Personal interchange refuses data outside the selected bundle contract.

#[path = "annotation_command_support/mod.rs"]
mod support;

use aede_core::json::Json;
use aede_core::user::{
    self, ClientPreference, LOCAL_USER, PlaybackSettings, PlaybackState, Scrobble, UserData,
};
use support::PersonalLibrary;

#[test]
fn notes_import_reads_the_named_user_json_beside_an_unrelated_database() {
    let library = PersonalLibrary::new();
    let folder = library.dir.join("archive");
    std::fs::create_dir(&folder).unwrap();
    let path = user::user_path(&folder);
    let database = folder.join(user::sqlite::FILE);
    let mut incoming = UserData::default();
    incoming.entry(LOCAL_USER, &library.track, 2).note = Some("note from the export".into());
    let document = user::to_json(&incoming).to_string_pretty();
    std::fs::write(&path, document.as_bytes()).unwrap();
    std::fs::write(&database, b"unrelated database bytes").unwrap();

    let result = library.run(&["notes", "--import", path.to_str().unwrap()]);
    assert!(result.status.success(), "{result:?}");
    let held = library.data();
    assert_eq!(
        held.find(LOCAL_USER, &library.track)
            .unwrap()
            .note
            .as_deref(),
        Some("note from the export")
    );
    assert_eq!(std::fs::read(path).unwrap(), document.as_bytes());
    assert_eq!(
        std::fs::read(database).unwrap(),
        b"unrelated database bytes"
    );
}

#[test]
fn saved_browsing_criteria_use_the_same_unknown_values_as_ordinary_queries() {
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        if sqlite {
            aede_core::store::sqlite::migrate(&library.dir).unwrap();
        }
        let browse = |criteria: &str| {
            format!(
                r#"browse-v1:{{"view":"tracks","mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":"","criteria":"{criteria}"}}"#
            )
        };
        for (name, criteria) in [
            ("Unknown", "NOT genre:Misspelled"),
            ("Matching", "title:Song"),
        ] {
            let saved = library.run(&["collection", name, "--query", &browse(criteria)]);
            assert!(saved.status.success(), "{saved:?}");
        }
        let before = library.bytes();
        let graph = aede_core::store::catalog_path(&library.dir);
        let graph_bytes = std::fs::read(&graph).unwrap();
        let plain = library.run(&["query", "NOT genre:Misspelled", "--json"]);
        assert!(!plain.status.success(), "{plain:?}");
        let output = library.run(&["collection", "Unknown", "--json"]);
        let listed = library.run(&["collections"]);
        assert!(listed.status.success(), "{listed:?}");
        let table = String::from_utf8(listed.stdout).unwrap();
        let count = |name| {
            table.lines().find_map(|line| {
                let mut cells = line.split_whitespace();
                (cells.next() == Some(name)).then(|| cells.next()).flatten()
            })
        };
        let matching = library.run(&["collection", "Matching", "--json"]);
        assert!(matching.status.success(), "{matching:?}");
        assert!(String::from_utf8_lossy(&matching.stdout).contains("Song"));
        assert_eq!(count("Matching"), Some("1"));
        assert_eq!(library.bytes(), before);
        assert_eq!(std::fs::read(graph).unwrap(), graph_bytes);
        assert!(!output.status.success(), "{output:?}; {table}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("no genre matches"));
        assert_eq!(count("Unknown"), Some("?"), "{table}");
    }
}

#[test]
fn cli_collection_saves_share_the_application_rule_budget() {
    let library = PersonalLibrary::new();
    let original = library.run(&["collection", "Road", "--query", "title:Song"]);
    assert!(original.status.success(), "{original:?}");
    let before = library.bytes();
    let oversized = format!("title:Song{}", " OR title:Song".repeat(600));
    let mut failures = Vec::new();
    for (name, expression) in [
        ("Road", "  "),
        ("Road", oversized.as_str()),
        ("New", oversized.as_str()),
    ] {
        let output = library.run(&["collection", name, "--query", expression]);
        let unchanged = library.bytes() == before;
        if output.status.success() || !unchanged {
            failures.push(format!(
                "{name} expression of {} bytes: success={}, store preserved={unchanged}",
                expression.len(),
                output.status.success()
            ));
        }
        if !unchanged {
            std::fs::write(user::user_path(&library.dir), &before).unwrap();
        }
    }
    let explicit_all = library.run(&["collection", "Everything", "--query", "\"\""]);
    assert!(explicit_all.status.success(), "{explicit_all:?}");
    let matching = library.run(&["collection", "Everything", "--json"]);
    assert!(matching.status.success(), "{matching:?}");
    assert!(String::from_utf8_lossy(&matching.stdout).contains("Song"));
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn cli_collection_saves_share_the_application_name_budget() {
    let library = PersonalLibrary::new();
    let allowed = "é".repeat(128);
    let oversized = format!("{allowed}é");
    let accepted = library.run(&["collection", &allowed, "--query", "title:Song"]);
    assert!(accepted.status.success(), "{accepted:?}");
    let before = library.bytes();
    let refused = library.run(&["collection", &oversized, "--query", "title:Song"]);
    assert!(!refused.status.success(), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("256 bytes"));
    assert_eq!(library.bytes(), before);

    // A name stored by an older CLI must still be readable and removable.
    let mut legacy = library.data();
    legacy.collections[0].name = oversized.clone();
    library.save(&legacy);
    let held = library.run(&["collection", &oversized, "--json"]);
    assert!(held.status.success(), "{held:?}");
    assert!(String::from_utf8_lossy(&held.stdout).contains("Song"));
    let removed = library.run(&["collection", &oversized, "--remove"]);
    assert!(removed.status.success(), "{removed:?}");
    assert!(library.data().collections.is_empty());
}

#[test]
fn personal_and_rules_import_refuse_malformed_collection_dates_before_publication() {
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        if sqlite {
            aede_core::store::save(&library.catalog, &library.dir.join("catalog.sqlite3")).unwrap();
        }
        let mut current = library.data();
        current
            .save_collection("another-owner", "Private selection", "loved", 10)
            .unwrap();
        library.save(&current);
        aede_core::sources::save(
            &Default::default(),
            &aede_core::sources::sources_path(&library.dir),
        )
        .unwrap();
        let snapshot = || {
            [
                "catalog.json",
                "catalog.sqlite3",
                "user.json",
                "sources.json",
                "conclusions.json",
            ]
            .map(|name| std::fs::read(library.dir.join(name)).ok())
        };
        let before = snapshot();
        for command in ["notes", "rules"] {
            let mut incoming = UserData::default();
            incoming
                .save_collection(LOCAL_USER, "Imported selection", "loved", 20)
                .unwrap();
            for (field, invalid) in [
                ("created_at", Json::Str("later".into())),
                ("updated_at", Json::Num(-1.0)),
            ] {
                library.save(&current);
                let mut personal = user::to_json(&incoming);
                let mut rows = personal
                    .get("collections")
                    .unwrap()
                    .as_arr()
                    .unwrap()
                    .to_vec();
                rows[0].set(field, invalid);
                personal.set("collections", Json::Arr(rows));
                let document = if command == "notes" {
                    personal
                } else {
                    let mut bundle =
                        aede_core::portable_rules::to_json(&incoming, &Default::default());
                    bundle.set("user", personal);
                    bundle
                };
                let path = library
                    .dir
                    .join(format!("{command}-invalid-collection.json"));
                let bytes = document.to_string_pretty();
                std::fs::write(&path, &bytes).unwrap();
                let result = library.run(&[command, "--import", path.to_str().unwrap()]);
                if result.status.success() || snapshot() != before {
                    failures.push(format!("sqlite={sqlite} {command} {field}: malformed collection date imported or stores changed"));
                }
                assert_eq!(std::fs::read(&path).unwrap(), bytes.as_bytes());
            }
            library.save(&current);
            incoming.collections[0].created_at = 0;
            let valid = if command == "notes" {
                user::to_json(&incoming)
            } else {
                aede_core::portable_rules::to_json(&incoming, &Default::default())
            };
            let path = library.dir.join(format!("{command}-valid-collection.json"));
            let bytes = valid.to_string_pretty();
            std::fs::write(&path, &bytes).unwrap();
            let result = library.run(&[command, "--import", path.to_str().unwrap()]);
            assert!(result.status.success(), "{result:?}");
            let data = library.data();
            assert_eq!(
                data.collection(LOCAL_USER, "Imported selection"),
                Some(&incoming.collections[0])
            );
            assert_eq!(
                data.collection("another-owner", "Private selection"),
                current.collection("another-owner", "Private selection")
            );
            assert_eq!(
                data.find(LOCAL_USER, &library.track),
                current.find(LOCAL_USER, &library.track)
            );
            assert_eq!(std::fs::read(path).unwrap(), bytes.as_bytes());
            library.save(&current);
            assert_eq!(snapshot(), before);
        }
    }
    assert!(
        failures.is_empty(),
        "malformed collection imports accepted: {failures:#?}"
    );
}

#[test]
fn m2_collections_audit_rules_import_reports_collections_separately() {
    let library = PersonalLibrary::new();
    let mut incoming = UserData::default();
    incoming
        .save_collection(LOCAL_USER, "Portable selection", "loved", 1)
        .unwrap();
    let path = library.dir.join("portable-rules.json");
    for (expression, at, expected, kept) in [
        ("loved", 1, 1, 0),
        ("rating:4", 2, 1, 0),
        ("rating:4", 2, 0, 1),
    ] {
        incoming.collections[0].expression = expression.into();
        incoming.collections[0].updated_at = at;
        let document = aede_core::portable_rules::to_json(&incoming, &Default::default());
        std::fs::write(&path, document.to_string_pretty()).unwrap();
        let result = library.run(&["rules", "--import", path.to_str().unwrap()]);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            library
                .data()
                .collection(LOCAL_USER, "Portable selection")
                .unwrap()
                .expression,
            expression
        );
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(
            output.contains(&format!("{expected} collection")),
            "{output}"
        );
        assert!(output.contains(&format!("{kept} kept")), "{output}");
    }
}

#[test]
fn personal_import_refuses_raw_bytes_beyond_the_store_budget_before_writing() {
    use std::io::Write;

    let library = PersonalLibrary::new();
    let before = library.bytes();
    let path = library.dir.join("oversized-personal.json");
    let mut file = std::fs::File::create(&path).unwrap();
    let mut incoming = UserData::default();
    incoming.entry(LOCAL_USER, &library.track, 10).note = Some("Do not import".into());
    file.write_all(user::to_json(&incoming).to_string_pretty().as_bytes())
        .unwrap();
    // Valid JSON whitespace must count toward the input budget, without a
    // giant allocation in the test fixture itself.
    let padding = [b' '; 64 * 1024];
    for _ in 0..user::USER_MAX_BYTES / padding.len() {
        file.write_all(&padding).unwrap();
    }
    drop(file);
    let result = library.run(&["notes", "--import", path.to_str().unwrap()]);
    assert!(
        !result.status.success(),
        "accepted an input beyond the personal-store byte budget"
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("byte limit"));
    assert_eq!(library.bytes(), before);
}

#[test]
fn rules_import_refuses_private_media_state_without_changing_either_store() {
    for table in [
        "client_preferences",
        "playlists",
        "scrobbles",
        "playback_states",
    ] {
        let library = PersonalLibrary::new();
        let mut existing = library.data();
        let target =
            user::EntityRef::of(&library.catalog, aede_core::model::EntityKind::Track, 0).unwrap();
        existing.entry("another-owner", &target, 1).note = Some("Keep this private".into());
        library.save(&existing);
        let mut incoming = UserData::default();
        match table {
            "client_preferences" => incoming.client_preferences.push(ClientPreference {
                owner: LOCAL_USER.into(),
                key: "desktop.layout".into(),
                value: "{\"mode\":\"list\"}".into(),
            }),
            "playlists" => {
                incoming
                    .create_playlist(LOCAL_USER, "Imported list", vec![library.track.clone()], 1)
                    .unwrap();
            }
            "scrobbles" => incoming.scrobbles.push(Scrobble {
                owner: LOCAL_USER.into(),
                track: library.track.clone(),
                at_ms: 1000,
            }),
            "playback_states" => incoming
                .set_playback_state(PlaybackState {
                    owner: LOCAL_USER.into(),
                    profile: "desktop".into(),
                    session_id: "imported-session".into(),
                    revision: 1,
                    entries: vec![],
                    current_occurrence: None,
                    position_ms: 0,
                    settings: PlaybackSettings::default(),
                    updated_at: 1,
                })
                .unwrap(),
            _ => unreachable!(),
        }
        let personal = user::to_json(&incoming);
        user::from_json(&personal).expect("the injected table is valid personal data");
        let sources = aede_core::sources::Sources::default();
        let sources_path = aede_core::sources::sources_path(&library.dir);
        aede_core::sources::save(&sources, &sources_path).unwrap();
        let before_user = library.bytes();
        let before_sources = std::fs::read(&sources_path).unwrap();
        let mut root = Json::obj();
        root.set("format", "aede-rules".into());
        root.set("format_version", 1u32.into());
        root.set("user", personal);
        root.set("sources", aede_core::sources::to_json(&sources));
        let path = library.dir.join("unexpected-private-data.json");
        std::fs::write(&path, root.to_string_pretty()).unwrap();

        let result = library.run(&["rules", "--import", path.to_str().unwrap()]);
        assert!(
            !result.status.success(),
            "rules imported forbidden table {table}: {}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("use notes or backup"));
        assert_eq!(
            library.bytes(),
            before_user,
            "user store changed for {table}"
        );
        assert_eq!(
            std::fs::read(&sources_path).unwrap(),
            before_sources,
            "source store changed for {table}"
        );
    }
}

#[test]
fn m0_audit_history_clear_counts_imported_external_visits_before_confirmation() {
    let mut failures = Vec::new();
    for native in [false, true] {
        let library = PersonalLibrary::new();
        let mut local = library.data();
        let annotation = local.entry(LOCAL_USER, &library.track, 1);
        annotation.loved = true;
        annotation.rating = Some(4);
        annotation.tags.insert("keep this label".into());
        library.save(&local);
        let mut incoming = UserData::default();
        let now = aede_core::clock::now_seconds();
        for owner in [LOCAL_USER, "another-owner"] {
            for kind in ["radio", "podcast", "video"] {
                user::external::record(
                    &mut incoming,
                    user::ExternalListen {
                        owner: owner.into(),
                        kind: kind.into(),
                        event_id: format!("{owner}-{kind}"),
                        key: if kind == "video" {
                            "a".repeat(64)
                        } else {
                            format!("example-{kind}")
                        },
                        title: format!("Example {kind}"),
                        artist: None,
                        album: None,
                        broadcasts: if kind == "podcast" {
                            vec!["Episode One".into()]
                        } else {
                            Vec::new()
                        },
                        started_at: now,
                        updated_at: now,
                        duration_ms: 1000,
                    },
                    now,
                )
                .unwrap();
            }
            // A foreign native event must never make the local preflight nonempty.
            if native || owner != LOCAL_USER {
                incoming.record_play(user::Play {
                    owner: owner.into(),
                    track: library.track.clone(),
                    at: now,
                    ms_played: 1000,
                    position_ms: None,
                    completed: true,
                });
            }
        }
        incoming.entry("another-owner", &library.track, 1).note =
            Some("Keep this private note".into());
        let path = library.dir.join("imported-history.json");
        let document = user::to_json(&incoming).to_string_pretty();
        std::fs::write(&path, &document).unwrap();
        let imported = library.run(&["notes", "--import", path.to_str().unwrap()]);
        assert!(imported.status.success(), "{imported:?}");
        let before = library.data();
        assert_eq!(before.radio_history.len(), 2);
        assert_eq!(before.podcast_history.len(), 2);
        assert_eq!(before.video_history.len(), 2);
        let before_bytes = library.bytes();
        let stores: Vec<_> = [
            "catalog.json",
            "catalog.sqlite3",
            "conclusions.json",
            "sources.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.dir.join(name)).ok()))
        .collect();
        // Use the existing domain operation to describe the actual deletion;
        // the CLI confirmation must cover that same operation, not a second scope.
        let mut expected = before.clone();
        let (plays, counts) = expected.forget_history(LOCAL_USER);
        assert_eq!(plays, 3 + usize::from(native));
        assert_eq!(counts, usize::from(native));
        let question = format!(
            "Forget {plays} listens and {counts} play count{}?",
            if counts > 1 { "s" } else { "" }
        );
        let refused = library.run(&["history", "--remove"]);
        if refused.status.success() || !String::from_utf8_lossy(&refused.stderr).contains("--yes") {
            failures.push(format!("native={native}: unconfirmed imported history did not require approval: {refused:?}"));
        }
        if !String::from_utf8_lossy(&refused.stdout).contains(&question) {
            failures.push(format!(
                "native={native}: preview omitted imported visits; expected {question:?}, got {:?}",
                String::from_utf8_lossy(&refused.stdout)
            ));
        }
        assert_eq!(
            library.bytes(),
            before_bytes,
            "unconfirmed removal must preserve every byte"
        );
        let cleared = library.run(&["history", "--remove", "--yes"]);
        assert!(cleared.status.success(), "{cleared:?}");
        let output = String::from_utf8_lossy(&cleared.stdout);
        if !output.contains(&question)
            || !output.contains(&format!(
                "{plays} listens and {counts} play count{} forgotten",
                if counts > 1 { "s" } else { "" }
            ))
        {
            failures.push(format!(
                "native={native}: confirmation/result did not describe the same deletion: {output}"
            ));
        }
        let after = library.data();
        if after.plays != expected.plays
            || after.counts != expected.counts
            || after.radio_history != expected.radio_history
            || after.podcast_history != expected.podcast_history
            || after.video_history != expected.video_history
        {
            failures.push(format!("native={native}: local imported history remained or a foreign owner's history changed"));
        }
        assert_eq!(
            after.annotations, before.annotations,
            "notes, tags, ratings and favourites remain"
        );
        assert_eq!(
            after.external_totals, before.external_totals,
            "durable totals keep their separate lifetime"
        );
        assert_eq!(
            after.external_listens, before.external_listens,
            "clearing history preserves retry evidence"
        );
        for (name, bytes) in stores {
            assert_eq!(
                std::fs::read(library.dir.join(name)).ok(),
                bytes,
                "history changed {name}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            document,
            "the imported document stays intact"
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_personal_and_rules_import_refuse_malformed_notes_before_merging() {
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        if sqlite {
            let json_path = aede_core::store::catalog_path(&library.dir);
            let sqlite_path = library.dir.join("catalog.sqlite3");
            aede_core::store::save(&library.catalog, &sqlite_path).unwrap();
            std::fs::remove_file(json_path).unwrap();
        }
        let mut current = library.data();
        current.entry("another-owner", &library.track, 1).note =
            Some("Foreign private note".into());
        let relation = aede_core::graph::RelationRef {
            source: library.track.clone(),
            kind: "example".into(),
            target: library.track.clone(),
            provenance: "manual".into(),
            source_id: None,
        };
        current.relation_entry(LOCAL_USER, &relation, 1).note =
            Some("Keep this relation note".into());
        library.save(&current);
        let sources_path = aede_core::sources::sources_path(&library.dir);
        aede_core::sources::save(&Default::default(), &sources_path).unwrap();
        let stores: Vec<_> = [
            "user.json",
            "catalog.json",
            "catalog.sqlite3",
            "sources.json",
            "conclusions.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.dir.join(name)).ok()))
        .collect();
        for command in ["notes", "rules"] {
            library.save(&current);
            let mut incoming = UserData::default();
            if command == "notes" {
                incoming.entry(LOCAL_USER, &library.track, 100).note =
                    Some("Valid replacement".into());
            } else {
                let entry = incoming.relation_entry(LOCAL_USER, &relation, 100);
                entry.note = Some("Private relation".into());
                entry.tags.insert("retained tag".into());
            }
            let mut personal = user::to_json(&incoming);
            let table = if command == "notes" {
                "annotations"
            } else {
                "relation_annotations"
            };
            let mut rows = personal.get(table).unwrap().as_arr().unwrap().to_vec();
            rows[0].set("note", Json::Num(42.0));
            personal.set(table, Json::Arr(rows));
            let document = if command == "notes" {
                personal
            } else {
                let mut root = aede_core::portable_rules::to_json(&incoming, &Default::default());
                root.set("user", personal);
                root
            };
            let bytes = document.to_string_pretty();
            let path = library.dir.join(format!("{command}-invalid.json"));
            std::fs::write(&path, &bytes).unwrap();
            let output = library.run(&[command, "--import", path.to_str().unwrap()]);
            if output.status.success() {
                failures.push(format!(
                    "sqlite={sqlite} {command}: malformed note imported: {output:?}"
                ));
            }
            for (name, before) in &stores {
                if std::fs::read(library.dir.join(name)).ok() != *before {
                    failures.push(format!(
                        "sqlite={sqlite} {command}: {name} changed after malformed import"
                    ));
                }
            }
            assert_eq!(std::fs::read(path).unwrap(), bytes.as_bytes());
            library.save(&current);
            let valid = if command == "notes" {
                user::to_json(&incoming)
            } else {
                aede_core::portable_rules::to_json(&incoming, &Default::default())
            };
            let valid_bytes = valid.to_string_pretty();
            let valid_path = library.dir.join(format!("{command}-valid.json"));
            std::fs::write(&valid_path, &valid_bytes).unwrap();
            let imported = library.run(&[command, "--import", valid_path.to_str().unwrap()]);
            assert!(imported.status.success(), "{imported:?}");
            let after = library.data();
            assert_eq!(
                after
                    .find("another-owner", &library.track)
                    .unwrap()
                    .note
                    .as_deref(),
                Some("Foreign private note")
            );
            if command == "notes" {
                assert_eq!(
                    after
                        .find(LOCAL_USER, &library.track)
                        .unwrap()
                        .note
                        .as_deref(),
                    Some("Valid replacement")
                );
            } else {
                assert_eq!(
                    after
                        .find_relation(LOCAL_USER, &relation)
                        .unwrap()
                        .note
                        .as_deref(),
                    Some("Private relation")
                );
            }
            assert_eq!(std::fs::read(valid_path).unwrap(), valid_bytes.as_bytes());
            for (name, before) in stores.iter().filter(|(name, _)| *name != "user.json") {
                assert_eq!(
                    std::fs::read(library.dir.join(name)).ok(),
                    *before,
                    "valid import changed {name}"
                );
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_history_import_refuses_fabricated_zero_values_before_merging() {
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        if sqlite {
            aede_core::store::save(&library.catalog, &library.dir.join("catalog.sqlite3")).unwrap();
            std::fs::remove_file(aede_core::store::catalog_path(&library.dir)).unwrap();
        }
        let mut current = library.data();
        for owner in [LOCAL_USER, "another-owner"] {
            current.record_play(user::Play {
                owner: owner.into(),
                track: library.track.clone(),
                at: 10,
                ms_played: 1000,
                position_ms: None,
                completed: false,
            });
        }
        library.save(&current);
        let stores: Vec<_> = [
            "user.json",
            "catalog.json",
            "catalog.sqlite3",
            "sources.json",
            "conclusions.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.dir.join(name)).ok()))
        .collect();
        let mut incoming = UserData::default();
        incoming.plays.push(user::Play {
            owner: LOCAL_USER.into(),
            track: library.track.clone(),
            at: 100,
            ms_played: 1234,
            position_ms: Some(1234),
            completed: false,
        });
        incoming.counts.push(user::PlayCount {
            owner: LOCAL_USER.into(),
            track: library.track.clone(),
            count: 2,
            completed_count: 0,
            native_ms: None,
            native_count: None,
            last_played: 100,
        });
        for (table, field) in [
            ("plays", "at"),
            ("plays", "ms_played"),
            ("plays", "completed"),
            ("counts", "count"),
            ("counts", "last_played"),
        ] {
            library.save(&current);
            let mut document = user::to_json(&incoming);
            let mut rows = document.get(table).unwrap().as_arr().unwrap().to_vec();
            rows[0].set(field, "invalid scalar".into());
            document.set(table, Json::Arr(rows));
            let bytes = document.to_string_pretty();
            let path = library.dir.join(format!("history-{table}-{field}.json"));
            std::fs::write(&path, &bytes).unwrap();
            let output = library.run(&["notes", "--import", path.to_str().unwrap()]);
            if output.status.success() {
                failures.push(format!(
                    "sqlite={sqlite} {table}.{field}: malformed history imported"
                ));
            }
            for (name, before) in &stores {
                if std::fs::read(library.dir.join(name)).ok() != *before {
                    failures.push(format!(
                        "sqlite={sqlite} {table}.{field}: {name} changed after malformed import"
                    ));
                }
            }
            assert_eq!(std::fs::read(path).unwrap(), bytes.as_bytes());
        }
        library.save(&current);
        let path = library.dir.join("history-valid.json");
        let bytes = user::to_json(&incoming).to_string_pretty();
        std::fs::write(&path, &bytes).unwrap();
        for _ in 0..2 {
            let output = library.run(&["notes", "--import", path.to_str().unwrap()]);
            assert!(output.status.success(), "{output:?}");
            let after = library.data();
            assert_eq!(
                after
                    .plays
                    .iter()
                    .filter(|row| row.owner == LOCAL_USER)
                    .count(),
                2
            );
            assert_eq!(after.play_count(LOCAL_USER, &library.track), 2);
            assert_eq!(
                after
                    .plays
                    .iter()
                    .filter(|row| row.owner != LOCAL_USER)
                    .collect::<Vec<_>>(),
                current
                    .plays
                    .iter()
                    .filter(|row| row.owner != LOCAL_USER)
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                after
                    .counts
                    .iter()
                    .filter(|row| row.owner != LOCAL_USER)
                    .collect::<Vec<_>>(),
                current
                    .counts
                    .iter()
                    .filter(|row| row.owner != LOCAL_USER)
                    .collect::<Vec<_>>()
            );
            assert_eq!(after.annotations, current.annotations);
            for (name, before) in stores.iter().filter(|(name, _)| *name != "user.json") {
                assert_eq!(
                    std::fs::read(library.dir.join(name)).ok(),
                    *before,
                    "valid import changed {name}"
                );
            }
        }
        assert_eq!(std::fs::read(path).unwrap(), bytes.as_bytes());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_personal_import_refuses_a_lost_undo_snapshot_and_retains_valid_undo() {
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        if sqlite {
            aede_core::store::save(&library.catalog, &library.dir.join("catalog.sqlite3")).unwrap();
            std::fs::remove_file(aede_core::store::catalog_path(&library.dir)).unwrap();
        }
        let mut current = library.data();
        current.entry("another-owner", &library.track, 1).note = Some("Other private note".into());
        library.save(&current);
        let stores: Vec<_> = [
            "user.json",
            "catalog.json",
            "catalog.sqlite3",
            "sources.json",
            "conclusions.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.dir.join(name)).ok()))
        .collect();
        let from =
            user::EntityRef::new(aede_core::model::EntityKind::Track, "/unavailable/old.flac");
        let mut incoming = UserData::default();
        incoming.entry(LOCAL_USER, &from, 10).note = Some("Undo note".into());
        let id = incoming
            .relink(LOCAL_USER, &from, &library.track, &library.catalog, 20)
            .unwrap();
        for case in ["note", "version", "origin", "undone"] {
            library.save(&current);
            let mut document = user::to_json(&incoming);
            let mut rows = document.get("relinks").unwrap().as_arr().unwrap().to_vec();
            let mut before = rows[0].get("before").unwrap().clone();
            if case == "note" {
                let mut annotations = before
                    .get("annotations")
                    .unwrap()
                    .as_arr()
                    .unwrap()
                    .to_vec();
                annotations[0].set("note", Json::Num(42.0));
                before.set("annotations", Json::Arr(annotations));
            } else if case == "version" {
                before.set("format_version", (user::USER_FORMAT_VERSION + 1).into());
            }
            rows[0].set("before", before);
            if case == "origin" {
                rows[0].set("origin_id", Json::Num(-1.0));
            }
            if case == "undone" {
                rows[0].set("undone_at", "bad date".into());
            }

            document.set("relinks", Json::Arr(rows));
            let bytes = document.to_string_pretty();
            let path = library.dir.join(format!("damaged-undo-{case}.json"));
            std::fs::write(&path, &bytes).unwrap();
            let output = library.run(&["notes", "--import", path.to_str().unwrap()]);
            if output.status.success() {
                failures.push(format!(
                    "sqlite={sqlite} {case}: personal import silently changed undo evidence"
                ));
            }
            for (name, bytes) in &stores {
                if std::fs::read(library.dir.join(name)).ok() != *bytes {
                    failures.push(format!(
                        "sqlite={sqlite} {case}: {name} changed after damaged undo import"
                    ));
                }
            }
            assert_eq!(std::fs::read(path).unwrap(), bytes.as_bytes());
        }
        library.save(&current);
        let path = library.dir.join("valid-undo.json");
        let bytes = user::to_json(&incoming).to_string_pretty();
        std::fs::write(&path, &bytes).unwrap();
        let imported = library.run(&["notes", "--import", path.to_str().unwrap()]);
        assert!(imported.status.success(), "{imported:?}");
        assert_eq!(
            user::to_json(&library.data()).get("relinks"),
            user::to_json(&incoming).get("relinks")
        );
        let undone = library.run(&["notes", "--undo-relink", &id.to_string()]);
        assert!(undone.status.success(), "{undone:?}");
        let after = library.data();
        assert_eq!(
            after.find(LOCAL_USER, &from).unwrap().note.as_deref(),
            Some("Undo note")
        );
        assert_eq!(
            after
                .find("another-owner", &library.track)
                .unwrap()
                .note
                .as_deref(),
            Some("Other private note")
        );
        assert!(after.relinks[0].undone_at.is_some());
        for (name, before) in stores.iter().filter(|(name, _)| *name != "user.json") {
            assert_eq!(
                std::fs::read(library.dir.join(name)).ok(),
                *before,
                "valid undo changed {name}"
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), bytes.as_bytes());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
