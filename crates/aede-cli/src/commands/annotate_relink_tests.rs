use super::super::test_support::NotesStore;
use super::*;

#[test]
fn m25_queue_recovery_cli_reports_queue_only_waiting_and_relink_summaries() {
    let store = NotesStore::new();
    let mut data = UserData::default();
    for owner in [LOCAL_USER, "other"] {
        data.set_client_queue(user::ClientQueue {
            owner: owner.into(),
            tracks: vec![store.from.clone(), store.from.clone()],
            current: Some(store.from.clone()),
            position_ms: 1234,
            changed_by: "Example Client".into(),
            updated_at: 1_700_000_000,
        })
        .unwrap();
    }
    user::save(&data, &user::user_path(&store.path)).unwrap();
    let before = store.bytes();
    let other = data.client_queue("other").unwrap().clone();
    let mut failures = Vec::new();
    let mut inspect = |mode: &str, format: &str, output: &std::path::Path| {
        let text = std::fs::read_to_string(output).unwrap();
        if format == "json" {
            let document = aede_core::json::parse(&text).unwrap();
            let row = if mode == "waiting" {
                let rows = document.as_arr().unwrap();
                assert_eq!(rows.len(), 1, "another owner's queue must stay private");
                assert_eq!(rows[0].field_str("reference"), Some(store.from.to_token()));
                &rows[0]
            } else {
                &document
            };
            for name in [
                "annotations",
                "plays",
                "counts",
                "relations",
                "playlists",
                "scrobbles",
            ] {
                assert_eq!(row.field_u64(name), Some(0), "queue-only {mode}/{name}");
            }
            if row.field_u64("client_queues") != Some(1) {
                failures.push(format!("{mode}/{format}: missing queue count: {text}"));
            }
        } else {
            let mut lines = text.lines();
            let header: Vec<_> = lines.next().unwrap().split(',').collect();
            let row: Vec<_> = lines.next().unwrap().split(',').collect();
            assert!(lines.next().is_none());
            let count = header
                .iter()
                .position(|name| *name == "client_queues")
                .and_then(|at| row.get(at))
                .copied();
            if count != Some("1") {
                failures.push(format!("{mode}/{format}: missing queue count: {text}"));
            }
        }
    };
    for (mode, operation) in [
        ("waiting", vec!["--waiting".into()]),
        (
            "preview",
            vec![
                format!("--relink={}", store.from.to_token()),
                format!("--to={}", store.to.to_token()),
                "--dry-run".into(),
            ],
        ),
    ] {
        for format in ["json", "csv"] {
            let output = store.path.join(format!("{mode}.{format}"));
            let mut options = operation.clone();
            options.extend([
                format!("--{format}"),
                format!("--output={}", output.display()),
            ]);
            if format == "csv" {
                options.push("--separator=,".into());
            }
            notes(&store.args(&options)).unwrap();
            inspect(mode, format, &output);
            assert_eq!(
                store.bytes(),
                before,
                "waiting and previews must not rewrite the queue"
            );
        }
    }
    let output = store.path.join("applied.json");
    notes(&store.args(&[
        format!("--relink={}", store.from.to_token()),
        format!("--to={}", store.to.to_token()),
        "--json".into(),
        format!("--output={}", output.display()),
    ]))
    .unwrap();
    inspect("applied", "json", &output);
    let moved = store.data();
    let queue = moved.client_queue(LOCAL_USER).unwrap();
    assert_eq!(queue.tracks, vec![store.to.clone(), store.to.clone()]);
    assert_eq!(queue.current, Some(store.to.clone()));
    assert_eq!(queue.position_ms, 1234);
    assert_eq!(moved.client_queue("other"), Some(&other));
    assert!(moved.plays.is_empty() && moved.counts.is_empty());
    let id = moved.relinks[0].id;
    let applied = store.bytes();
    let output = store.path.join("undo-preview.csv");
    notes(&store.args(&[
        format!("--undo-relink={id}"),
        "--dry-run".into(),
        "--csv".into(),
        "--separator=,".into(),
        format!("--output={}", output.display()),
    ]))
    .unwrap();
    inspect("undo-preview", "csv", &output);
    assert_eq!(store.bytes(), applied);
    let output = store.path.join("undone.json");
    notes(&store.args(&[
        format!("--undo-relink={id}"),
        "--json".into(),
        format!("--output={}", output.display()),
    ]))
    .unwrap();
    inspect("undone", "json", &output);
    assert_eq!(store.data().client_queues, data.client_queues);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn notes_relink_preview_apply_and_undo_preserve_user_words() {
    let store = NotesStore::new();
    let options = [
        format!("--relink={}", store.from.to_token()),
        format!("--to={}", store.to.to_token()),
    ];
    let before = store.bytes();
    let mut preview = options.to_vec();
    preview.push("--dry-run".into());
    notes(&store.args(&preview)).unwrap();
    assert_eq!(store.bytes(), before);
    notes(&store.args(&options)).unwrap();
    let moved = store.data();
    assert_eq!(
        moved.find(LOCAL_USER, &store.to).unwrap().note.as_deref(),
        Some("original wording\n\n")
    );
    let id = moved.relinks[0].id;
    let before = store.bytes();
    notes(&store.args(&[format!("--undo-relink={id}"), "--dry-run".into()])).unwrap();
    assert_eq!(store.bytes(), before);
    notes(&store.args(&[format!("--undo-relink={id}")])).unwrap();
    assert_eq!(
        store
            .data()
            .find(LOCAL_USER, &store.from)
            .unwrap()
            .note
            .as_deref(),
        Some("original wording\n\n")
    );
    assert!(store.data().find(LOCAL_USER, &store.to).is_none());
}

#[test]
fn notes_relink_conflicts_leave_the_persisted_file_unchanged() {
    let store = NotesStore::new();
    let mut data = store.data();
    data.entry(LOCAL_USER, &store.to, 2).loved = true;
    user::save(&data, &user::user_path(&store.path)).unwrap();
    let before = store.bytes();
    assert!(
        notes(&store.args(&[
            format!("--relink={}", store.from.to_token()),
            format!("--to={}", store.to.to_token())
        ]))
        .is_err()
    );
    assert_eq!(store.bytes(), before);
}

#[test]
fn waiting_lists_history_only_and_relationship_references_for_one_owner() {
    let store = NotesStore::new();
    let catalog = store::load(&store::catalog_path(&store.path))
        .unwrap()
        .unwrap();
    let mut data = UserData::default();
    data.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track: store.from.clone(),
        at: 1,
        ms_played: 100,
        completed: true,
    });
    let relation_source = EntityRef::new(EntityKind::Release, "artist|missing album|/old");
    let relation = aede_core::graph::RelationRef {
        source: relation_source.clone(),
        target: store.to.clone(),
        kind: "contains".into(),
        provenance: "tags".into(),
        source_id: None,
    };
    data.relation_entry(LOCAL_USER, &relation, 1)
        .tags
        .extend(["Récupérer".into(), "🎵".into()]);
    let tagged_artist = EntityRef::new(EntityKind::Artist, "unavailable artist");
    data.entry(LOCAL_USER, &tagged_artist, 1)
        .tags
        .insert("?".into());
    data.entry(
        "other",
        &EntityRef::new(EntityKind::Artist, "other artist"),
        1,
    )
    .note = Some("private".into());
    let rows = waiting_references(&catalog, &data, LOCAL_USER, None);
    assert_eq!(rows.len(), 3);
    let history = rows.iter().find(|row| row.reference == store.from).unwrap();
    assert_eq!(history.annotations, 0);
    assert_eq!(history.plays, 1);
    assert_eq!(history.counts, 1);
    assert_eq!(
        rows.iter()
            .find(|row| row.reference == relation_source)
            .unwrap()
            .relations,
        1
    );
    for (tag, expected) in [
        ("recuperer", &relation_source),
        ("🎵", &relation_source),
        ("?", &tagged_artist),
    ] {
        let filtered = waiting_references(&catalog, &data, LOCAL_USER, Some(tag));
        assert_eq!(filtered.len(), 1, "{tag}");
        assert_eq!(&filtered[0].reference, expected, "{tag}");
    }
    for tag in ["!", " "] {
        assert!(waiting_references(&catalog, &data, LOCAL_USER, Some(tag)).is_empty());
    }
    assert!(waiting_references(&catalog, &data, "unrelated", None).is_empty());
    user::save(&data, &user::user_path(&store.path)).unwrap();
    let before = store.bytes();
    notes(&store.args(&["--waiting".into(), "--json".into()])).unwrap();
    assert_eq!(store.bytes(), before);
}

