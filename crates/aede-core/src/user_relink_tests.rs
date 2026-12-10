use super::*;

#[test]
fn imports_keep_distinct_snapshots_with_colliding_origin_sequences() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let make = |note: &str| {
        let mut data = UserData::default();
        data.entry(LOCAL_USER, &from, 1).note = Some(note.into());
        data.relink(LOCAL_USER, &from, &to, &catalog, 2).unwrap();
        data
    };
    let mut local = make("from the first store");
    let incoming = make("from the second store");
    merge(&mut local, incoming.clone());
    assert_eq!(local.relinks.len(), 2);
    let before = to_json(&local);
    merge(&mut local, incoming);
    assert_eq!(to_json(&local), before);
}

#[test]
fn imported_undo_evidence_updates_a_known_relink_without_replaying_it() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut local = UserData::default();
    local.entry(LOCAL_USER, &from, 1).note = Some("Keep this note".into());
    let id = local.relink(LOCAL_USER, &from, &to, &catalog, 2).unwrap();
    let active = UserData {
        relinks: local.relinks.clone(),
        ..Default::default()
    };
    let mut remote = local.clone();
    remote.undo_relink(LOCAL_USER, id, 3).unwrap();
    let undone = UserData {
        relinks: remote.relinks,
        ..Default::default()
    };

    merge(&mut local, undone.clone());
    assert_eq!(local.relinks.len(), 1);
    assert_eq!(local.relinks[0].id, id);
    assert_eq!(local.relinks[0].undone_at, Some(3));
    assert!(local.find(LOCAL_USER, &from).is_none());
    assert_eq!(
        local.find(LOCAL_USER, &to).unwrap().note.as_deref(),
        Some("Keep this note")
    );
    let before = to_json(&local);
    merge(&mut local, undone);
    merge(&mut local, active);
    assert_eq!(to_json(&local), before);
}

#[test]
fn duplicate_local_relink_ids_are_refused_before_save_or_load() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut valid = UserData::default();
    for owner in [LOCAL_USER, "other"] {
        valid.entry(owner, &from, 1).note = Some(owner.into());
        valid.relink(owner, &from, &to, &catalog, 2).unwrap();
    }
    let fixture = super::super::test_support::TemporaryUser::new();
    let path = fixture.path();
    save(&valid, &path).unwrap();
    let known_good = std::fs::read(&path).unwrap();
    let restored = load(&path).unwrap().unwrap();
    assert_eq!(restored.relinks.len(), 2);

    for duplicate_across_owners in [true, false] {
        let mut damaged = valid.clone();
        if duplicate_across_owners {
            damaged.relinks[1].id = damaged.relinks[0].id;
        } else {
            damaged.relinks.push(damaged.relinks[0].clone());
        }
        assert!(save(&damaged, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), known_good);
        let bytes = to_json(&damaged).to_string_pretty();
        std::fs::write(&path, &bytes).unwrap();
        assert!(load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes.as_bytes());
        std::fs::write(&path, &known_good).unwrap();
    }
}

#[test]
fn manual_relink_moves_one_owners_data_and_round_trips_undo() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut data = UserData::default();
    for owner in [LOCAL_USER, "other"] {
        data.entry(owner, &from, 1).note = Some(owner.into());
    }
    data.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track: from.clone(),
        at: 1,
        ms_played: 100,
        completed: true,
    });
    let id = data.relink(LOCAL_USER, &from, &to, &catalog, 2).unwrap();
    assert!(data.find(LOCAL_USER, &from).is_none());
    assert_eq!(
        data.find("other", &from).unwrap().note.as_deref(),
        Some("other")
    );
    let mut restored = from_json(&to_json(&data)).unwrap();
    restored.undo_relink(LOCAL_USER, id, 3).unwrap();
    assert_eq!(
        restored.find(LOCAL_USER, &from).unwrap().note.as_deref(),
        Some(LOCAL_USER)
    );
    assert_eq!(restored.plays[0].track, from);
    assert_eq!(restored.counts[0].count, 1);
    assert_eq!(restored.relinks[0].undone_at, Some(3));
    reconcile(&mut restored, &catalog);
    assert!(
        restored.find(LOCAL_USER, &from).is_some(),
        "undo survives a later read"
    );
}

