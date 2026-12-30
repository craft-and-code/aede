use super::*;

#[test]
fn patch_size_and_value_limits_are_inclusive_and_count_bytes() {
    assert!(!valid_field_count(0));
    assert!(valid_field_count(1));
    assert!(valid_field_count(128));
    assert!(!valid_field_count(129));
    assert!(valid_text_values(&[]));
    assert!(valid_text_values(&vec!["é".repeat(8192); 32]));
    assert!(!valid_text_values(&vec![String::new(); 33]));
    assert!(!valid_text_values(&["é".repeat(8193)]));
    assert!(!valid_text_values(&["a\0b".into()]));
}

#[test]
fn read_back_preserves_repetitions_and_order_and_ignores_unrelated_fields() {
    let patch = Fields::from([
        ("names".into(), vec!["B".into(), "A".into(), "B".into()]),
        ("publisher".into(), vec![]),
    ]);
    let mut actual = patch.clone();
    actual.remove("publisher");
    actual.insert("other".into(), vec!["extra".into()]);
    assert_eq!(first_mismatch(&patch, &actual), None);
    actual.insert("publisher".into(), vec![String::new()]);
    assert_eq!(first_mismatch(&patch, &actual), Some("publisher"));
    actual.get_mut("names").unwrap().swap(0, 1);
    assert_eq!(first_mismatch(&patch, &actual), Some("names"));
    actual.get_mut("names").unwrap().pop();
    assert_eq!(first_mismatch(&patch, &actual), Some("names"));
}
