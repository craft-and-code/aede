use super::*;
use crate::{listen_later, model, store, store_lock::test_support::Directory, user::UserData};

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