#[test]
fn previews_do_not_change_data_and_undo_refuses_new_listens_or_source_records() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &from, 1).note = Some("original".into());
    reconcile(
        &mut data,
        &super::super::test_support::library(&["/old/a.flac"]),
    );
    let before = to_json(&data);
    assert_eq!(
        data.preview_relink(LOCAL_USER, &from, &to, &catalog)
            .unwrap()
            .annotations,
        1
    );
    assert_eq!(to_json(&data), before);
    let id = data.relink(LOCAL_USER, &from, &to, &catalog, 2).unwrap();
    let before = to_json(&data);
    assert!(data.preview_undo_relink(LOCAL_USER, id).is_ok());
    assert_eq!(to_json(&data), before);
    data.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track: to.clone(),
        at: 3,
        ms_played: 100,
        completed: true,
    });
    let before = to_json(&data);
    assert!(data.undo_relink(LOCAL_USER, id, 4).is_err());
    assert_eq!(to_json(&data), before);
    data.plays.clear();
    data.counts.clear();
    data.entry(LOCAL_USER, &from, 3).loved = true;
    let before = to_json(&data);
    assert!(data.undo_relink(LOCAL_USER, id, 4).is_err());
    assert_eq!(to_json(&data), before);
}

#[test]
fn importing_relink_history_never_replays_it_and_is_idempotent() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut original = UserData::default();
    original.entry(LOCAL_USER, &from, 1).note = Some("keep me".into());
    original
        .relink(LOCAL_USER, &from, &to, &catalog, 2)
        .unwrap();
    let history = UserData {
        relinks: original.relinks.clone(),
        ..Default::default()
    };
    let mut target = UserData::default();
    target.entry(LOCAL_USER, &from, 3).note = Some("local".into());
    merge(&mut target, history.clone());
    assert_eq!(
        target.find(LOCAL_USER, &from).unwrap().note.as_deref(),
        Some("local")
    );
    assert!(target.find(LOCAL_USER, &to).is_none());
    let before = to_json(&target);
    merge(&mut target, history);
    assert_eq!(to_json(&target), before);
    assert!(target.preview_undo_relink(LOCAL_USER, 1).is_err());
}

#[test]
fn relation_endpoints_and_notes_follow_a_manual_relink_and_undo() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let edge = crate::graph::RelationRef {
        source: from.clone(),
        kind: "credit:producer".into(),
        target: EntityRef::new(EntityKind::Artist, "deicide"),
        provenance: "tags".into(),
        source_id: None,
    };
    let mut data = UserData::default();
    data.relation_entry(LOCAL_USER, &edge, 1).note = Some("keep the credit note".into());
    assert_eq!(
        data.preview_relink(LOCAL_USER, &from, &to, &catalog)
            .unwrap()
            .relations,
        1
    );
    let id = data.relink(LOCAL_USER, &from, &to, &catalog, 2).unwrap();
    assert_eq!(data.relation_annotations[0].relation.source, to);
    assert_eq!(
        data.relation_annotations[0].note.as_deref(),
        Some("keep the credit note")
    );
    data.undo_relink(LOCAL_USER, id, 3).unwrap();
    assert_eq!(data.relation_annotations[0].relation, edge);
}

