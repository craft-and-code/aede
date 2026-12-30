use super::*;

#[test]
fn repeated_credits_are_one_person_but_homonyms_never_elect_a_winner() {
    let mut names = Names::default();
    assert_eq!(names.resolve("unknown"), Match::<i32>::Missing);
    for id in [2, 2, 2] {
        names.canonical("Lee", id);
    }
    assert_eq!(names.resolve("Lee").unique(), Some(2));
    names.canonical("Lee", 1);
    names.canonical("Lee", 2);
    names.alias("Lee", 3);
    assert_eq!(names.resolve("Lee"), Match::Ambiguous);
}

#[test]
fn a_primary_spelling_wins_even_between_disputed_aliases() {
    for first in [true, false] {
        let mut names = Names::default();
        if first {
            names.canonical("M".to_string(), 1);
        }
        names.alias("M".to_string(), 2);
        names.alias("M".to_string(), 2);
        if !first {
            assert_eq!(names.resolve("M"), Match::Unique(2));
        }
        names.alias("M".to_string(), 3);
        if !first {
            assert_eq!(names.resolve("M"), Match::Ambiguous);
            names.canonical("M".to_string(), 1);
        }
        assert_eq!(names.resolve("M"), Match::Unique(1));
    }
}
