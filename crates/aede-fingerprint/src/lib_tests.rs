use super::*;

#[test]
fn the_most_specific_skip_reason_wins() {
    let scope = Selection::Unidentified;
    assert_eq!(scope.decide(true, true, true), Decision::Stored);
    assert_eq!(scope.decide(false, true, true), Decision::Identified);
    assert_eq!(scope.decide(false, false, true), Decision::Named);
    assert_eq!(scope.decide(false, false, false), Decision::Measure);
}

#[test]
fn missing_and_full_treat_named_files_differently_only_when_already_measured() {
    for identified in [true, false] {
        for named in [true, false] {
            assert_eq!(
                Selection::Missing.decide(true, identified, named),
                Decision::Stored
            );
            assert_eq!(
                Selection::Missing.decide(false, identified, named),
                Decision::Measure
            );
            for stored in [true, false] {
                assert_eq!(
                    Selection::Full.decide(stored, identified, named),
                    Decision::Measure
                );
            }
        }
    }
}

#[test]
fn duplicate_groups_keep_scope_and_encounter_order() {
    let found = groups([
        (("text", 7), 3),
        (("page", 7), 2),
        (("text", 7), 1),
        (("text", 4), 5),
        (("page", 7), 8),
    ]);
    assert_eq!(
        found.into_iter().collect::<Vec<_>>(),
        [(("page", 7), vec![2, 8]), (("text", 7), vec![3, 1])]
    );
}
