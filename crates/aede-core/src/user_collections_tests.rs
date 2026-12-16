use super::*;
use crate::user::test_support::TemporaryUser;

#[test]
fn malformed_collection_dates_refuse_lossy_load_and_save_across_personal_versions() {
    let mut failures = Vec::new();
    for version in 1..=USER_FORMAT_VERSION {
        for field in ["created_at", "updated_at"] {
            for value in [
                "-1",
                "1.5",
                "18446744073709551616",
                "\"later\"",
                "false",
                "[]",
                "{}",
            ] {
                let file = TemporaryUser::new();
                let mut row = crate::user::test_support::owner_scoped_rows()[4].1.clone();
                row.set(field, crate::json::parse(value).unwrap());
                let mut document = Json::obj();
                document.set("format_version", version.into());
                document.set("collections", Json::Arr(vec![row]));
                let bytes = document.to_string_pretty();
                std::fs::write(file.path(), &bytes).unwrap();
                let result = load(&file.path()).and_then(|data| save(&data.unwrap(), &file.path()));
                if result.is_ok() || std::fs::read(file.path()).unwrap() != bytes.as_bytes() {
                    failures.push(format!(
                        "v{version} {field}={value}: collection date was accepted or rewritten"
                    ));
                }
            }
            for value in [
                None,
                Some(Json::Null),
                Some(0u64.into()),
                Some(20u64.into()),
            ] {
                let file = TemporaryUser::new();
                let mut row = crate::user::test_support::owner_scoped_rows()[4].1.clone();
                if let Some(value) = &value {
                    row.set(field, value.clone());
                }
                if version <= 2
                    && let Json::Obj(fields) = &mut row
                {
                    fields.remove("id");
                }
                let mut document = Json::obj();
                document.set("format_version", version.into());
                document.set("collections", Json::Arr(vec![row]));
                std::fs::write(file.path(), document.to_string_pretty()).unwrap();
                let data = load(&file.path()).unwrap().unwrap();
                let expected = value.as_ref().and_then(Json::as_u64).unwrap_or(0);
                let collection = &data.collections[0];
                assert_eq!(
                    if field == "created_at" {
                        collection.created_at
                    } else {
                        collection.updated_at
                    },
                    expected
                );
                save(&data, &file.path()).unwrap();
                assert_eq!(
                    load(&file.path()).unwrap().unwrap().collections,
                    data.collections
                );
            }
        }
    }
    assert!(
        failures.is_empty(),
        "malformed collection dates lost: {failures:#?}"
    );
}

#[test]
fn legacy_identity_is_repeatable_without_writes_then_persisted_across_rename() {
    for version in [1, 2] {
        let file = TemporaryUser::new();
        let original = format!(
            r#"{{"format_version":{version},"collections":[{{"name":"Jazz","query":"genre:Jazz","created_at":10}}]}}"#
        );
        std::fs::write(file.path(), &original).unwrap();
        let mut data = load(&file.path()).unwrap().unwrap();
        let id = data.collections[0].id.clone();
        assert!(valid_collection_id(&id));
        assert_eq!(load(&file.path()).unwrap().unwrap().collections[0].id, id);
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), original);
        data.collections[0].name = "Renamed".into();
        save(&data, &file.path()).unwrap();
        assert_eq!(
            load(&file.path())
                .unwrap()
                .unwrap()
                .collection_by_id(LOCAL_USER, &id)
                .unwrap()
                .name,
            "Renamed"
        );
        assert_eq!(
            to_json(&data).field_u32("format_version"),
            Some(crate::user::USER_FORMAT_VERSION)
        );
    }
}

#[test]
fn symbol_only_collection_names_keep_separate_definitions_on_save_import_and_removal() {
    let mut held = UserData::default();
    for (owner, name, expression) in [
        (LOCAL_USER, "?", "genre:Jazz"),
        (LOCAL_USER, "!", "genre:Rock"),
        (LOCAL_USER, "Café", "loved"),
        ("other", "?", "played:0"),
    ] {
        assert!(!held.save_collection(owner, name, expression, 1).unwrap());
    }
    assert!(
        held.save_collection(LOCAL_USER, "cafe", "played:1", 2)
            .unwrap()
    );
    let question_id = held.collection(LOCAL_USER, "?").unwrap().id.clone();
    let mut held = from_json(&to_json(&held)).unwrap();
    let mut incoming = UserData::default();
    incoming
        .save_collection(LOCAL_USER, " ? ", "genre:Blues", 3)
        .unwrap();
    incoming
        .save_collection(LOCAL_USER, "??", "genre:Metal", 3)
        .unwrap();
    crate::user::merge(&mut held, from_json(&to_json(&incoming)).unwrap());

    let question = held.collection(LOCAL_USER, "?").unwrap();
    assert_eq!(question.id, question_id);
    assert_eq!(question.expression, "genre:Blues");
    assert_eq!(
        held.collection(LOCAL_USER, "!").unwrap().expression,
        "genre:Rock"
    );
    assert_eq!(
        held.collection(LOCAL_USER, "??").unwrap().expression,
        "genre:Metal"
    );
    assert_eq!(
        held.collection(LOCAL_USER, "CAFÉ").unwrap().expression,
        "played:1"
    );
    assert!(held.forget_collection(LOCAL_USER, " ? "));
    assert!(held.collection(LOCAL_USER, "?").is_none());
    assert!(held.collection(LOCAL_USER, "!").is_some());
    assert!(held.collection(LOCAL_USER, "??").is_some());
    assert_eq!(
        held.collection("other", "?").unwrap().expression,
        "played:0"
    );
}

