use super::*;

#[test]
fn removals_address_original_occurrences_in_any_order() {
    let original = [1, 2, 1, 3];
    assert_eq!(without(&original, &[3, 0]).unwrap(), [2, 1]);
    assert!(without(&original, &[0, 0]).is_err());
    assert!(without(&original, &[4]).is_err());
    assert_eq!(without(&original, &[]).unwrap(), original);
}

#[test]
fn insertion_and_moves_preserve_repeated_occurrences() {
    let mut rows = vec![1, 3];
    insert(&mut rows, 1, vec![2, 2]).unwrap();
    move_entry(&mut rows, 0, 3).unwrap();
    assert_eq!(rows, [2, 2, 3, 1]);
    move_entry(&mut rows, 3, 0).unwrap();
    move_entry(&mut rows, 1, 1).unwrap();
    assert!(move_entry(&mut rows, 2, 4).is_err());
    assert!(insert(&mut rows, 5, vec![1]).is_err());
    assert!(insert(&mut rows, 4, vec![0; MAX_ENTRIES]).is_err());
    assert_eq!(rows, [1, 2, 2, 3]);
}

#[test]
fn invalid_update_is_atomic_and_empty_fields_are_explicit() {
    let mut name = "Shelf".to_owned();
    let mut comment = Some("old".to_owned());
    let mut rows = vec![1, 1];
    let invalid = Update {
        name: Some("New"),
        comment: Some(""),
        entries: Some(vec![0; MAX_ENTRIES + 1]),
    };
    assert!(invalid.apply(&mut name, &mut comment, &mut rows).is_err());
    assert_eq!(name, "Shelf");
    assert_eq!(comment.as_deref(), Some("old"));
    assert_eq!(rows, [1, 1]);
    Update {
        name: None,
        comment: Some(""),
        entries: Some(vec![]),
    }
    .apply(&mut name, &mut comment, &mut rows)
    .unwrap();
    assert_eq!(name, "Shelf");
    assert!(comment.is_none() && rows.is_empty());
}

#[test]
fn limits_use_utf8_bytes_and_include_repetitions() {
    assert!(validate(&"é".repeat(128), Some(&"x".repeat(2048)), 2000).is_ok());
    assert!(validate(&"é".repeat(129), None, 0).is_err());
    assert!(validate("  ", None, 0).is_err());
    assert!(validate("N", Some("x\0"), 0).is_err());
    assert!(validate("N", Some(&"x".repeat(2049)), 0).is_err());
}
