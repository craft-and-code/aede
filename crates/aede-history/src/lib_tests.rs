use super::*;

#[test]
fn simultaneous_visits_keep_arrival_order_and_do_not_evict_another_owner() {
    let mut rows = vec![("reader", 1), ("listener", 2), ("listener", 2)];
    rows.extend((1..=HISTORY_LIMIT).map(|id| ("reader", id)));
    retain(&mut rows, |r| r.0);
    assert_eq!(rows.len(), HISTORY_LIMIT + 2);
    assert_eq!(
        &rows[..3],
        &[("listener", 2), ("listener", 2), ("reader", 1)]
    );
    assert_eq!(rows.last(), Some(&("reader", HISTORY_LIMIT)));
}

#[test]
fn record_and_undo_preserve_incomplete_visits_and_saturate() {
    let (mut visits, mut completions) = (0, 0);
    for done in [false, true] {
        Counts {
            visits: &mut visits,
            completions: &mut completions,
        }
        .record(done);
    }
    assert_eq!((visits, completions), (2, 1));
    Counts {
        visits: &mut visits,
        completions: &mut completions,
    }
    .undo(true);
    assert_eq!((visits, completions), (1, 0));
    visits = u32::MAX;
    Counts {
        visits: &mut visits,
        completions: &mut completions,
    }
    .record(false);
    assert_eq!(visits, u32::MAX);
}

#[test]
fn relative_time_keeps_listening_history_units_and_boundaries() {
    for (seconds, shown) in [
        (59, "just now"),
        (60, "1 min ago"),
        (3600, "1 hour ago"),
        (86400, "1 day ago"),
        (30 * 86400, "1 month ago"),
        (365 * 86400, "1 year ago"),
        (730 * 86400, "2 years ago"),
    ] {
        assert_eq!(ago(seconds), shown);
    }
}
