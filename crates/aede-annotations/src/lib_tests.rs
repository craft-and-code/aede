use super::*;

#[derive(Default)]
struct Record {
    loved: bool,
    rating: Option<u8>,
    note: Option<String>,
    tags: BTreeSet<String>,
}

impl Record {
    fn apply(&mut self, edit: Edit<'_>) -> Result<Change, &'static str> {
        Fields {
            loved: &mut self.loved,
            rating: &mut self.rating,
            note: &mut self.note,
            tags: &mut self.tags,
        }
        .apply(edit)
    }
}

#[test]
fn ratings_are_bounded_and_clear_independently() {
    let mut r = Record::default();
    assert!(r.apply(Edit::Favourite(true)).unwrap().changed);
    assert!(!r.apply(Edit::Favourite(true)).unwrap().changed);
    for value in 1..=5 {
        assert!(r.apply(Edit::Rating(Some(value))).unwrap().changed);
    }
    for value in [0, 6, 255] {
        assert!(r.apply(Edit::Rating(Some(value))).is_err());
        assert_eq!(r.rating, Some(5));
    }
    assert!(r.apply(Edit::Rating(None)).unwrap().changed);
    assert!(r.loved);
    assert!(!is_empty(r.loved, r.rating, None, &r.tags));
}

#[test]
fn append_preserves_markdown_and_rejects_empty_replacements() {
    let mut r = Record::default();
    for (text, append) in [("# Heading\r\n", false), ("  text\n", true)] {
        r.apply(Edit::Note {
            text: text.into(),
            append,
        })
        .unwrap();
    }
    assert!(
        r.apply(Edit::Note {
            text: "  ".into(),
            append: false
        })
        .is_err()
    );
    assert_eq!(r.note.as_deref(), Some("# Heading\r\n\n\n  text\n"));
    assert!(r.apply(Edit::ClearNote).unwrap().changed);
    assert!(!r.apply(Edit::ClearNote).unwrap().changed);
}

#[test]
fn only_actual_tag_changes_are_reported_and_bulk_edits_are_atomic() {
    let mut r = Record::default();
    let labels = labels_of(&["rare, ".into(), "to read, rare, ".into()]);
    let added = r
        .apply(Edit::Tags {
            labels: &labels,
            remove: false,
        })
        .unwrap();
    assert_eq!(added.labels, ["rare", "to read"]);
    for invalid in [vec![], vec!["rare".into(), " ".into()]] {
        assert!(
            r.apply(Edit::Tags {
                labels: &invalid,
                remove: true
            })
            .is_err()
        );
    }
    assert_eq!(
        r.apply(Edit::Tags {
            labels: &labels[..1],
            remove: true
        })
        .unwrap()
        .labels,
        ["rare"]
    );
    assert_eq!(r.apply(Edit::ClearTags).unwrap().labels, ["to read"]);
    assert!(is_empty(false, None, Some(" "), &r.tags));
}

#[test]
fn updates_never_predate_creation_or_an_earlier_write() {
    assert_eq!(updated_at(10, 8, 7), 10);
    assert_eq!(updated_at(10, 16, 11), 16);
    assert_eq!(updated_at(10, 16, 25), 25);
}
