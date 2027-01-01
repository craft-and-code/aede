use super::*;

#[test]
fn normalization_cannot_hide_a_path_or_a_different_host() {
    for value in ["127.0.0.1", "127.0.0.2:4000/", "[::1]:4000", "[::1]"] {
        assert!(
            local_endpoint(&format!("http://{value}")).is_some(),
            "{value}"
        );
    }
    for value in [
        "127.0.0.1:0",
        "127.0.0.1/x/..",
        "127.0.0.1/%2e",
        "127.1",
        "2130706433",
        "127.0.0.1//",
        "[::1]/?secret",
        "@127.0.0.1",
        "127.0.0.1#",
        "127.0.0.1:80@localhost",
    ] {
        assert!(
            local_endpoint(&format!("http://{value}")).is_none(),
            "{value}"
        );
    }
}

#[test]
fn only_session_bearers_are_accepted() {
    assert!(valid_token(&"aB03".repeat(16)));
    for t in [
        "f".repeat(63),
        "g".repeat(64),
        "0".repeat(65),
        format!("{}\n", "a".repeat(63)),
    ] {
        assert!(!valid_token(&t));
    }
}