#[test]
fn waiting_includes_private_playlist_and_client_listen_references() {
    let store = NotesStore::new();
    let catalog = store::load(&store::catalog_path(&store.path))
        .unwrap()
        .unwrap();
    let mut data = UserData::default();
    data.playlists.push(user::Playlist {
        id: format!("playlist-{}", "a".repeat(64)),
        owner: LOCAL_USER.into(),
        name: "Waiting".into(),
        comment: None,
        tracks: vec![store.from.clone(), store.from.clone()],
        created_at: 1,
        updated_at: 1,
    });
    data.scrobbles.push(user::Scrobble {
        owner: LOCAL_USER.into(),
        track: store.from.clone(),
        at_ms: 1000,
    });
    data.scrobbles.push(user::Scrobble {
        owner: "other".into(),
        track: EntityRef::new(EntityKind::Track, "/private/missing.flac"),
        at_ms: 1000,
    });
    let rows = waiting_references(&catalog, &data, LOCAL_USER, None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reference, store.from);
    assert_eq!(rows[0].playlists, 1);
    assert_eq!(rows[0].scrobbles, 1);
    assert!(waiting_references(&catalog, &data, LOCAL_USER, Some("tag")).is_empty());

    data.entry(LOCAL_USER, &store.from, 1)
        .tags
        .insert("tag".into());
    data.entry("other", &store.from, 1)
        .tags
        .insert("tag".into());
    let relation = aede_core::graph::RelationRef {
        source: store.from.clone(),
        target: store.from.clone(),
        kind: "related".into(),
        provenance: "manual".into(),
        source_id: None,
    };
    data.relation_entry(LOCAL_USER, &relation, 1).note = Some("Both endpoints".into());
    let filtered = waiting_references(&catalog, &data, LOCAL_USER, Some("tag"));
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].reference, store.from);
    assert_eq!(filtered[0].annotations, 1);
    assert_eq!(filtered[0].relations, 1);
    assert_eq!(filtered[0].playlists, 1);
    assert_eq!(filtered[0].scrobbles, 1);
}

