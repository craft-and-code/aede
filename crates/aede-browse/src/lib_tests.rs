use super::*;

#[test]
fn descending_metrics_keep_ascending_ties_and_measure_each_row_once() {
    let mut rows = [(1, "b"), (3, "d"), (1, "a"), (2, "c")];
    let mut calls = 0;
    sort_rows(&mut rows, true, |row| {
        calls += 1;
        *row
    });
    assert_eq!(calls, rows.len());
    assert_eq!(rows, [(3, "d"), (2, "c"), (1, "a"), (1, "b")]);
}

#[test]
fn a_unique_code_can_complete_an_older_claim_without_changing_its_name() {
    let rows = areas([
        (1, "New Zealand".into(), None),
        (2, "NEW ZEALAND".into(), Some("NZ".into())),
    ]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].members, [1, 2]);
    assert_eq!(rows[0].name, "New Zealand");
    assert_eq!(rows[0].code.as_deref(), Some("nz"));
    assert!(rows[0].initials.is_none());
}

#[test]
fn homonyms_stay_distinct_and_reserved_short_forms_are_not_offered() {
    let rows = areas([
        (0, "North Bay".into(), None),
        (1, "North Bay".into(), Some("CA".into())),
        (2, "North Bay".into(), Some("US".into())),
        (3, "County Antrim".into(), None),
        (4, "United Kingdom".into(), None),
        (5, "UK".into(), None),
        (6, "West Coast".into(), None),
    ]);
    assert_eq!(rows.len(), 7);
    assert_eq!(
        rows.iter()
            .filter_map(|r| r.initials.as_deref())
            .collect::<Vec<_>>(),
        ["wc"]
    );
}

#[test]
fn the_same_code_in_two_cases_does_not_split_named_and_uncoded_claims() {
    let rows = areas([
        (1, "New Zealand".into(), Some("nz".into())),
        (2, "NEW ZEALAND".into(), Some("NZ".into())),
        (3, "new zealand".into(), None),
    ]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].members, [1, 2, 3]);
    assert_eq!(rows[0].code.as_deref(), Some("nz"));
}

#[test]
fn a_printed_shortcut_cannot_collide_after_contextual_lowercasing() {
    // Sigma at the end of ΝΣ folds differently than at the start of Σουδάν.
    let rows = areas([(1, "Νότιο Σουδάν".into(), None), (2, "ΝΣ".into(), None)]);
    assert!(rows.iter().all(|row| row.initials.is_none()));
}

#[test]
fn edition_count_includes_the_focus_once_but_links_only_to_siblings() {
    let group = edition_navigation([8, 3, 5, 3, 8], Some(3));
    assert_eq!(group.total, 3);
    assert_eq!(group.ids, [5, 8]);
    let single = edition_navigation([2], Some(2));
    assert_eq!(single.total, 1);
    assert!(single.ids.is_empty());
}

#[test]
fn group_navigation_never_invents_a_missing_focus() {
    for focus in [None, Some("outside")] {
        let group = edition_navigation(["b", "a", "a"], focus);
        assert_eq!(group.total, 2);
        assert_eq!(group.ids, ["a", "b"]);
    }
    let empty = edition_navigation([], Some(1));
    assert_eq!(empty.total, 0);
    assert!(empty.ids.is_empty());
}

#[test]
fn discovery_prefers_specific_shared_genres_and_ignores_empty_profiles() {
    let both = BTreeMap::from([
        ("broad".into(), "Broad".into()),
        ("rare".into(), "Rare".into()),
    ]);
    let one = BTreeMap::from([("broad".into(), "Broad".into())]);
    let empty = BTreeMap::new();
    let weights = GenreWeights::new([&both, &one, &both], &["broad"]);
    let (genre, score) = weights.compare(&both, &both).unwrap();
    assert_eq!(genre, "Rare");
    assert!(score > weights.compare(&one, &both).unwrap().1);
    assert_eq!(weights.compare(&empty, &both), None);
    assert_eq!(weights.compare(&both, &empty), None);
}

#[test]
fn nearby_years_are_inclusive_without_overflow() {
    assert!(nearby_years(
        &BTreeSet::from([2020]),
        &BTreeSet::from([2025])
    ));
    assert!(!nearby_years(
        &BTreeSet::from([2019]),
        &BTreeSet::from([2025])
    ));
    assert!(!nearby_years(
        &BTreeSet::from([u32::MAX]),
        &BTreeSet::from([1])
    ));
}
