use super::*;

#[test]
fn application_needs_both_stamps_from_the_same_review() {
    for (state, data) in [
        (None, None),
        (Some("a"), None),
        (None, Some("b")),
        (Some("old"), Some("b")),
        (Some("a"), Some("changed")),
    ] {
        assert!(!matches_preview(state, data, "a", "b"));
    }
    assert!(matches_preview(Some("a"), Some("b"), "a", "b"));
    assert!(!matches_preview(Some(""), Some(""), "", ""));
}