#[test]
fn relink_refuses_destination_aliases_and_different_entity_kinds() {
    let catalog = super::super::test_support::library(&["/m/Legion/Disc 2/02.flac"]);
    let source = EntityRef::new(EntityKind::Release, "deicide|legion|/old/Legion");
    let alias = EntityRef::new(EntityKind::Release, "deicide|legion|/m/Legion/Disc 1");
    let canonical = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &source, 1).note = Some("old edition".into());
    data.entry(LOCAL_USER, &alias, 1).note = Some("current edition".into());
    let before = to_json(&data);
    assert!(
        data.relink(LOCAL_USER, &source, &canonical, &catalog, 2)
            .is_err()
    );
    assert!(
        data.preview_relink(
            LOCAL_USER,
            &source,
            &EntityRef::of(&catalog, EntityKind::Track, 0).unwrap(),
            &catalog
        )
        .is_err()
    );
    assert_eq!(to_json(&data), before);
}

#[test]
fn separate_same_second_relinks_survive_import_and_local_id_collisions() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut incoming = UserData::default();
    incoming.entry(LOCAL_USER, &from, 1).note = Some("keep me".into());
    let first = incoming
        .relink(LOCAL_USER, &from, &to, &catalog, 2)
        .unwrap();
    incoming.undo_relink(LOCAL_USER, first, 2).unwrap();
    incoming
        .relink(LOCAL_USER, &from, &to, &catalog, 2)
        .unwrap();
    let mut target = UserData::default();
    let other = EntityRef::new(EntityKind::Track, "/old/other.flac");
    target.entry(LOCAL_USER, &other, 1).note = Some("another decision".into());
    target.relink(LOCAL_USER, &other, &to, &catalog, 3).unwrap();
    merge(&mut target, incoming.clone());
    assert_eq!(target.relinks.len(), 3);
    assert_eq!(
        target
            .relinks
            .iter()
            .map(|event| event.id)
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
    let before = to_json(&target);
    merge(&mut target, incoming);
    assert_eq!(to_json(&target), before);
}

#[test]
fn manual_relink_and_undo_refuse_conflicts_without_changing_data() {
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &from, 1).note = Some("original".into());
    data.entry(LOCAL_USER, &to, 1).loved = true;
    let before = to_json(&data).to_string_pretty();
    assert!(data.relink(LOCAL_USER, &from, &to, &catalog, 2).is_err());
    assert_eq!(to_json(&data).to_string_pretty(), before);
    data.annotations.retain(|row| row.target != to);
    let id = data.relink(LOCAL_USER, &from, &to, &catalog, 2).unwrap();
    data.entry(LOCAL_USER, &to, 3).note = Some("new writing".into());
    let before = to_json(&data).to_string_pretty();
    assert!(data.undo_relink("other", id, 4).is_err());
    assert!(data.undo_relink(LOCAL_USER, id, 4).is_err());
    assert_eq!(to_json(&data).to_string_pretty(), before);
    assert!(data.relink(LOCAL_USER, &to, &from, &catalog, 5).is_err());
}

#[test]
fn preview_revision_binds_affected_owner_data_without_unrelated_churn() {
    let from = EntityRef::new(EntityKind::Track, "old");
    let to = EntityRef::new(EntityKind::Track, "new");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &from, 1).note = Some("Original note".into());
    let first = data.reattachment_revision(LOCAL_USER, &from, &to);
    data.entry("other", &from, 2).note = Some("Private note".into());
    data.entry(
        LOCAL_USER,
        &EntityRef::new(EntityKind::Track, "unrelated"),
        2,
    )
    .note = Some("Elsewhere".into());
    assert_eq!(first, data.reattachment_revision(LOCAL_USER, &from, &to));
    data.entry(LOCAL_USER, &from, 3).note = Some("Changed note".into());
    assert_ne!(first, data.reattachment_revision(LOCAL_USER, &from, &to));
    let next = data.reattachment_revision(LOCAL_USER, &from, &to);
    data.entry(LOCAL_USER, &to, 4).rating = Some(5);
    assert_ne!(next, data.reattachment_revision(LOCAL_USER, &from, &to));
}

