use super::*;

#[test]
fn explicit_decisions_preserve_confidence() {
    let guessed = Confidence::matched(255);
    assert_eq!(guessed, Confidence::Matched(100));
    assert!(!guessed.trusted(None, || panic!()));
    assert!(guessed.trusted(Some(ReviewDecision::Accepted), || panic!()));
    assert!(!Confidence::Identified.trusted(Some(ReviewDecision::Rejected), || panic!()));
    assert!(!Confidence::Identified.trusted(None, || true));
    assert!(Confidence::Identified.trusted(None, || false));
}

#[test]
fn selectors_retain_legacy_spelling_and_field_boundaries() {
    assert_eq!(
        review_id(["artist", "camille", "manual", "abc"]),
        "a75e299fd67c15f5"
    );
    assert_ne!(review_id(["ab", "c"]), review_id(["a", "bc"]));
}

#[test]
fn selectors_refuse_collisions_and_unknown_prefixes() {
    let pick = |s| select(["a4", "a6", "ff", "ff"], s, |id| *id, "app");
    assert_eq!(pick(" A4 ").unwrap(), "a4");
    for id in ["a", "ff", "", "12"] {
        assert!(pick(id).is_err());
    }
}

#[test]
fn walkthrough_navigation_does_not_count_an_unsaved_choice() {
    use walkthrough::Action::*;
    let mut session = walkthrough::Session::default();
    for (input, response) in [
        (" PREVIOUS ", First),
        ("u", Undecided),
        ("?", Help),
        ("h", Help),
        ("Help", Help),
        ("unrecognized", Invalid),
        ("q", Quit),
        ("QUIT", Quit),
        ("a", Save(Some(ReviewDecision::Accepted))),
        ("reject", Save(Some(ReviewDecision::Rejected))),
    ] {
        assert_eq!(session.answer(input, None), response);
    }
    assert_eq!(session.index(), 0);
    assert_eq!(session.summary(), &walkthrough::Summary::default());
    for key in ["s", "skip", "N", "next", "\n"] {
        assert_eq!(session.answer(key, None), Moved);
        assert_eq!(session.index(), 1);
        assert_eq!(session.answer("p", None), Moved);
        assert_eq!(session.index(), 0);
    }
}

#[test]
fn a_withdrawal_keeps_the_next_card_at_the_current_position() {
    use walkthrough::{Action, Session, Summary};
    let mut session = Session::default();
    for (answer, previous, decision) in [
        ("Accept", None, Some(ReviewDecision::Accepted)),
        ("R", None, Some(ReviewDecision::Rejected)),
        ("undo", Some(ReviewDecision::Accepted), None),
    ] {
        assert_eq!(session.answer(answer, previous), Action::Save(decision));
        session.saved(decision);
    }
    assert_eq!(session.index(), 3);
    assert_eq!(
        session.answer("u", Some(ReviewDecision::Rejected)),
        Action::Save(None)
    );
    session.withdrawn();
    assert_eq!(session.index(), 3);
    assert_eq!(
        session.summary(),
        &Summary {
            accepted: 1,
            rejected: 1,
            undone: 1,
            withdrawn: 1
        }
    );
}
