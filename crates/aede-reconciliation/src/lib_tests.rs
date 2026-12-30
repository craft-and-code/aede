use super::*;

#[test]
fn timestamps_choose_whole_records_and_keep_ties_local() {
    assert_eq!(decide(None, 0), Decision::Add);
    assert_eq!(decide(Some(0), 1), Decision::Replace);
    assert_eq!(decide(Some(8), 7), Decision::Keep);
    assert_eq!(decide(Some(u64::MAX), u64::MAX), Decision::Keep);
}

#[test]
fn only_a_waiting_source_can_move_to_an_empty_compatible_target() {
    assert!(check_targets("file", "file", false, true).is_ok());
    assert!(check_targets("file", "author", false, true).is_err());
    assert!(check_targets("file", "file", true, true).is_err());
    assert!(check_targets("file", "file", false, false).is_err());
    assert!(check_records(true, false).is_ok());
    assert!(check_records(false, false).is_err());
    assert!(check_records(true, true).is_err());
}

#[test]
fn undo_protects_both_endpoints_and_is_single_use() {
    assert!(check_undo(None, || false, || true).is_ok());
    assert!(check_undo(Some(0), || panic!(), || panic!()).is_err());
    assert!(check_undo(None, || true, || panic!()).is_err());
    assert!(check_undo(None, || false, || false).is_err());
}

#[test]
fn matching_needs_one_candidate_in_both_directions_per_owner() {
    assert_eq!(unique_candidate::<i32>([]), None);
    assert_eq!(unique_candidate([1]), Some(1));
    assert_eq!(unique_candidate([1, 2]), None);
    let mut moves = BTreeMap::from([(("a", 1), 4), (("a", 2), 4), (("b", 1), 4), (("a", 3), 5)]);
    retain_uncontested(&mut moves);
    assert_eq!(moves, BTreeMap::from([(("b", 1), 4), (("a", 3), 5)]));
}

#[test]
fn revision_preserves_aede_order_and_owner_scope() {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for token in ["alice", "old", "new", "one", "two"] {
        token.to_owned().hash(&mut hash);
    }
    let guard = revision("alice", "old", "new", ["one", "two"]);
    assert_eq!(guard, format!("{:016x}", hash.finish()));
    assert_ne!(guard, revision("bob", "old", "new", ["one", "two"]));
    assert_ne!(guard, revision("alice", "new", "old", ["one", "two"]));
    assert_ne!(guard, revision("alice", "old", "new", ["two", "one"]));
}
