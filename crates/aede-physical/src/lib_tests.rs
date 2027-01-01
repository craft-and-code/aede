use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Object {
    parent: Option<String>,
    estimate: Option<Money>,
    status: Option<&'static str>,
}

impl InventoryItem for Object {
    fn parent(&self) -> Option<&str> {
        self.parent.as_deref()
    }
    fn status(&self) -> &str {
        self.status.unwrap_or("owned")
    }
    fn estimated(&self) -> Option<&Money> {
        self.estimate.as_ref()
    }
    fn expected(&self) -> &[Expected] {
        &[]
    }
    fn date(value: &str) -> bool {
        value.is_empty()
            || matches!(
                value,
                "2026-03-01" | "2026-03-02" | "2026-03-03" | "2026-03-04"
            )
    }
    fn validate_item(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

fn inventory() -> Vec<Record<Object>> {
    let mut rows = vec![];
    for (id, parent) in [("a", None), ("b", Some("a")), ("c", Some("a"))] {
        let item = Object {
            status: None,
            parent: parent.map(|p| p.repeat(64)),
            estimate: Some(Money {
                minor: 1250,
                currency: "EUR".into(),
            }),
        };
        put(&mut rows, "owner", &id.repeat(64), 0, item, 1).unwrap();
    }
    rows
}
#[test]
fn aggregate_counts_box_once_and_checks_exact_integer_limit() {
    let mut rows = inventory();
    let totals = statistics(&rows).unwrap();
    assert_eq!(
        (
            totals.roots,
            totals.copies,
            totals.valued,
            totals.values["EUR"]
        ),
        (1, 3, 1, 1250)
    );
    rows[1].item.parent = None;
    rows[1].item.estimate.as_mut().unwrap().minor = 9_007_199_254_740_991;
    assert!(statistics(&rows).is_err());
    rows[1].item.estimate.as_mut().unwrap().currency = "USD".into();
    assert_eq!(statistics(&rows).unwrap().values.len(), 2);
}
#[test]
fn last_component_closes_group_and_invalid_returns_leave_all_revisions_unchanged() {
    let mut rows = inventory();
    let loan = loan();
    lend(&mut rows, "owner", &"a".repeat(64), 1, loan, 2).unwrap();
    let before = rows.clone();
    assert!(give_back(&mut rows, "owner", &"a".repeat(64), 2, "invalid".into(), 3).is_err());
    assert_eq!(rows, before);
    for (id, outstanding) in [("b", 2), ("c", 0)] {
        give_back(
            &mut rows,
            "owner",
            &id.repeat(64),
            2,
            "2026-03-01".into(),
            4,
        )
        .unwrap();
        assert_eq!(statistics(&rows).unwrap().loaned, outstanding);
    }
    assert!(rows.iter().all(|r| r.revision == 3));
}
#[test]
fn duplicate_photo_or_wrong_owner_does_not_change_revision_or_order() {
    let mut rows = inventory();
    let photo = Photo {
        id: "d".repeat(64),
        kind: String::new(),
        caption: String::new(),
        extension: "jpg".into(),
        credit: String::new(),
        source: None,
    };
    let id = "a".repeat(64);
    edit_photo(&mut rows, "owner", &id, 1, PhotoEdit::Add(photo.clone()), 2).unwrap();
    let original = rows.clone();
    assert!(edit_photo(&mut rows, "owner", &id, 2, PhotoEdit::Add(photo.clone()), 3).is_err());
    assert!(edit_photo(&mut rows, "other", &id, 2, PhotoEdit::Remove(&photo.id), 3).is_err());
    assert_eq!(rows, original);
}

fn loan() -> Loan {
    Loan {
        borrower: "Reader".into(),
        started: "2026-03-01".into(),
        due: String::new(),
        contact: String::new(),
        notes: String::new(),
        group: String::new(),
        returned: None,
    }
}

#[test]
fn returning_nested_contents_closes_each_complete_box_on_its_latest_return() {
    let mut rows = inventory();
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(|s| s.repeat(64));
    for id in [&d, &e] {
        put(
            &mut rows,
            "owner",
            id,
            0,
            Object {
                parent: Some(b.clone()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }
    lend(&mut rows, "owner", &a, 1, loan(), 2).unwrap();
    give_back(&mut rows, "owner", &d, 2, "2026-03-04".into(), 3).unwrap();
    give_back(&mut rows, "owner", &e, 2, "2026-03-02".into(), 4).unwrap();
    let nested = find(&rows, "owner", &b).unwrap();
    assert_eq!(nested.loans[0].returned.as_deref(), Some("2026-03-04"));
    assert_eq!(nested.revision, 3);
    assert_eq!(statistics(&rows).unwrap().loaned, 2);
    give_back(&mut rows, "owner", &c, 2, "2026-03-03".into(), 5).unwrap();
    assert_eq!(statistics(&rows).unwrap().loaned, 0);
    assert_eq!(
        find(&rows, "owner", &a).unwrap().loans[0]
            .returned
            .as_deref(),
        Some("2026-03-04")
    );
    assert!(rows.iter().all(|r| r.revision == 3));
}

#[test]
fn a_box_cannot_close_before_a_previously_returned_component() {
    let mut rows = inventory();
    let [a, b] = ["a", "b"].map(|s| s.repeat(64));
    lend(&mut rows, "owner", &a, 1, loan(), 2).unwrap();
    give_back(&mut rows, "owner", &b, 2, "2026-03-04".into(), 3).unwrap();
    let before = rows.clone();
    assert!(give_back(&mut rows, "owner", &a, 2, "2026-03-03".into(), 4).is_err());
    assert_eq!(rows, before);
}

#[test]
fn a_missing_component_prevents_lending_the_whole_box() {
    let mut rows = inventory();
    rows[2].item.status = Some("lost");
    let before = rows.clone();
    assert!(lend(&mut rows, "owner", &"a".repeat(64), 1, loan(), 2).is_err());
    assert_eq!(rows, before);
}

#[test]
fn a_loaned_copy_must_be_returned_before_selling_it() {
    let mut rows = inventory();
    let a = "a".repeat(64);
    let mut item = rows[0].item.clone();
    lend(&mut rows, "owner", &a, 1, loan(), 2).unwrap();
    let before = rows.clone();
    item.status = Some("sold");
    assert!(put(&mut rows, "owner", &a, 2, item, 3).is_err());
    assert_eq!(rows, before);
}

#[test]
fn a_new_loan_cannot_overlap_a_closed_component_loan() {
    let mut rows = inventory();
    let [a, b] = ["a", "b"].map(|s| s.repeat(64));
    lend(&mut rows, "owner", &b, 1, loan(), 2).unwrap();
    give_back(&mut rows, "owner", &b, 2, "2026-03-03".into(), 3).unwrap();
    let before = rows.clone();
    assert!(lend(&mut rows, "owner", &a, 1, loan(), 4).is_err());
    assert_eq!(rows, before);
    let next = Loan {
        started: "2026-03-03".into(),
        ..loan()
    };
    lend(&mut rows, "owner", &a, 1, next, 4).unwrap();
}

#[test]
fn unrelated_or_absent_copies_are_not_related_to_themselves_in_another_account() {
    let rows = inventory();
    let a = "a".repeat(64);
    assert!(related(&rows, "owner", &a, &a));
    assert!(!related(&rows, "another", &a, &a));
}

#[test]
fn returning_a_legacy_loan_preserves_other_ungrouped_history() {
    let mut rows = inventory();
    let mut closed = loan();
    closed.returned = Some("2026-03-02".into());
    let active = Loan {
        started: "2026-03-03".into(),
        ..loan()
    };
    rows[1].loans = vec![active, closed.clone()];
    validate(&rows).unwrap();
    let returned = give_back(
        &mut rows,
        "owner",
        &"b".repeat(64),
        1,
        "2026-03-04".into(),
        2,
    )
    .unwrap();
    assert_eq!(returned.loans[0].returned.as_deref(), Some("2026-03-04"));
    assert_eq!(returned.loans[1], closed);
}