#[test]
fn replacements_keep_identity_but_delete_and_recreate_does_not_rebind() {
    let mut data = UserData::default();
    data.save_collection(LOCAL_USER, "Jazz", "genre:Jazz", 10)
        .unwrap();
    let id = data.collections[0].id.clone();
    data.save_collection(LOCAL_USER, "jazz", "loved", 20)
        .unwrap();
    assert_eq!(data.collections[0].id, id);
    assert!(data.collection_by_id("someone-else", &id).is_none());
    assert!(data.forget_collection(LOCAL_USER, "Jazz"));
    data.save_collection(LOCAL_USER, "Jazz", "loved", 10)
        .unwrap();
    assert_ne!(data.collections[0].id, id);
    assert!(data.collection_by_id(LOCAL_USER, &id).is_none());
}

#[test]
fn an_older_collection_backup_cannot_reverse_an_edit_after_clock_rollback() {
    let file = TemporaryUser::new();
    let mut data = UserData::default();
    data.save_collection(LOCAL_USER, "Road", "title:Old", 10)
        .unwrap();
    let mut backup = data.clone();
    backup.collections[0].updated_at = 15;
    data.save_collection(LOCAL_USER, "Road", "title:First", 20)
        .unwrap();
    data.save_collection(LOCAL_USER, "Road", "title:Latest", 12)
        .unwrap();

    save(&data, &file.path()).unwrap();
    let mut current = load(&file.path()).unwrap().unwrap();
    let report = crate::user::merge(&mut current, backup);
    assert_eq!(report.kept, 1);
    let held = current.collection(LOCAL_USER, "Road").unwrap();
    assert_eq!(held.expression, "title:Latest");
    assert_eq!((held.created_at, held.updated_at), (10, 20));
}

#[test]
fn malformed_and_duplicate_identities_preserve_the_original_document() {
    for id in ["null", "42", "\"\"", "\"collection-wrong\""] {
        let file = TemporaryUser::new();
        let text = format!(
            r#"{{"format_version":2,"collections":[{{"id":{id},"name":"Jazz","query":"loved"}}]}}"#
        );
        std::fs::write(file.path(), &text).unwrap();
        assert!(load(&file.path()).is_err());
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), text);
    }
    let mut data = UserData::default();
    data.save_collection(LOCAL_USER, "Jazz", "loved", 1)
        .unwrap();
    let mut duplicate = data.collections[0].clone();
    duplicate.name = "Other".into();
    data.collections.push(duplicate);
    assert!(from_json(&to_json(&data)).is_err());
    let file = TemporaryUser::new();
    std::fs::write(file.path(), "original").unwrap();
    assert!(save(&data, &file.path()).is_err());
    assert_eq!(std::fs::read_to_string(file.path()).unwrap(), "original");
}

#[test]
fn merging_renamed_backups_keeps_identity_and_refuses_conflicting_names() {
    let mut data = UserData::default();
    data.save_collection(LOCAL_USER, "Jazz", "loved", 1)
        .unwrap();
    let mut incoming = data.clone();
    incoming.collections[0].name = "New".into();
    incoming.collections[0].updated_at = 2;
    crate::user::merge(&mut data, incoming.clone());
    assert_eq!(data.collections, incoming.collections);
    data.save_collection(LOCAL_USER, "Taken", "loved", 3)
        .unwrap();
    incoming.collections[0].name = "Taken".into();
    incoming.collections[0].updated_at = 4;
    let before = data.clone();
    assert_eq!(crate::user::merge(&mut data, incoming).kept, 1);
    assert_eq!(data.collections, before.collections);
}

