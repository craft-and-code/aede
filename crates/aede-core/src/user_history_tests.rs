use super::test_support::{TemporaryUser, library};
use super::*;

fn play(owner: &str, at: u64) -> Play {
    Play {
        position_ms: None,
        owner: owner.into(),
        track: EntityRef::new(EntityKind::Track, "/music/01.flac"),
        at,
        ms_played: 1000,
        completed: true,
    }
}
fn scrobble(owner: &str, at_ms: u64) -> Scrobble {
    Scrobble {
        owner: owner.into(),
        track: EntityRef::new(EntityKind::Track, "/music/01.flac"),
        at_ms,
    }
}

#[test]
fn listening_counters_must_be_unique_per_owner_and_track() {
    let fixture = TemporaryUser::new();
    let path = fixture.path();
    let mut personal = UserData::default();
    personal.record_play(play("alice", 1));
    personal.record_play(play("bob", 2));
    save(&personal, &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    assert_eq!(load(&path).unwrap().unwrap().counts, personal.counts);

    for count in [1, 2] {
        let mut duplicate = personal.clone();
        let mut extra = duplicate.counts[0].clone();
        extra.count = count;
        duplicate.counts.push(extra);
        assert!(matches!(
            from_json(&to_json(&duplicate)),
            Err(crate::store::StoreError::Invalid(
                "duplicate personal listening counter"
            ))
        ));
        assert!(save(&duplicate, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}

#[test]
fn forgetting_one_listen_preserves_other_zero_counters_and_their_relink_undo() {
    let fixture = TemporaryUser::new();
    let catalog = library(&["/new/01.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/01.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/01.flac");
    let mut data = UserData::default();
    data.counts.push(PlayCount {
        owner: "other".into(),
        track: from.clone(),
        count: 0,
        completed_count: 0,
        native_ms: None,
        native_count: None,
        last_played: 0,
    });
    data.counts.push(PlayCount {
        owner: LOCAL_USER.into(),
        track: EntityRef::new(EntityKind::Track, "/unrelated/01.flac"),
        count: 0,
        completed_count: 0,
        native_ms: None,
        native_count: None,
        last_played: 0,
    });
    // Zero counters are valid persisted personal data, including as a
    // waiting reference and as the complete snapshot of an undoable relink.
    save(&data, &fixture.path()).unwrap();
    let mut data = load(&fixture.path()).unwrap().unwrap();
    assert_eq!(data.counts.len(), 2);
    let id = data.relink("other", &from, &to, &catalog, 2).unwrap();
    let mut local_play = play(LOCAL_USER, 3);
    local_play.track = to.clone();
    data.record_play(local_play);
    save(&data, &fixture.path()).unwrap();
    let mut data = load(&fixture.path()).unwrap().unwrap();
    assert!(data.preview_undo_relink("other", id).is_ok());
    let untouched: Vec<_> = data
        .counts
        .iter()
        .filter(|count| count.owner != LOCAL_USER || count.track != to)
        .cloned()
        .collect();

    assert!(data.forget_last_play(LOCAL_USER, &to));
    assert_eq!(data.play_count(LOCAL_USER, &to), 0);
    let undo = data.preview_undo_relink("other", id);
    assert!(undo.is_ok(), "another owner's undo changed: {undo:?}");
    assert_eq!(data.counts, untouched);
    data.undo_relink("other", id, 4).unwrap();
    assert_eq!(data.counts[0].track, from);
}

#[test]
fn forgetting_a_retained_listen_preserves_newer_counter_only_evidence() {
    let mut held = UserData::default();
    let visit = play("alice", 100);
    held.record_play(visit.clone());
    held.record_play(play("bob", 200));
    let mut imported = UserData::default();
    imported.counts.push(PlayCount {
        owner: visit.owner.clone(),
        track: visit.track.clone(),
        count: 3,
        completed_count: 3,
        native_ms: None,
        native_count: None,
        last_played: 150,
    });
    merge(&mut held, from_json(&to_json(&imported)).unwrap());
    assert!(held.forget_last_play(&visit.owner, &visit.track));
    let restored = from_json(&to_json(&held)).unwrap();
    let count = restored
        .counts
        .iter()
        .find(|row| row.owner == "alice")
        .unwrap();
    assert_eq!(
        (count.count, count.completed_count, count.last_played),
        (2, 2, 150)
    );
    assert_eq!(restored.plays, [play("bob", 200)]);
    assert_eq!(restored.play_count("bob", &visit.track), 1);
}

#[test]
fn another_accounts_native_listens_never_evict_the_owners_recent_history() {
    let mut data = UserData::default();
    let alice = play("alice", 1);
    data.record_play(alice.clone());
    for at in 2..HISTORY_LIMIT as u64 + 42 {
        data.record_play(play("bob", at));
    }
    assert_eq!(
        data.plays
            .iter()
            .filter(|row| row.owner == "alice")
            .collect::<Vec<_>>(),
        vec![&alice]
    );
    assert_eq!(
        data.plays.iter().filter(|row| row.owner == "bob").count(),
        HISTORY_LIMIT
    );
    assert_eq!(data.play_count("alice", &alice.track), 1);
    assert_eq!(
        data.play_count("bob", &alice.track),
        HISTORY_LIMIT as u32 + 40
    );
    let restored = from_json(&to_json(&data)).unwrap();
    assert_eq!(restored.plays, data.plays);
}

#[test]
fn another_accounts_client_scrobbles_never_evict_the_owners_recent_declarations() {
    let mut data = UserData::default();
    let alice = scrobble("alice", 1);
    data.record_scrobble(alice.clone()).unwrap();
    for at in 2..HISTORY_LIMIT as u64 + 42 {
        data.record_scrobble(scrobble("bob", at)).unwrap();
    }
    assert_eq!(
        data.scrobbles
            .iter()
            .filter(|row| row.owner == "alice")
            .collect::<Vec<_>>(),
        vec![&alice]
    );
    assert_eq!(
        data.scrobbles
            .iter()
            .filter(|row| row.owner == "bob")
            .count(),
        HISTORY_LIMIT
    );
    assert_eq!(data.play_count("alice", &alice.track), 1);
    assert_eq!(
        data.play_count("bob", &alice.track),
        HISTORY_LIMIT as u32 + 40
    );
    let restored = from_json(&to_json(&data)).unwrap();
    assert_eq!(restored.scrobbles, data.scrobbles);
}

#[test]
fn merging_one_accounts_history_preserves_other_owners_and_per_owner_retention() {
    let mut data = UserData::default();
    let alice = play("alice", 1);
    let declaration = scrobble("alice", 1);
    data.record_play(alice.clone());
    data.record_scrobble(declaration.clone()).unwrap();
    let mut incoming = UserData::default();
    for at in 2..HISTORY_LIMIT as u64 + 42 {
        incoming.record_play(play("bob", at));
        incoming.record_scrobble(scrobble("bob", at)).unwrap();
    }
    merge(&mut data, incoming);
    assert_eq!(
        data.plays
            .iter()
            .filter(|row| row.owner == "alice")
            .collect::<Vec<_>>(),
        vec![&alice]
    );
    assert_eq!(
        data.scrobbles
            .iter()
            .filter(|row| row.owner == "alice")
            .collect::<Vec<_>>(),
        vec![&declaration]
    );
    assert_eq!(
        data.plays.iter().filter(|row| row.owner == "bob").count(),
        HISTORY_LIMIT
    );
    assert_eq!(
        data.scrobbles
            .iter()
            .filter(|row| row.owner == "bob")
            .count(),
        HISTORY_LIMIT
    );
    let restored = from_json(&to_json(&data)).unwrap();
    assert_eq!(restored.plays, data.plays);
    assert_eq!(restored.scrobbles, data.scrobbles);
}

#[test]
fn embedded_personal_documents_refuse_the_same_byte_budget_as_disk_stores() {
    let mut document = to_json(&UserData::default());
    document.set(
        "future_field",
        crate::json::Json::Str("x".repeat(USER_MAX_BYTES)),
    );
    assert!(matches!(
        from_json(&document),
        Err(crate::store::StoreError::Invalid(
            "personal store byte limit exceeded"
        ))
    ));
    let mut envelope = crate::json::Json::obj();
    envelope.set(
        "format_version",
        crate::backup::BACKUP_FORMAT_VERSION.into(),
    );
    envelope.set(
        "catalog",
        crate::store::to_json(&library(&["/music/01.flac"])),
    );
    envelope.set("user", document);
    let backup = crate::backup::from_json(&envelope).unwrap();
    assert!(
        matches!(backup.user, crate::backup::Part::Unreadable(ref reason) if reason.contains("personal store byte limit exceeded"))
    );
    assert!(backup.catalog.held().is_some());
}

#[test]
fn scan_reconciliation_and_backup_roundtrip_preserve_both_owners_retained_journals() {
    let fixture = TemporaryUser::new();
    let catalog = library(&["/music/01.flac"]);
    let mut data = UserData::default();
    for at in 1..=HISTORY_LIMIT as u64 {
        data.record_play(play("alice", at));
        data.record_scrobble(scrobble("bob", at * 1000)).unwrap();
    }
    save(&data, &fixture.path()).unwrap();
    let mut loaded = load(&fixture.path()).unwrap().unwrap();
    reconcile(&mut loaded, &catalog);
    save(&loaded, &fixture.path()).unwrap();
    let reread = load(&fixture.path()).unwrap().unwrap();
    assert_eq!(reread.plays, data.plays);
    assert_eq!(reread.scrobbles, data.scrobbles);
    let backup = crate::backup::Backup {
        physical_photos: crate::backup::Part::Empty,
        integrity: Default::default(),
        made_at: 100,
        made_by: "test".into(),
        catalog: crate::backup::Part::Held(catalog),
        conclusions: crate::backup::Part::Empty,
        user: crate::backup::Part::Held(reread),
        sources: crate::backup::Part::Empty,
        accounts: crate::backup::Part::Empty,
        parental: crate::backup::Part::Empty,
    };
    let restored = crate::backup::from_json(&crate::backup::to_json(&backup)).unwrap();
    let user = restored.user.held().unwrap();
    assert_eq!(user.plays, data.plays);
    assert_eq!(user.scrobbles, data.scrobbles);
    assert_eq!(
        user.play_count("alice", &data.plays[0].track),
        HISTORY_LIMIT as u32
    );
    assert_eq!(
        user.play_count("bob", &data.plays[0].track),
        HISTORY_LIMIT as u32
    );
}

#[test]
fn oversized_owner_journals_are_refused_without_trimming_or_replacing_the_store() {
    let fixture = TemporaryUser::new();
    let mut original = UserData::default();
    original.record_play(play("alice", 1));
    save(&original, &fixture.path()).unwrap();
    let bytes = std::fs::read(fixture.path()).unwrap();
    for scrobbles in [false, true] {
        let mut oversized = original.clone();
        for at in 1..=HISTORY_LIMIT as u64 + 1 {
            if scrobbles {
                oversized.scrobbles.push(scrobble("bob", at));
            } else {
                oversized.plays.push(play("bob", at));
            }
        }
        assert!(from_json(&to_json(&oversized)).is_err());
        assert!(save(&oversized, &fixture.path()).is_err());
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        assert_eq!(
            load(&fixture.path()).unwrap().unwrap().plays,
            original.plays
        );
    }
}

#[test]
fn global_journal_capacity_refuses_publication_instead_of_evicting_another_owner() {
    let fixture = TemporaryUser::new();
    let mut data = UserData::default();
    for owner in 0..aede_accounts::MAX_ACCOUNTS {
        for at in 1..=HISTORY_LIMIT as u64 {
            data.plays.push(play(&format!("owner-{owner}"), at));
        }
    }
    assert_eq!(data.plays.len(), HISTORY_STORE_LIMIT);
    data.plays.sort_by_key(|event| event.at);
    save(&data, &fixture.path()).unwrap();
    let before = std::fs::read(fixture.path()).unwrap();
    let restored = load(&fixture.path()).unwrap().unwrap();
    assert_eq!(restored.plays, data.plays);
    data.record_play(play("extra-owner", 1));
    assert_eq!(data.plays.len(), HISTORY_STORE_LIMIT + 1);
    assert!(save(&data, &fixture.path()).is_err());
    assert!(from_json(&to_json(&data)).is_err());
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    // The second journal has the same independent global bound.
    data.plays.clear();
    for owner in 0..aede_accounts::MAX_ACCOUNTS {
        for at in 1..=HISTORY_LIMIT as u64 {
            data.scrobbles.push(scrobble(&format!("owner-{owner}"), at));
        }
    }
    assert!(history::validate(&data).is_ok());
    data.record_scrobble(scrobble("extra-owner", 1)).unwrap();
    assert!(history::validate(&data).is_err());
    assert!(save(&data, &fixture.path()).is_err());
    assert!(from_json(&to_json(&data)).is_err());
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
}

#[test]
fn oversized_user_input_and_output_are_refused_with_existing_bytes_intact() {
    use std::io::Write;
    let fixture = TemporaryUser::new();
    let mut data = UserData::default();
    data.record_play(play("alice", 1));
    save(&data, &fixture.path()).unwrap();
    let before = std::fs::read(fixture.path()).unwrap();
    data.entry(
        "bob",
        &EntityRef::new(EntityKind::Track, "/music/01.flac"),
        1,
    )
    .note = Some("x\n".repeat(USER_MAX_BYTES / 3 + 1));
    assert!(save(&data, &fixture.path()).is_err());
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    let mut file = std::fs::File::create(fixture.path()).unwrap();
    file.write_all(&before).unwrap();
    let padding = [b' '; 64 * 1024];
    let mut remaining = USER_MAX_BYTES - before.len();
    while remaining > 0 {
        let length = remaining.min(padding.len());
        file.write_all(&padding[..length]).unwrap();
        remaining -= length;
    }
    file.write_all("💿".as_bytes()).unwrap();
    drop(file);
    assert!(matches!(
        load(&fixture.path()),
        Err(crate::store::StoreError::Invalid(
            "personal store byte limit exceeded"
        ))
    ));
    assert_eq!(
        std::fs::metadata(fixture.path()).unwrap().len(),
        USER_MAX_BYTES as u64 + 4
    );
}

#[test]
fn confirmed_completion_survives_retention_and_roundtrip_without_crossing_owners() {
    let mut data = UserData::default();
    let first = play("alice", 1);
    data.record_play(first.clone());
    for at in 2..HISTORY_LIMIT as u64 + 3 {
        let mut next = play("alice", at);
        next.track = EntityRef::new(EntityKind::Track, format!("/music/{at}.flac"));
        next.completed = false;
        data.record_play(next);
    }
    assert!(!data.plays.iter().any(|p| p.track == first.track));
    let restored = from_json(&to_json(&data)).unwrap();
    let count = restored
        .counts
        .iter()
        .find(|p| p.owner == "alice" && p.track == first.track)
        .unwrap();
    assert_eq!(count.completed_count, 1);
    assert!(!restored.counts.iter().any(|p| p.owner == "bob"));
}

#[test]
fn legacy_completed_visits_seed_counters_but_partial_visits_and_scrobbles_do_not() {
    let mut data = UserData::default();
    data.record_play(play("alice", 1));
    data.record_scrobble(scrobble("bob", 1)).unwrap();
    let mut legacy = to_json(&data);
    if let crate::json::Json::Obj(root) = &mut legacy
        && let Some(crate::json::Json::Arr(rows)) = root.get_mut("counts")
    {
        for row in rows {
            if let crate::json::Json::Obj(fields) = row {
                fields.remove("completed_count");
            }
        }
    }
    let restored = from_json(&legacy).unwrap();
    assert_eq!(
        restored
            .counts
            .iter()
            .find(|p| p.owner == "alice")
            .unwrap()
            .completed_count,
        1
    );
    assert_eq!(
        restored
            .counts
            .iter()
            .find(|p| p.owner == "bob")
            .unwrap()
            .completed_count,
        0
    );
}

#[test]
fn importing_a_positioned_visit_does_not_change_a_separate_legacy_occurrence() {
    let legacy = play("alice", 100);
    let positioned = |position_ms| Play {
        position_ms: Some(position_ms),
        ..legacy.clone()
    };
    let document = |plays: Vec<Play>| {
        let mut data = UserData::default();
        for play in plays {
            data.record_play(play);
        }
        from_json(&to_json(&data)).unwrap()
    };
    let mut held = document(vec![legacy.clone(), positioned(10_000)]);
    let before = held.plays.clone();
    let incoming = document(vec![positioned(10_000)]);
    assert_eq!(merge(&mut held, incoming).plays, 0);
    assert_eq!(held.plays, before);
    assert_eq!(held.play_count("alice", &legacy.track), 2);

    let mut held = document(vec![positioned(10_000)]);
    let incoming = document(vec![positioned(20_000), positioned(10_000)]);
    assert_eq!(merge(&mut held, incoming.clone()).plays, 1);
    assert_eq!(held.plays, [positioned(10_000), positioned(20_000)]);
    assert_eq!(merge(&mut held, incoming).plays, 0);
    assert_eq!(held.plays, [positioned(10_000), positioned(20_000)]);
}

#[test]
fn importing_two_distinct_known_positions_preserves_both_visits() {
    let rows = |position_ms| {
        let mut data = UserData::default();
        data.record_play(Play {
            position_ms: Some(position_ms),
            ..play("alice", 100)
        });
        from_json(&to_json(&data)).unwrap()
    };
    for (first, second) in [(10_000, 20_000), (20_000, 10_000)] {
        let mut held = rows(first);
        let incoming = rows(second);
        assert_eq!(merge(&mut held, incoming.clone()).plays, 1);
        assert_eq!(merge(&mut held, incoming).plays, 0);
        assert_eq!(
            held.plays.iter().map(|p| p.position_ms).collect::<Vec<_>>(),
            [Some(first), Some(second)]
        );
    }
}

#[test]
fn consumed_positions_round_trip_and_enrich_a_legacy_visit_without_counting_twice() {
    let mut old = UserData::default();
    let visit = play("alice", 100);
    old.record_play(visit.clone());
    let mut positioned = visit;
    positioned.position_ms = Some(90100);
    let mut incoming = UserData::default();
    incoming.record_play(positioned);
    let incoming = from_json(&to_json(&incoming)).unwrap();
    assert_eq!(incoming.plays[0].position_ms, Some(90100));
    merge(&mut old, incoming);
    assert_eq!(old.plays.len(), 1);
    assert_eq!(old.plays[0].position_ms, Some(90100));
    assert_eq!(old.counts[0].count, 1);
}

#[test]
fn personal_history_refuses_unreadable_or_nontrack_references() {
    use crate::json::Json;
    let fixture = TemporaryUser::new();
    for version in 1..=USER_FORMAT_VERSION {
        for table in ["plays", "counts"] {
            for bad in [
                None,
                Some("null"),
                Some("3"),
                Some("\"typo\""),
                Some("\"track:\""),
                Some("\"artist:someone\""),
            ] {
                let mut row = Json::obj();
                if let Some(bad) = bad {
                    row.set("track", crate::json::parse(bad).unwrap());
                }
                let mut document = Json::obj();
                document.set("format_version", version.into());
                document.set(table, Json::Arr(vec![row]));
                let original = document.to_string_pretty();
                std::fs::write(fixture.path(), &original).unwrap();
                assert!(from_json(&document).is_err(), "v{version} {table}: {bad:?}");
                assert!(load(&fixture.path()).is_err());
                assert_eq!(std::fs::read_to_string(fixture.path()).unwrap(), original);
            }
        }
    }
    let track = EntityRef::new(EntityKind::Track, "/missing/not-yet-scanned.flac");
    let mut held = UserData::default();
    held.record_play(Play {
        track: track.clone(),
        ..play("alice", 100)
    });
    let restored = from_json(&to_json(&held)).unwrap();
    assert_eq!(restored.plays, held.plays);
    assert_eq!(restored.play_count("alice", &track), 1);
}

#[test]
fn m0_audit_malformed_history_scalars_refuse_lossy_rewriting() {
    use crate::json::Json;
    let mut failures = Vec::new();
    let unsigned = [
        "-1",
        "1.5",
        "18446744073709551616",
        "\"10\"",
        "true",
        "[]",
        "{}",
    ];
    let counter = ["-1", "1.5", "4294967296", "\"2\"", "true", "[]", "{}"];
    let flag = ["0", "1", "\"true\"", "[]", "{}"];
    for version in 1..=USER_FORMAT_VERSION {
        for (table, field, invalid_values) in [
            ("plays", "at", unsigned.as_slice()),
            ("plays", "ms_played", unsigned.as_slice()),
            ("plays", "completed", flag.as_slice()),
            ("counts", "count", counter.as_slice()),
            ("counts", "last_played", unsigned.as_slice()),
        ] {
            for invalid in invalid_values {
                let fixture = TemporaryUser::new();
                let mut row = crate::json::parse(if table == "plays" {
                    r#"{"track":"track:/music/01.flac","at":10,"ms_played":1000,"completed":false}"#
                } else {
                    r#"{"track":"track:/music/01.flac","count":2,"completed_count":0,"last_played":10}"#
                }).unwrap();
                row.set(field, crate::json::parse(invalid).unwrap());
                let mut document = Json::obj();
                document.set("format_version", version.into());
                document.set(table, Json::Arr(vec![row]));
                let bytes = document.to_string_pretty();
                std::fs::write(fixture.path(), &bytes).unwrap();
                let result = load(&fixture.path())
                    .and_then(|loaded| save(&loaded.unwrap(), &fixture.path()));
                if result.is_ok() || std::fs::read(fixture.path()).unwrap() != bytes.as_bytes() {
                    failures.push(format!(
                        "v{version} {table}.{field}={invalid}: lossy rewrite accepted"
                    ));
                }
            }
        }
        // Missing and null old fields still mean their historical zero/false
        // defaults, including completed-count recovery from a native visit.
        for nulls in [false, true] {
            let mut visit = crate::json::parse(r#"{"track":"track:/music/01.flac"}"#).unwrap();
            let mut total = visit.clone();
            if nulls {
                for field in ["at", "ms_played", "completed"] {
                    visit.set(field, Json::Null);
                }
                for field in ["count", "last_played"] {
                    total.set(field, Json::Null);
                }
            }
            let mut document = Json::obj();
            document.set("format_version", version.into());
            document.set("plays", Json::Arr(vec![visit]));
            document.set("counts", Json::Arr(vec![total]));
            let loaded = from_json(&document).unwrap();
            assert_eq!(loaded.plays[0].at, 0);
            assert_eq!(loaded.plays[0].ms_played, 0);
            assert!(!loaded.plays[0].completed);
            assert_eq!(loaded.counts[0].count, 0);
            assert_eq!(loaded.counts[0].last_played, 0);
            assert_eq!(loaded.counts[0].completed_count, 0);
            assert_eq!(
                to_json(&from_json(&to_json(&loaded)).unwrap()),
                to_json(&loaded)
            );
        }
        let mut document = crate::json::parse(r#"{"format_version":1,"plays":[{"track":"track:/music/01.flac","at":4294967296,"ms_played":4294967296,"completed":true}],"counts":[{"track":"track:/music/01.flac","count":4294967295,"last_played":4294967296}]}"#).unwrap();
        document.set("format_version", version.into());
        let loaded = from_json(&document).unwrap();
        assert_eq!(loaded.plays[0].at, 4_294_967_296);
        assert_eq!(loaded.plays[0].ms_played, 4_294_967_296);
        assert!(loaded.plays[0].completed);
        assert_eq!(loaded.counts[0].count, u32::MAX);
        assert_eq!(loaded.counts[0].last_played, 4_294_967_296);
        assert_eq!(loaded.counts[0].completed_count, 1);
        assert_eq!(
            to_json(&from_json(&to_json(&loaded)).unwrap()),
            to_json(&loaded)
        );
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}
