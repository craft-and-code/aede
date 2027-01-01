use super::*;

#[test]
fn direction_provenance_and_assertion_identity_are_significant() {
    let id = relation_id("a", "b", "c", "tags", None);
    assert_eq!(id, relation_id("a", "b", "c", "tags", Some("")));
    assert_ne!(id, relation_id("c", "b", "a", "tags", None));
    assert_ne!(id, relation_id("a", "b", "c", "manual", None));
    assert_ne!(id, relation_id("a", "b", "c", "tags", Some("1")));
    assert_ne!(id, relation_id("ab", "c", "", "tags", None));
}

#[test]
fn only_absent_edges_are_missing() {
    let find = |s: &str| select(["ab0", "ab1"], s, |v| v.to_string());
    assert_eq!(find(" AB0 "), Ok("ab0"));
    assert_eq!(find("ab"), Err(SelectionError::Ambiguous));
    assert_eq!(find(""), Err(SelectionError::Empty));
    assert_eq!(find("ff"), Err(SelectionError::Missing));
}

#[test]
fn labels_and_endpoints_keep_literal_symbols() {
    assert_eq!(labels(" ?, été, ?,").unwrap().len(), 2);
    assert!(labels(" , ").is_err());
    for name in ["ETE", "?", "abc"] {
        assert!(matches_edge(
            &SearchText::new(name).unwrap(),
            "Été",
            "kind",
            "?",
            || "abc123".into()
        ));
    }
    assert!(!matches_edge(
        &SearchText::new("!").unwrap(),
        "Été",
        "kind",
        "?",
        || "abc123".into()
    ));
}

#[test]
fn editorial_exclusions_survive_personal_restoration() {
    assert_eq!(held_back(None, false), None);
    assert_eq!(held_back(None, true).as_deref(), Some("set aside"));
    assert_eq!(
        held_back(Some("detail".into()), true).as_deref(),
        Some("detail, set aside")
    );
    assert_eq!(
        held_back(Some("detail".into()), false).as_deref(),
        Some("detail")
    );
}
