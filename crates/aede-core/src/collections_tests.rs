use super::*;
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
