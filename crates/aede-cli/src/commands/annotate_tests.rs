use super::*;

#[test]
fn an_artist_alias_updates_the_existing_annotation() {
    const MBID: &str = "47cf972a-9e90-4e27-836c-df4187e0303f";
    let catalog = Catalog {
        artists: vec![aede_core::model::Artist {
            id: 0,
            name: "Performer".into(),
            key: "performer".into(),
            mbid: Some(MBID.into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let canonical = target(&["artist".into(), "Performer".into()], &catalog).unwrap();
    let alias = target(&[format!("artist:mbid:{MBID}")], &catalog).unwrap();
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &canonical, 10).loved = true;
    data.entry(LOCAL_USER, &alias, 20).loved = false;
    user::reconcile(&mut data, &catalog);
    data.forget_empty_for_catalog(&catalog).unwrap();
    assert_eq!(alias, canonical);
    assert!(data.annotations.is_empty());
}

fn split(words: &[&str]) -> (String, Vec<String>) {
    let rest: Vec<String> = words.iter().map(|w| (*w).to_string()).collect();
    let (name, labels) = split_tags(&rest);
    (name.join(" "), labels)
}

#[test]
fn a_comma_is_what_says_where_the_name_stops() {
    // The three shapes a user may reasonably type, and they must all mean
    // the same thing. Tested here rather than through the binary because
    // the fixture library cannot tell them apart: every one of them ends up
    // tagging *something*, and only the split says what was named and what
    // was labelled.
    let expected = vec!["music".to_string(), "ep".to_string(), "record".to_string()];
    assert_eq!(
        split(&["Scream", "music,ep,record"]),
        ("Scream".into(), expected.clone()),
        "commas inside one word"
    );
    assert_eq!(
        split(&["Scream", "music,", "ep,", "record"]),
        ("Scream".into(), expected.clone()),
        "a space after each comma"
    );
    assert_eq!(
        split(&["Scream", "music", ",", "ep", ",", "record"]),
        ("Scream".into(), expected),
        "a comma standing on its own"
    );
}

#[test]
fn the_shape_that_already_worked_still_means_what_it_did() {
    // `aede tag album Kind of Blue jazz` predates the list entirely. A new
    // reading that changed an old one would be a regression dressed as a
    // feature.
    assert_eq!(
        split(&["Kind", "of", "Blue", "jazz"]),
        ("Kind of Blue".into(), vec!["jazz".to_string()])
    );
    assert_eq!(
        split(&["Legion", "vinyl"]),
        ("Legion".into(), vec!["vinyl".to_string()])
    );
}

#[test]
fn a_name_alone_leaves_nothing_before_the_labels() {
    // Nothing stands before "Scream", and a target is mandatory — so the
    // caller reads the tail as the name rather than as a label with nothing
    // to put it on. That is what makes `--remove` with only a name mean
    // "every tag", and it is decided in the caller, not here: this function
    // reports the split it found and does not guess at intent.
    assert_eq!(split(&["Scream"]), ("".into(), vec!["Scream".to_string()]));
    assert_eq!(split(&[]), ("".into(), Vec::new()));
}

#[test]
fn a_trailing_comma_does_not_invent_an_empty_tag() {
    // A list typed with a trailing separator is a slip, not a request for a
    // tag whose name is nothing — and an empty tag would be invisible on
    // every screen that shows it while still matching `tag:` in a query.
    assert_eq!(
        split(&["Scream", "music,", "ep,"]),
        ("Scream".into(), vec!["music".to_string(), "ep".to_string()])
    );
    assert_eq!(
        split(&["Scream", "music,,ep"]),
        ("Scream".into(), vec!["music".to_string(), "ep".to_string()])
    );
}

#[test]
fn a_label_may_hold_a_space() {
    // "to rip again" is the example in the model's own doc comment, so it
    // had better survive a list.
    assert_eq!(
        split(&["Scream", "to rip again,", "vinyl"]),
        (
            "Scream".into(),
            vec!["to rip again".to_string(), "vinyl".to_string()]
        )
    );
}

#[test]
fn a_list_is_read_out_the_way_it_is_said() {
    assert_eq!(quoted(&["a".to_string()]), "\"a\"");
    assert_eq!(
        quoted(&["a".to_string(), "b".to_string()]),
        "\"a\" and \"b\""
    );
    assert_eq!(
        quoted(&["a".to_string(), "b".to_string(), "c".to_string()]),
        "\"a\", \"b\" and \"c\""
    );
}

#[test]
fn forgetting_history_includes_client_reports_without_counters_and_keeps_other_owners() {
    let store = super::test_support::NotesStore::new();
    let mut data = UserData::default();
    for owner in [LOCAL_USER, "other"] {
        data.scrobbles.push(user::Scrobble {
            owner: owner.into(),
            track: store.to.clone(),
            at_ms: 1000,
        });
    }
    user::save(&data, &user::user_path(&store.path)).unwrap();
    history(&store.args(&["--remove".into(), "--yes".into()])).unwrap();
    let remaining = store.data();
    assert_eq!(remaining.scrobbles.len(), 1);
    assert_eq!(remaining.scrobbles[0].owner, "other");
}

#[test]
fn note_files_preserve_the_complete_text_when_replaced_or_appended() {
    let store = super::test_support::NotesStore::new();
    let path = store.path.join("note.md");
    let target = store.to.to_token();
    for text in ["# Heading\n\nBody\n\n", "# Heading\r\n\r\nBody\r\n"] {
        std::fs::write(&path, text).unwrap();
        let args = Args::parse([
            "note".into(),
            target.clone(),
            format!("--data={}", store.path.display()),
            format!("--file={}", path.display()),
        ]);
        note(&args).unwrap();
        assert_eq!(
            store
                .data()
                .find(LOCAL_USER, &store.to)
                .unwrap()
                .note
                .as_deref(),
            Some(text)
        );
        let appended = Args::parse([
            "note".into(),
            target.clone(),
            format!("--data={}", store.path.display()),
            "--text=More\n\n".into(),
            "--append".into(),
        ]);
        note(&appended).unwrap();
        assert_eq!(
            store
                .data()
                .find(LOCAL_USER, &store.to)
                .unwrap()
                .note
                .as_deref(),
            Some(format!("{text}\n\nMore\n\n").as_str())
        );
    }
}

#[test]
fn note_copy_refuses_competing_write_actions_before_changing_the_store() {
    let store = super::test_support::NotesStore::new();
    let mut data = store.data();
    data.entry(LOCAL_USER, &store.to, 1).note = Some("Existing destination note".into());
    user::save(&data, &user::user_path(&store.path)).unwrap();
    let before = store.bytes();
    for option in [
        "--text=Do not ignore this",
        "--file=missing-note.md",
        "--append",
    ] {
        let args = Args::parse([
            "note".into(),
            store.to.to_token(),
            format!("--data={}", store.path.display()),
            format!("--from={}", store.from.to_token()),
            option.into(),
        ]);
        assert!(note(&args).is_err(), "ignored {option}");
        assert_eq!(store.bytes(), before);
    }
}

#[test]
fn empty_notes_refuse_invalid_windows_without_changing_the_store() {
    let store = super::test_support::NotesStore::new();
    user::save(&UserData::default(), &user::user_path(&store.path)).unwrap();
    let before = store.bytes();
    for option in ["--limit=0", "--offset=invalid"] {
        assert!(
            notes(&store.args(&[option.into()])).is_err(),
            "ignored {option}"
        );
        assert_eq!(store.bytes(), before);
    }
}
