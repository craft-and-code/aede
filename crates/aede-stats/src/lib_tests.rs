use super::*;

#[test]
fn descending_counts_have_stable_labels_and_saturating_sizes() {
    let mut formats = Breakdown::default();
    for (name, bytes) in [("B", 8), ("C", u64::MAX), ("A", 2), ("C", 1)] {
        formats.record(name, bytes);
    }
    let rows = formats.ranked();
    assert_eq!(
        rows.iter()
            .map(|r| (r.label.as_str(), r.count, r.bytes))
            .collect::<Vec<_>>(),
        [("C", 2, u64::MAX), ("A", 1, 2), ("B", 1, 8)]
    );
}

#[test]
fn numeric_decades_precede_undated_entries() {
    let mut years = Breakdown::default();
    for year in [None, Some(0), Some(2019), Some(998), Some(2010)] {
        years.record(Decade::of(year), 1);
    }
    let rows = years.ordered(Decade::label);
    assert_eq!(
        rows.iter()
            .map(|r| (r.label.as_str(), r.count))
            .collect::<Vec<_>>(),
        [("990", 1), ("2010", 2), ("No year", 2)]
    );
}

#[test]
fn top_truncates_after_breaking_ties_by_key() {
    let counts = BTreeMap::from([(1, 2), (2, 2), (5, 3)]);
    assert!(top(counts.clone(), 0).is_empty());
    assert_eq!(top(counts, 2), [(5, 3), (1, 2)]);
}

#[test]
fn empty_population_has_finite_coverage() {
    assert_eq!(ratio(0, 0), 0.0);
    assert_eq!(ratio(2, 8), 0.25);
}