#[test]
fn m0_audit_personal_budget_never_discards_a_valid_legacy_undo_snapshot() {
    fn legacy_snapshot(note_length: usize) -> Json {
        let annotations = (0..16)
            .map(|index| {
                let mut row = Json::obj();
                row.set("target", "track:/old/legacy.flac".into());
                row.set(
                    "note",
                    if index == 0 {
                        "x".repeat(note_length)
                    } else {
                        format!("Retained duplicate {index}\r\n\r\n")
                    }
                    .into(),
                );
                row
            })
            .collect();
        let mut before = Json::obj();
        before.set("format_version", 1u32.into());
        before.set("annotations", Json::Arr(annotations));
        before
    }
    fn document(note_length: usize) -> Json {
        let mut event = Json::obj();
        event.set("id", 1u64.into());
        event.set("owner", LOCAL_USER.into());
        event.set("from", "track:/old/legacy.flac".into());
        event.set("to", "track:/new/legacy.flac".into());
        event.set("at", 1u64.into());
        event.set("undone_at", 2u64.into());
        event.set("before", legacy_snapshot(note_length));
        let mut root = Json::obj();
        root.set("format_version", 1u32.into());
        root.set("relinks", Json::Arr(vec![event]));
        root
    }

    // Count the entire incoming root, not just its embedded snapshot. The
    // defaults added to sixteen admitted legacy rows exceed this wrapper's
    // overhead, so normalization must refuse rather than drop the journal.
    let overhead = document(0).to_string_pretty().len();
    let large = document(USER_MAX_BYTES - overhead);
    assert!(large.check_pretty_size(USER_MAX_BYTES).is_ok());
    assert!(large.check_pretty_size(USER_MAX_BYTES - 1).is_err());
    let refusal = match from_json(&large) {
        Err(crate::store::StoreError::Invalid("personal store byte limit exceeded")) => None,
        Err(error) => Some(format!("unexpected refusal: {error}")),
        Ok(data) => Some(format!(
            "an exact-budget document was admitted with {} relinks; an oversized normalized snapshot must refuse the whole personal document",
            data.relinks.len()
        )),
    };
    drop(large);

    // The same legacy shape below the byte limit remains recoverable,
    // including first-record duplicates and every original newline.
    let small = document(4096);
    let expected_before = from_json(&legacy_snapshot(4096)).unwrap();
    let recovered = from_json(&small).unwrap();
    assert_eq!(recovered.relinks.len(), 1);
    let event = &recovered.relinks[0];
    assert_eq!(event.id, 1);
    assert_eq!(event.owner, LOCAL_USER);
    assert_eq!(event.from.to_token(), "track:/old/legacy.flac");
    assert_eq!(event.to.to_token(), "track:/new/legacy.flac");
    assert_eq!(event.at, 1);
    assert_eq!(event.undone_at, Some(2));
    assert_eq!(event.before.annotations.len(), 16);
    assert_eq!(event.before.annotations, expected_before.annotations);
    for (index, row) in event.before.annotations.iter().enumerate() {
        assert_eq!(row.owner, LOCAL_USER);
        assert_eq!(row.target, event.from);
        assert_eq!(row.created_at, 0);
        assert_eq!(row.updated_at, 0);
        let expected = if index == 0 {
            "x".repeat(4096)
        } else {
            format!("Retained duplicate {index}\r\n\r\n")
        };
        assert_eq!(row.note.as_deref(), Some(expected.as_str()));
    }
    let normalized = to_json(&recovered);
    let restored = from_json(&normalized).unwrap();
    assert_eq!(to_json(&restored), normalized);
    assert!(refusal.is_none(), "{}", refusal.unwrap_or_default());
}

