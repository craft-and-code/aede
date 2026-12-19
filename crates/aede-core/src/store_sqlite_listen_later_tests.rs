use super::*;
use crate::{listen_later, model, store, store_lock::test_support::Directory, user::UserData};

#[test]
fn indexed_history_counts_distinct_pending_album_members_before_the_limit() {
    let directory = Directory::new("sqlite_listen_later_repeated_history_members");
    let mut catalog = model::build(
        ["one", "two"]
            .into_iter()
            .map(|name| {
                model::tests::track(
                    &format!("/library/Example/{name}.flac"),
                    &[("album", "Example"), ("artist", "Band")],
                    1000,
                )
            })
            .collect(),
        vec!["/library".into()],
        10,
        &[],
    );
    let release = &mut catalog.releases[0];
    let release_id = release.id;
    let [first_id, second_id] = release.track_ids.as_slice() else {
        panic!("expected two tracks");
    };
    let (first_id, second_id) = (*first_id, *second_id);
    release.track_ids.extend(std::iter::repeat_n(
        first_id,
        listen_later::MAX_ENTRY_TRACKS,
    ));
    let album = EntityRef::of(&catalog, EntityKind::Release, release_id).unwrap();
    let first = EntityRef::of(&catalog, EntityKind::Track, first_id).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, second_id).unwrap();
    let mut data = UserData::default();
    listen_later::set(&catalog, &mut data, "alice", &album, true, 1).unwrap();

    store::save_catalog_only(&catalog, &store::catalog_path(directory.path())).unwrap();
    store::sqlite::migrate(directory.path()).unwrap();
    let reader = Reader::open(&store::catalog_path(directory.path()))
        .unwrap()
        .unwrap();
    let evidence = reader
        .history_evidence(std::slice::from_ref(&first), &[], &[album])
        .unwrap();
    assert!(second.resolve(&evidence).is_some());
    listen_later::observe(
        &evidence,
        &mut data,
        "alice",
        &first,
        2,
        &[[0, 1_000_000]],
        Some(1_000_000),
    );
    let progress = listen_later::project(&evidence, &data, "alice");
    assert_eq!(progress["items"][0]["completed_tracks"], 1);
    assert_eq!(progress["items"][0]["track_count"], 2);
}

#[test]
fn projected_album_keeps_guest_discography_and_excludes_writing_only_credits() {
    let directory = Directory::new("sqlite_listen_later");
    let files = [
        ("Selected", "Guest", "Band", "Writer"),
        ("Other album", "Guest", "Guest", ""),
        ("Writing only", "Band", "Band", "Guest"),
        ("Unrelated", "Elsewhere", "Elsewhere", ""),
    ]
    .into_iter()
    .map(|(album, artist, lead, composer)| {
        model::tests::track(
            &format!("/library/{album}/01.flac"),
            &[
                ("album", album),
                ("artist", artist),
                ("albumartist", lead),
                ("composer", composer),
            ],
            1000,
        )
    })
    .collect();
    let catalog = model::build(files, vec!["/library".into()], 10, &[]);
    let picked = catalog
        .releases
        .iter()
        .find(|row| row.title == "Selected")
        .unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, picked.id).unwrap();
    let track = EntityRef::of(&catalog, EntityKind::Track, picked.track_ids[0]).unwrap();
    let mut data = UserData::default();
    listen_later::set(&catalog, &mut data, "alice", &album, true, 1).unwrap();
    listen_later::set(&catalog, &mut data, "alice", &track, true, 1).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(directory.path())).unwrap();
    store::sqlite::migrate(directory.path()).unwrap();
    let reader = Reader::open(&store::catalog_path(directory.path()))
        .unwrap()
        .unwrap();
    let projected = reader.listen_later_evidence(&[album, track]).unwrap();
    let response = listen_later::project(&projected, &data, "alice");
    assert_eq!(response, listen_later::project(&catalog, &data, "alice"));
    let artists = response["artists"].as_array().unwrap();
    assert_eq!(artists.len(), 2);
    assert!(artists.iter().all(|row| row["partial"] == true));
    assert_eq!(projected.files.len(), 1);
    assert!(
        !projected
            .releases
            .iter()
            .any(|row| row.title == "Unrelated")
    );
}

#[test]
fn label_bookmark_projects_partial_and_complete_states_without_loading_other_editions() {
    let directory = Directory::new("sqlite_listen_later_label");
    let catalog = model::build(
        ["First", "Second"]
            .into_iter()
            .map(|title| {
                model::tests::track(
                    &format!("/library/{title}/01.flac"),
                    &[("album", title), ("artist", title), ("label", "Fiction")],
                    1000,
                )
            })
            .collect(),
        vec!["/library".into()],
        10,
        &[],
    );
    let label = EntityRef::of(&catalog, EntityKind::Label, catalog.labels[0].id).unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
    let mut data = UserData::default();
    listen_later::set(&catalog, &mut data, "alice", &album, true, 1).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(directory.path())).unwrap();
    store::sqlite::migrate(directory.path()).unwrap();
    let reader = Reader::open(&store::catalog_path(directory.path()))
        .unwrap()
        .unwrap();
    let references = [album];
    let projected = reader.listen_later_evidence(&references).unwrap();
    assert_eq!(projected.releases.len(), 1);
    let response = reader
        .listen_later_projection(&references, &data, "alice")
        .unwrap();
    assert_eq!(response, listen_later::project(&catalog, &data, "alice"));
    assert_eq!(response["labels"][0]["partial"], true);
    listen_later::set(&catalog, &mut data, "alice", &label, true, 2).unwrap();
    let complete = listen_later::project(&catalog, &data, "alice");
    assert_eq!(complete["items"].as_array().unwrap().len(), 2);
    assert_eq!(complete["labels"][0]["reference"], label.to_token());
    assert_eq!(complete["labels"][0]["selected"], true);
    listen_later::set(&catalog, &mut data, "alice", &label, false, 3).unwrap();
    assert!(data.listen_later.entries.is_empty());
}
