use super::*;

#[test]
fn joins_check_incoming_links_and_pending_chains_on_both_sides() {
    let mut links = Links::default();
    for (a, b) in [("a", "b"), ("b", "c"), ("d", "e"), ("e", "d"), ("x", "y")] {
        links.connect(a, b);
    }
    assert_eq!(links.component("c", "d"), ["c", "b", "a", "d", "e"]);
    assert_eq!(links.component("z", "z"), ["z"]);
}

#[test]
fn chains_reach_the_last_key_or_report_a_cycle() {
    let mut rules = HashMap::from([("a", "b"), ("b", "c")]);
    assert_eq!(destination("a", |k| rules.get(k).copied()), Some("c"));
    rules.insert("c", "b");
    assert_eq!(destination("a", |k| rules.get(k).copied()), None);
}

#[test]
fn only_the_reserved_manual_source_is_portable() {
    assert!(portable_source("manual"));
    for key in ["", "MANUAL", "manual ", "remote"] {
        assert!(!portable_source(key));
    }
}