#[test]
fn relink_destination_accepts_a_unique_name_or_an_exact_reference() {
    let store = NotesStore::new();
    let mut catalog = store::load(&store::catalog_path(&store.path))
        .unwrap()
        .unwrap();
    catalog.tracks[0].title = "One Track".into();
    assert_eq!(
        relink_destination("track:One Track", &catalog).unwrap(),
        store.to
    );
    assert_eq!(
        relink_destination(&store.to.to_token(), &catalog).unwrap(),
        store.to
    );
    let mut other = catalog.tracks[0].clone();
    other.id = 1;
    let mut file = catalog.files[0].clone();
    file.id = 1;
    file.path = "/other/a.flac".into();
    other.file_id = 1;
    catalog.tracks.push(other);
    catalog.files.push(file);
    assert!(relink_destination("track:One Track", &catalog).is_err());
    assert!(relink_destination("One Track", &catalog).is_err());
}

#[test]
fn notes_refuses_incompatible_operations_and_unused_options() {
    for options in [
        vec![
            "--relink=track:/old/a.flac",
            "--to=track:/new/a.flac",
            "--export",
        ],
        vec!["--to=track:/new/a.flac"],
        vec!["--dry-run"],
        vec![
            "--relink=track:/old/a.flac",
            "--to=track:/new/a.flac",
            "--tag=vinyl",
        ],
        vec!["--relinks", "--waiting"],
        vec![
            "--relink=track:/old/a.flac",
            "--to=track:/new/a.flac",
            "--json",
            "--csv",
        ],
        vec!["--output=/unused.txt"],
        vec!["--export", "--tag=vinyl"],
        vec!["--import=/unused.json", "--json"],
        vec!["--relinks", "--tag=vinyl"],
        vec!["--waiting", "--search=word"],
        vec!["--relinks", "--search=word"],
        vec![
            "--relink=track:/old/a.flac",
            "--to=track:/new/a.flac",
            "--csv",
            "--separator=too-long",
        ],
    ] {
        let args = Args::parse(
            ["notes".to_string()]
                .into_iter()
                .chain(options.into_iter().map(str::to_string)),
        );
        assert!(validate_notes_options(&args).is_err());
    }
}
