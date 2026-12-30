use super::*;

struct Row(Severity, &'static str);
impl Diagnostic for Row {
    fn severity(&self) -> Severity {
        self.0
    }
    fn category(&self) -> &str {
        self.1
    }
    fn compare_details(&self, other: &Self) -> Ordering {
        self.1.cmp(other.1)
    }
}

#[test]
fn the_window_does_not_change_filtered_counts_or_tie_order() {
    use Severity::*;
    let rows = || {
        vec![
            Row(Info, "x"),
            Row(Warning, "z"),
            Row(Error, "b"),
            Row(Warning, "c"),
            Row(Warning, "a"),
            Row(Warning, "c"),
        ]
    };
    let all = Report::new(rows(), None);
    assert_eq!(all.page(0, 1)[0].severity(), Error);
    let warnings = Report::new(rows(), Some(Warning));
    assert_eq!(warnings.total(), 4);
    assert_eq!(warnings.summary(), BTreeMap::from([(Warning, 4)]));
    assert_eq!(warnings.categories(), [("c", 2), ("a", 1), ("z", 1)]);
    assert_eq!(warnings.page(1, usize::MAX)[0].category(), "c");
    assert!(warnings.page(usize::MAX, usize::MAX).is_empty());
}

#[test]
fn plural_spellings_round_trip_to_lowercase_labels() {
    for s in [Severity::Error, Severity::Warning, Severity::Info] {
        assert_eq!(Severity::parse(s.label()), Some(s));
        assert_eq!(Severity::parse(&format!("{}s", s.label())), Some(s));
    }
    assert_eq!(Severity::parse("warn"), None);
}

#[test]
fn abbreviated_names_need_consistent_initials_and_a_shared_surname() {
    assert!(initialism("j r smith", "joan ruth smith"));
    assert!(!initialism("j ruth smith", "joan r smith"));
    assert!(!initialism("j smith", "joan smyth"));
    assert!(shortened("de sade", "marquis de sade"));
    assert!(!shortened("martin", "lamartin"));
}

#[test]
fn gaps_are_bounded_even_for_untrusted_totals() {
    assert_eq!(missing_numbers([]), None);
    assert_eq!(missing_numbers([2, 4]).as_deref(), Some("2, 4"));
    assert_eq!(
        missing_numbers(1..=u32::MAX).as_deref(),
        Some("1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12…")
    );
}
