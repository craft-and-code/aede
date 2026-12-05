use super::*;
use crate::user::{self, EntityRef, UserData};

#[test]
fn album_omissions_are_owner_scoped_reversible_and_allow_explicit_tracks() {
    let track = EntityRef::parse_token("track:/music/01.flac").unwrap();
    let other = EntityRef::parse_token("track:/other/01.flac").unwrap();
    let mut data = UserData::default();
    data.entry("alice", &track, 1).album_hidden = true;
    assert!(!data.annotations[0].is_empty());
    let round_trip = user::from_json(&user::to_json(&data)).unwrap();
    let selected = AlbumSelection::new(&round_trip, "alice");
    assert!(!selected.includes(&track, None));
    assert!(selected.includes(&track, Some(&track)));
    assert!(selected.includes(&other, None));
    assert!(AlbumSelection::new(&round_trip, "bob").includes(&track, None));
    data.entry("alice", &track, 2).album_hidden = false;
    assert!(data.annotations[0].is_empty());
    assert!(AlbumSelection::new(&data, "alice").includes(&track, None));
}

#[test]
fn malformed_omissions_are_refused_and_legacy_annotations_remain_visible() {
    for target in ["track:/music/01.flac", "release:/music"] {
        for value in ["null", "1", "\"true\"", "[]", "{}", "true"] {
            let raw = format!(
                r#"{{"format_version":3,"annotations":[{{"target":"{target}","album_hidden":{value}}}]}}"#
            );
            let result = user::from_json(&crate::json::parse(&raw).unwrap());
            assert_eq!(
                result.is_ok(),
                target.starts_with("track:") && value == "true",
                "{raw}"
            );
        }
    }
    let legacy = crate::json::parse(
        r#"{"format_version":3,"annotations":[{"target":"track:/music/01.flac","loved":true}]}"#,
    )
    .unwrap();
    assert!(!user::from_json(&legacy).unwrap().annotations[0].album_hidden);
}

#[test]
fn m0_audit_album_omissions_keep_first_exact_annotation_precedence() {
    use crate::user::{Annotation, LOCAL_USER};
    use crate::{model, query, store};

    let built = model::build(
        vec![
            model::tests::track(
                "/music/0.flac",
                &[("artist", "Player"), ("title", "First")],
                1000,
            ),
            model::tests::track(
                "/music/1.flac",
                &[("artist", "Player"), ("title", "Second")],
                1000,
            ),
        ],
        vec!["/music".into()],
        42,
        &[],
    );
    let raw = store::to_json(&built);
    let json = store::from_json(&raw).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("playlist_first_annotation");
    let path = directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&built, &path).unwrap();
    let before_sqlite = std::fs::read(&path).unwrap();
    let sqlite = store::load_catalog_only(&path).unwrap().unwrap();
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        let first = EntityRef::of(catalog, model::EntityKind::Track, 0).unwrap();
        let second = EntityRef::of(catalog, model::EntityKind::Track, 1).unwrap();
        for first_hidden in [false, true] {
            let annotation = |owner: &str, target: &EntityRef, hidden, note: &str| Annotation {
                owner: owner.into(),
                target: target.clone(),
                album_hidden: hidden,
                note: Some(note.into()),
                created_at: 1,
                updated_at: 2,
                ..Default::default()
            };
            let original = UserData {
                annotations: vec![
                    annotation("other", &first, !first_hidden, "other owner comes first"),
                    annotation(LOCAL_USER, &first, first_hidden, "first exact note"),
                    annotation(LOCAL_USER, &first, !first_hidden, "retained duplicate note"),
                    annotation("other", &second, true, "other owner's omission"),
                ],
                ..Default::default()
            };
            let private = user::to_json(&original);
            let mut data = user::from_json(&private).unwrap();
            assert_eq!(
                user::to_json(&data),
                private,
                "duplicates are valid retained data"
            );
            user::reconcile(&mut data, catalog);
            assert_eq!(data.annotations, original.annotations);
            assert_eq!(
                data.find(LOCAL_USER, &first).unwrap().album_hidden,
                first_hidden
            );
            let snapshot = user::to_json(&data);
            let context = query::Context::new(catalog, &data, LOCAL_USER);
            let visible = query::run(&query::parse("track.album_hidden:false").unwrap(), &context);
            assert_eq!(visible, if first_hidden { vec![1] } else { vec![0, 1] });
            let selection = AlbumSelection::new(&data, LOCAL_USER);
            let mut actual = vec![0, 1, 0];
            selection.retain_tracks(catalog, &mut actual);
            let expected = if first_hidden { vec![1] } else { vec![0, 1, 0] };
            if actual != expected {
                failures.push(format!("{phase}, first_hidden={first_hidden}: bulk selection {actual:?}, expected {expected:?}"));
            }
            if selection.includes(&first, None) == first_hidden {
                failures.push(format!("{phase}, first_hidden={first_hidden}: includes disagrees with the first exact annotation"));
            }
            assert!(
                selection.includes(&first, Some(&first)),
                "an explicit row stays playable"
            );
            assert!(
                selection.includes(&second, None),
                "another owner cannot omit this track"
            );
            let other = AlbumSelection::new(&data, "other");
            assert_eq!(other.includes(&first, None), first_hidden);
            assert!(!other.includes(&second, None));
            assert_eq!(
                user::to_json(&data),
                snapshot,
                "no evidence is merged, dropped or rewritten"
            );
            assert_eq!(store::to_json(catalog), raw);
        }
    }
    assert_eq!(std::fs::read(path).unwrap(), before_sqlite);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
