use super::*;

fn make(key: &str, value: &str) -> ClientPreference {
    ClientPreference {
        owner: "one".into(),
        key: key.into(),
        value: value.into(),
    }
}

fn patch(changes: &[(&str, Option<&str>)]) -> Result<Patch, &'static str> {
    Patch::new(
        "app.",
        changes
            .iter()
            .map(|(k, v)| (k.to_string(), v.map(String::from))),
        |s| s != "invalid",
    )
}

#[test]
fn edits_are_private_idempotent_and_distinguish_null_from_removal() {
    let mut other = make("app.a", "false");
    other.owner = "two".into();
    let mut rows = vec![
        other.clone(),
        make("internal", "true"),
        make("app.a", "false"),
    ];
    let edits = [
        ("app.a", Some("null")),
        ("app.b", Some("1")),
        ("app.c", None),
    ];
    assert!(patch(&edits).unwrap().apply("one", &mut rows, 0).unwrap());
    assert!(!patch(&edits).unwrap().apply("one", &mut rows, 0).unwrap());
    assert_eq!(
        rows,
        [
            other.clone(),
            make("internal", "true"),
            make("app.a", "null"),
            make("app.b", "1")
        ]
    );
    assert!(
        patch(&[("app.a", None)])
            .unwrap()
            .apply("one", &mut rows, 0)
            .unwrap()
    );
    assert_eq!(rows, [other, make("internal", "true"), make("app.b", "1")]);
}

#[test]
fn quotas_use_the_final_state_and_reject_a_partial_merge() {
    let mut rows: Vec<_> = (0..OWNER_PREFERENCES)
        .map(|id| make(&format!("app.{id}"), "1"))
        .collect();
    let before = rows.clone();
    assert!(
        patch(&[("app.0", Some("2")), ("app.new", Some("3"))])
            .unwrap()
            .apply("one", &mut rows, 0)
            .is_err()
    );
    assert_eq!(rows, before);
    let omitted = MAX_PREFERENCES - rows.len();
    assert!(
        patch(&[("app.0", None), ("app.new", Some("3"))])
            .unwrap()
            .apply("one", &mut rows, omitted)
            .unwrap()
    );
    let mut empty = Vec::new();
    assert!(
        patch(&[("app.a", Some("0"))])
            .unwrap()
            .apply("one", &mut empty, MAX_PREFERENCES)
            .is_err()
    );
    assert!(empty.is_empty());
}

#[test]
fn application_boundary_rejects_bad_names_documents_and_duplicate_operations() {
    assert!(patch(&[]).is_err());
    assert!(patch(&[("engine.key", None)]).is_err());
    assert!(patch(&[("app.a", None), ("app.a", Some("1"))]).is_err());
    assert!(patch(&[("app.a", Some("invalid"))]).is_err());
    assert!(patch(&[("app.a", Some(&"x".repeat(VALUE_BYTES + 1)))]).is_err());
    assert!(valid_key(&"a".repeat(128)));
    assert!(!valid_key(&"a".repeat(129)));
    assert!(!valid_key("app./name"));
    assert!(
        Patch::new(
            "app.",
            (0..=PATCH_LIMIT).map(|i| (format!("app.{i}"), None)),
            |_| true
        )
        .is_err()
    );
}

#[test]
fn a_unique_available_choice_can_have_repeated_evidence() {
    assert_eq!(choice::<i64>([]), Choice::Unset);
    assert_eq!(choice([5, 5]), Choice::Preferred(5));
    assert_eq!(choice([5, 5, 3]), Choice::Conflict);
}

#[test]
fn pending_selections_preserve_order_and_prior_entries() {
    assert_eq!(
        additions(BTreeSet::from([5]), [7, 5, 7, 3, 5, 9]).collect::<Vec<_>>(),
        [7, 3, 9]
    );
}
