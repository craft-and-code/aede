use super::*;

#[test]
fn names_fold_letters_preserve_symbols_and_count_utf8_bytes() {
    assert_eq!(name_key(" Café "), name_key("cafe"));
    assert_ne!(name_key("?"), name_key("!"));
    assert!(validate_name(&"é".repeat(128)).is_ok());
    assert!(validate_name(&"é".repeat(129)).is_err());
    assert!(validate_name("   ").is_err());
}

#[test]
fn empty_snapshots_keep_exact_rules_and_manual_input_cannot_be_frozen() {
    let frozen = freeze("  loved  ", |_| Ok(BTreeSet::<u32>::new())).unwrap();
    assert!(frozen.members.is_empty());
    assert_eq!(reactivate(Some(frozen.rule)).unwrap(), "  loved  ");
    assert!(reactivate(None).is_err());
    for input in [" ", "manual-v1:{}", &"é".repeat(4097)] {
        assert!(freeze::<u32>(input, |_| panic!("invalid input reached the evaluator")).is_err());
    }
    assert!(freeze("x", |_| Ok((0..=MAX_MEMBERS).collect())).is_err());
}

#[test]
fn edits_are_set_operations_and_keep_unavailable_members() {
    let mut members = BTreeSet::from([1, 2]);
    edit_members(&mut members, true, [2, 3, 3]);
    edit_members(&mut members, false, [2, 4]);
    assert_eq!(members, BTreeSet::from([1, 3]));
}

#[test]
fn definition_and_revision_keep_legacy_encodings() {
    let encoded = encode_manual(&vec![1, 2]).unwrap();
    assert_eq!(encoded, "manual-v1:[1,2]");
    assert_eq!(decode_manual::<Vec<u8>>(&encoded).unwrap(), [1, 2]);
    assert!(encode_manual(&"x".repeat(MAX_DEFINITION_BYTES)).is_err());
    let mut bytes = vec![];
    write_revision("id", "é", "a", |part| bytes.extend_from_slice(part));
    assert_eq!(bytes, b"id\x02\0\0\0\0\0\0\0\xc3\xa9a");
}
