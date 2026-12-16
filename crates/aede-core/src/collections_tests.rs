use super::*;

#[test]
fn freezing_a_rule_refuses_unknown_vocabulary_inside_negation() {
    let catalog = crate::model::build(
        vec![crate::model::tests::track(
            "/music/01.flac",
            &[("title", "One Song"), ("album", "Album"), ("genre", "Jazz")],
            1_000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let data = crate::user::UserData::default();
    let context = query::Context::new(&catalog, &data, crate::user::LOCAL_USER);
    for expression in [
        "-genre:jazzz",
        r#"browse-v1:{"view":"tracks","mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":"","criteria":"NOT genre:jazzz"}"#,
    ] {
        assert!(validate_smart_rule(expression).is_ok(), "{expression}");
        assert!(
            ManualCollection::freeze(expression, &context)
                .unwrap_err()
                .contains("jazzz")
        );
        assert!(edit_definition(expression, &context, "freeze", &[]).is_err());
    }

    let matched = ManualCollection::freeze("genre:jazz", &context).unwrap();
    assert_eq!(matched.tracks.len(), 1);
    assert_eq!(matched.rule.as_deref(), Some("genre:jazz"));
    assert!(
        ManualCollection::freeze("genre:jazz title:Absent", &context)
            .unwrap()
            .tracks
            .is_empty()
    );
}

#[test]
fn intelligent_rule_replacement_refuses_empty_invalid_and_manual_definitions() {
    for rule in ["", " ", "title:"] {
        assert!(validate_smart_rule(rule).is_err(), "{rule}");
    }
    assert!(validate_smart_rule(&"a".repeat(8193)).is_err());
    let manual = ManualCollection::default().encode().unwrap();
    assert!(validate_smart_rule(&manual).is_err());
    assert!(replace_smart_rule(&manual, "loved").is_err());
    assert_eq!(replace_smart_rule("genre:Jazz", "loved").unwrap(), "loved");
    assert_eq!(
        replace_smart_rule("invalid legacy rule:", "played:>=0").unwrap(),
        "played:>=0"
    );
}

#[test]
fn manual_radios_round_trip_deduplicate_and_keep_atomic_music_edits() {
    let radio: CollectionRadio = serde_json::from_value(serde_json::json!({"uuid":"12345678-1234-4234-8234-123456789abc","name":"Example radio","country":"France","countryCode":"FR","tags":"rock","codec":"MP3","bitrate":128})).unwrap();
    let empty = ManualCollection::default();
    assert!(!empty.encode().unwrap().contains("radios"));
    let populated = empty.add_radios(&[radio.clone(), radio.clone()]).unwrap();
    assert_eq!(populated.radios.len(), 1);
    assert!(require_catalogue_only(&populated.encode().unwrap()).is_err());
    assert_eq!(
        ManualCollection::decode(&populated.encode().unwrap()).unwrap(),
        populated
    );
    let mut uppercase = radio.clone();
    uppercase.uuid = uppercase.uuid.to_ascii_uppercase();
    let repeated = populated.add_radios(&[uppercase.clone()]).unwrap();
    assert_eq!(repeated.radios.len(), 1);
    assert_eq!(repeated.encode().unwrap(), populated.encode().unwrap());
    let removed = populated
        .edit(
            &Catalog::default(),
            false,
            &[format!("radio:{}", uppercase.uuid)],
        )
        .unwrap();
    assert!(removed.radios.is_empty());
    let uppercase_only = ManualCollection {
        radios: BTreeMap::from([(uppercase.uuid.clone(), uppercase.clone())]),
        ..Default::default()
    };
    let uppercase_document = uppercase_only.encode().unwrap();
    let restored = ManualCollection::decode(&uppercase_document).unwrap();
    assert_eq!(restored, uppercase_only);
    assert_eq!(
        restored
            .add_radios(std::slice::from_ref(&radio))
            .unwrap()
            .encode()
            .unwrap(),
        uppercase_document
    );

    // Older writers could retain both spellings with different snapshots.
    // Reads preserve them; adding must not choose one or silently merge them.
    let mut legacy = populated.clone();
    let mut older_snapshot = uppercase.clone();
    older_snapshot.name = "Other retained snapshot".into();
    legacy.radios.insert(uppercase.uuid.clone(), older_snapshot);
    let legacy_document = legacy.encode().unwrap();
    let restored = ManualCollection::decode(&legacy_document).unwrap();
    assert_eq!(restored, legacy);
    assert_eq!(restored.encode().unwrap(), legacy_document);
    assert!(restored.add_radios(std::slice::from_ref(&radio)).is_err());
    assert_eq!(restored.encode().unwrap(), legacy_document);
    let explicitly_removed = restored
        .edit(
            &Catalog::default(),
            false,
            &[format!("radio:{}", uppercase.uuid)],
        )
        .unwrap();
    assert!(explicitly_removed.radios.is_empty());
    let mut invalid = radio.clone();
    invalid.uuid = "invalid".into();
    assert!(populated.add_radios(&[invalid]).is_err());
    assert_eq!(populated.radios.len(), 1);
    let removed = populated
        .edit(
            &Catalog::default(),
            false,
            &[format!("radio:{}", radio.uuid)],
        )
        .unwrap();
    assert!(removed.radios.is_empty());
    assert!(
        populated
            .edit(&Catalog::default(), true, &["track:missing".into()])
            .is_err()
    );
    assert_eq!(populated.radios.len(), 1);
}