#[test]
fn m0_audit_invalid_undo_snapshots_refuse_the_store_instead_of_disappearing() {
    use super::super::test_support::TemporaryUser;
    let catalog = super::super::test_support::library(&["/new/a.flac"]);
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/a.flac");
    let mut original = UserData::default();
    original.entry(LOCAL_USER, &from, 1).note = Some("Recoverable note".into());
    let id = original
        .relink(LOCAL_USER, &from, &to, &catalog, 2)
        .unwrap();
    let mut failures = Vec::new();
    for version in 1..=USER_FORMAT_VERSION {
        for case in [
            "note",
            "tags",
            "version",
            "before-null",
            "nested-relinks",
            "owner",
            "origin-type",
            "origin-negative",
            "undo-type",
            "undo-negative",
            "undo-fraction",
        ] {
            let fixture = TemporaryUser::new();
            let mut document = to_json(&original);
            document.set("format_version", version.into());
            let mut rows = document.get("relinks").unwrap().as_arr().unwrap().to_vec();
            let row = &mut rows[0];
            let mut before = row.get("before").unwrap().clone();
            match case {
                "note" | "tags" => {
                    let mut annotations = before
                        .get("annotations")
                        .unwrap()
                        .as_arr()
                        .unwrap()
                        .to_vec();
                    annotations[0].set(case, Json::Bool(true));
                    before.set("annotations", Json::Arr(annotations));
                    row.set("before", before);
                }
                "version" => {
                    before.set("format_version", (USER_FORMAT_VERSION + 1).into());
                    row.set("before", before);
                }
                "before-null" => row.set("before", Json::Null),
                "nested-relinks" => {
                    before.set("relinks", Json::Arr(vec![Json::obj()]));
                    row.set("before", before);
                }
                "owner" => row.set("owner", Json::Null),
                "origin-type" => row.set("origin_id", "bad identity".into()),
                "origin-negative" => row.set("origin_id", Json::Num(-1.0)),
                "undo-type" => row.set("undone_at", Json::Bool(true)),
                "undo-negative" => row.set("undone_at", Json::Num(-1.0)),
                "undo-fraction" => row.set("undone_at", Json::Num(1.5)),
                _ => unreachable!(),
            }
            document.set("relinks", Json::Arr(rows));
            let bytes = document.to_string_pretty();
            std::fs::write(fixture.path(), &bytes).unwrap();
            let result =
                load(&fixture.path()).and_then(|loaded| save(&loaded.unwrap(), &fixture.path()));
            if result.is_ok() || std::fs::read(fixture.path()).unwrap() != bytes.as_bytes() {
                failures.push(format!(
                    "v{version} {case}: damaged undo evidence was rewritten"
                ));
            }
        }
        for origin in [None, Some(Json::Null), Some(0u64.into())] {
            let mut document = to_json(&original);
            document.set("format_version", version.into());
            let mut rows = document.get("relinks").unwrap().as_arr().unwrap().to_vec();
            if let Some(value) = origin {
                rows[0].set("origin_id", value);
            } else if let Json::Obj(fields) = &mut rows[0] {
                fields.remove("origin_id");
            }
            rows[0].set("undone_at", 0u64.into());
            document.set("relinks", Json::Arr(rows));
            let loaded = from_json(&document).unwrap();
            assert_eq!(loaded.relinks[0].origin_id, id);
            assert_eq!(loaded.relinks[0].undone_at, Some(0));
            assert_eq!(loaded.annotations, original.annotations);
        }
        for undone in [false, true] {
            let mut expected = original.clone();
            if undone {
                expected.undo_relink(LOCAL_USER, id, 3).unwrap();
            }
            let mut document = to_json(&expected);
            document.set("format_version", version.into());
            let mut loaded = from_json(&document).unwrap();
            assert_eq!(
                to_json(&loaded).get("relinks"),
                to_json(&expected).get("relinks")
            );
            assert_eq!(loaded.annotations, expected.annotations);
            assert_eq!(
                to_json(&from_json(&to_json(&loaded)).unwrap()),
                to_json(&loaded)
            );
            if !undone {
                loaded.undo_relink(LOCAL_USER, id, 3).unwrap();
                assert_eq!(
                    loaded.find(LOCAL_USER, &from).unwrap().note.as_deref(),
                    Some("Recoverable note")
                );
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}
