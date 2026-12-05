//! Personal interchange refuses data outside the selected bundle contract.

#[path = "annotation_command_support/mod.rs"]
mod support;

use aede_core::json::Json;
use aede_core::user::{
    self, ClientPreference, LOCAL_USER, PlaybackSettings, PlaybackState, Scrobble, UserData,
};
use support::PersonalLibrary;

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