#[test]
fn importing_renamed_collections_releases_names_regardless_of_document_order() {
    let mut held = UserData::default();
    held.save_collection(LOCAL_USER, "Road", "title:Road", 10)
        .unwrap();
    held.save_collection(LOCAL_USER, "Jazz", "genre:Jazz", 10)
        .unwrap();
    let road_id = held.collections[0].id.clone();
    let jazz_id = held.collections[1].id.clone();
    let mut incoming = held.clone();
    incoming.collections[0].name = "Jazz".into();
    incoming.collections[1].name = "Night".into();
    for row in &mut incoming.collections {
        row.updated_at = 20;
    }
    incoming
        .save_collection(LOCAL_USER, "Road", "title:New", 30)
        .unwrap();
    let new_id = incoming.collections[2].id.clone();

    for reverse in [false, true] {
        let mut into = held.clone();
        let mut document = incoming.clone();
        if reverse {
            document.collections.reverse();
        }
        let report = crate::user::merge(&mut into, document.clone());
        assert_eq!(
            (report.collections, report.kept),
            (3, 0),
            "reverse={reverse}"
        );
        for (name, id) in [("Road", &new_id), ("Jazz", &road_id), ("Night", &jazz_id)] {
            assert_eq!(into.collection(LOCAL_USER, name).unwrap().id, *id);
        }
        let saved = to_json(&into);
        assert!(from_json(&saved).is_ok());
        let repeated = crate::user::merge(&mut into, document);
        assert_eq!((repeated.collections, repeated.kept), (0, 3));
        assert_eq!(to_json(&into), saved);
    }
}

#[test]
fn renames_can_exchange_names_but_cannot_displace_a_newer_local_collection() {
    let mut held = UserData::default();
    for name in ["Road", "Jazz"] {
        held.save_collection(LOCAL_USER, name, "loved", 10).unwrap();
    }
    let mut incoming = held.clone();
    for (row, name) in incoming.collections.iter_mut().zip(["Jazz", "Road"]) {
        row.name = name.into();
        row.updated_at = 20;
    }
    let mut current = held.clone();
    assert_eq!(
        crate::user::merge(&mut current, incoming.clone()).collections,
        2
    );
    assert_eq!(current.collections, incoming.collections);

    held.collections[1].updated_at = 30;
    let before = held.collections.clone();
    let report = crate::user::merge(&mut held, incoming);
    assert_eq!((report.collections, report.kept), (0, 2));
    assert_eq!(held.collections, before);
}

#[test]
fn format_three_requires_persisted_ids_and_old_writers_cannot_read_it() {
    let document = crate::json::parse(
        r#"{"format_version":3,"collections":[{"name":"Jazz","query":"loved"}]}"#,
    )
    .unwrap();
    assert!(from_json(&document).is_err());
    let legacy = crate::json::parse(
        r#"{"format_version":2,"collections":[{"name":"Jazz","query":"loved"}]}"#,
    )
    .unwrap();
    let data = from_json(&legacy).unwrap();
    let saved = to_json(&data);
    assert_eq!(
        saved.field_u32("format_version"),
        Some(crate::user::USER_FORMAT_VERSION)
    );
    assert!(
        saved.get("collections").unwrap().as_arr().unwrap()[0]
            .field_str("id")
            .is_some()
    );
    // The previous reader accepts only 1/2, so the new writer's version is essential.
    assert!(!matches!(saved.field_u32("format_version").unwrap(), 1 | 2));
}

#[test]
fn manual_membership_and_retained_rules_round_trip_without_changing_legacy_collections() {
    let file = TemporaryUser::new();
    let mut data = UserData::default();
    data.save_collection(LOCAL_USER, "Smart", "genre:Jazz", 1)
        .unwrap();
    let manual = crate::collections::ManualCollection {
        radios: Default::default(),
        tracks: [EntityRef::new(
            crate::model::EntityKind::Track,
            "/missing/album/track.flac",
        )]
        .into(),
        rule: Some("genre:Jazz".into()),
    }
    .encode()
    .unwrap();
    data.save_collection(LOCAL_USER, "Manual", &manual, 2)
        .unwrap();
    let original = data.collection(LOCAL_USER, "Manual").unwrap().clone();
    save(&data, &file.path()).unwrap();
    let restored = load(&file.path()).unwrap().unwrap();
    assert_eq!(
        restored.collection(LOCAL_USER, "Manual").unwrap(),
        &original
    );
    assert_eq!(
        restored.collection(LOCAL_USER, "Smart").unwrap().expression,
        "genre:Jazz"
    );
    assert_eq!(
        restored
            .collection(LOCAL_USER, "Manual")
            .unwrap()
            .revision(),
        original.revision()
    );
}

#[test]
fn collection_revisions_retire_name_edits_as_well_as_membership() {
    let mut data = UserData::default();
    data.save_collection(LOCAL_USER, "Before", "loved", 1)
        .unwrap();
    let previous = data.collections[0].revision();
    data.collections[0].name = "After".into();
    assert_ne!(previous, data.collections[0].revision());
}
