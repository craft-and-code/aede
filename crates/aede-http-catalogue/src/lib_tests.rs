use super::*;

#[test]
fn stamps_keep_aedes_string_hash_and_distinguish_edits() {
    let mut original = std::collections::hash_map::DefaultHasher::new();
    "édition|p. 7".hash(&mut original);
    assert_eq!(stamp("édition|p. 7"), format!("{:016x}", original.finish()));
    assert_ne!(stamp("édition|p. 7"), stamp("édition|p. 8"));
}

#[test]
fn reject_prefixes_malformed_ids_and_oversized_labels() {
    assert!(full_hex("ABCDEF0123456789", 16));
    for raw in ["a0", "fffffffffffffffff", "fffffffffffffffG"] {
        assert!(!full_hex(raw, 16));
    }
    assert!(valid_label("É", 2));
    assert!(!valid_label("É", 1));
    assert!(!valid_label("  ", 10));
    assert!(!valid_label("a\nb", 10));
}

#[test]
fn only_explicit_wire_choices_can_remove_or_change_a_decision() {
    let decode = |raw| serde_json::from_str::<Action>(raw).map(Action::decision);
    assert_eq!(
        decode("\"accept\"").unwrap(),
        Some(ReviewDecision::Accepted)
    );
    assert_eq!(
        decode("\"reject\"").unwrap(),
        Some(ReviewDecision::Rejected)
    );
    assert_eq!(decode("\"undo\"").unwrap(), None);
    for object in [
        r#"{"accept":null}"#,
        r#"{"reject":null}"#,
        r#"{"undo":null}"#,
    ] {
        assert!(decode(object).is_err(), "{object}");
    }
    assert!(decode("null").is_err());
    assert!(decode("\"clear\"").is_err());
}
