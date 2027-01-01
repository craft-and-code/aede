use super::*;

#[test]
fn exact_hits_supersede_earlier_fragments_and_keep_duplicate_titles() {
    let tracks = [(1, "Été 1"), (2, "Été"), (3, "ETE"), (4, "Été 2")];
    let (hits, kind) = find_titles(&tracks, " ete ", |t| t.1);
    assert_eq!(kind, TitleMatch::Exact);
    assert_eq!(hits, [&tracks[1], &tracks[2]]);
    let (hits, kind) = find_titles(&tracks, "té", |t| t.1);
    assert_eq!(kind, TitleMatch::Partial);
    assert_eq!(hits, tracks.iter().collect::<Vec<_>>());
}

#[test]
fn blank_and_literal_queries_do_not_widen() {
    let titles = [" ? ", "??", ""];
    assert_eq!(
        find_titles(&titles, "?", |s| s),
        (vec![&titles[0]], TitleMatch::Exact)
    );
    for q in ["  ", "!"] {
        assert_eq!(find_titles(&titles, q, |s| s), (vec![], TitleMatch::Exact));
    }
    assert_eq!(
        find_titles(&titles, "word", |s| s),
        (vec![], TitleMatch::Partial)
    );
}

#[test]
fn window_keeps_source_numbers_even_with_an_unbounded_limit() {
    let all = Window {
        offset: 1,
        limit: usize::MAX,
    };
    assert_eq!(all.shown(3), Some((2, 3)));
    assert_eq!(all.select(1..=3).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(all.shown(1), None);
    assert_eq!(
        Window {
            offset: 1,
            limit: 1
        }
        .select(3..=6)
        .collect::<Vec<_>>(),
        [4]
    );
}

#[test]
fn an_empty_window_has_no_visible_bounds_even_inside_a_listing() {
    let empty = Window {
        offset: 1,
        limit: 0,
    };
    assert_eq!(empty.select(1..=4).next(), None);
    assert_eq!(empty.shown(4), None);
}

#[test]
fn late_exact_matches_replace_partial_counts_and_restart_the_window() {
    let source = [
        "Prologue A",
        "Prologue B",
        "Prologue C",
        "Prologue",
        "PROLOGUE",
        "Prologue D",
    ];
    for offset in [0, 1, 2, usize::MAX] {
        for limit in [0, 1, usize::MAX] {
            for q in ["prologue", "logue", "none", "?", ""] {
                let w = Window { offset, limit };
                let (all, kind) = find_titles(&source, q, |s| s);
                let (visible, matching, total) = w.find_titles(source, q, |s| s);
                assert_eq!(total, all.len());
                assert_eq!(matching, kind);
                assert_eq!(visible, w.select(all).copied().collect::<Vec<_>>());
            }
        }
    }
}

#[test]
fn generated_results_keep_only_the_requested_page_and_count_all_hits() {
    use std::rc::Rc;
    let retained = Rc::new(());
    let pages = (1..=10_000).map(|id| {
        assert!(Rc::strong_count(&retained) <= 3);
        (retained.clone(), format!("Page {id}"))
    });
    let (hits, kind, total) = Window {
        offset: 998,
        limit: 2,
    }
    .find_titles(pages, "page", |p| &p.1);
    assert_eq!((kind, total), (TitleMatch::Partial, 10_000));
    assert_eq!(
        hits.into_iter().map(|(_, title)| title).collect::<Vec<_>>(),
        ["Page 999", "Page 1000"]
    );
}
