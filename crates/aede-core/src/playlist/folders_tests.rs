use super::*;

fn shared_folder_catalog(editions: &[(&str, &str)]) -> (Catalog, PathBuf) {
    let directory = crate::store_lock::test_support::Directory::new("discography-scope");
    let root = directory.path().to_str().unwrap().to_owned();
    let folder = directory.path().join("Shared");
    let files = editions
        .iter()
        .map(|&(artist, album)| {
            let path = folder.join(album).join("01.flac");
            crate::model::tests::track(
                path.to_str().unwrap(),
                &[("album", album), ("albumartist", artist)],
                1000,
            )
        })
        .collect();
    (crate::model::build(files, vec![root], 0, &[]), folder)
}

#[test]
fn scoped_album_selection_cannot_publish_an_incomplete_artist_playlist() {
    let (catalog, folder) =
        shared_folder_catalog(&[("One", "First"), ("One", "Second"), ("Two", "Third")]);
    let first_artist: Vec<_> = catalog
        .releases
        .iter()
        .filter(|r| r.title != "Third")
        .map(|r| r.folder.clone())
        .collect();
    for scope in [&first_artist[..1], first_artist.as_slice()] {
        assert_eq!(albums(&catalog, scope).len(), scope.len());
        assert!(discographies(&catalog, scope).is_empty());
    }

    let all: Vec<_> = catalog.releases.iter().map(|r| r.folder.clone()).collect();
    let complete = discographies(&catalog, &[]);
    assert_eq!(complete[&folder].len(), 3);
    assert_eq!(discographies(&catalog, &all), complete);
    assert_eq!(
        publication(&catalog, catalog.releases[0].id, PublicationScope::Artist).unwrap(),
        complete
    );
}

#[test]
fn artist_playlists_put_both_missing_and_legacy_zero_years_after_dated_editions() {
    let (mut catalog, folder) = shared_folder_catalog(&[
        ("One", "A Undated"),
        ("One", "B Legacy"),
        ("One", "C Recent"),
        ("One", "D Early"),
    ]);
    for release in &mut catalog.releases {
        release.year = match release.title.as_str() {
            "B Legacy" => Some(0),
            "C Recent" => Some(2020),
            "D Early" => Some(1995),
            _ => None,
        };
    }
    let selected = discographies(&catalog, &[]);
    let titles: Vec<_> = selected[&folder]
        .iter()
        .map(|&id| {
            let track = catalog.track(id).unwrap();
            catalog
                .release(track.release_id.unwrap())
                .unwrap()
                .title
                .as_str()
        })
        .collect();
    assert_eq!(titles, ["D Early", "C Recent", "A Undated", "B Legacy"]);
}

#[test]
fn artists_sharing_a_parent_folder_do_not_overwrite_each_others_playlists() {
    let files = [("One", "A1"), ("One", "A2"), ("Two", "B1"), ("Two", "B2")]
        .into_iter()
        .map(|(artist, album)| crate::model::ScannedFile {
            path: format!("/music/Mixed/{album}/01.flac"),
            size: 1,
            mtime: 0,
            tags: crate::tags::RawTags {
                fields: [
                    ("album".into(), vec![album.into()]),
                    ("artist".into(), vec![artist.into()]),
                    ("albumartist".into(), vec![artist.into()]),
                ]
                .into(),
                ..Default::default()
            },
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        })
        .collect();
    let catalog = crate::model::build(files, vec!["/music".into()], 0, &[]);
    let wanted = render_folders(&catalog, discographies(&catalog, &[]), Style::Simple).unwrap();
    assert_eq!(
        wanted.len(),
        1,
        "one physical folder has only one output path"
    );
    assert_eq!(wanted[0].1.lines().count(), 4);
}

#[test]
fn releases_in_the_same_folder_share_one_complete_playlist() {
    let catalog = crate::model::build(
        vec![
            crate::model::ScannedFile {
                path: "/music/Album/01.flac".into(),
                size: 1,
                mtime: 1,
                tags: crate::tags::RawTags {
                    fields: [("album".into(), vec!["First album".into()])].into(),
                    ..Default::default()
                },
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            },
            crate::model::ScannedFile {
                path: "/music/Album/02.flac".into(),
                size: 1,
                mtime: 1,
                tags: crate::tags::RawTags {
                    fields: [("album".into(), vec!["Second album".into()])].into(),
                    ..Default::default()
                },
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            },
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    assert_eq!(catalog.releases.len(), 2);
    let wanted = render_folders(&catalog, albums(&catalog, &[]), Style::Simple).unwrap();
    assert_eq!(wanted.len(), 1);
    assert_eq!(
        wanted[0].1.lines().collect::<Vec<_>>(),
        ["01.flac", "02.flac"]
    );
}

#[test]
fn an_artist_playlist_cannot_take_another_artists_album_destination() {
    let files = [
        ("/music/Shared/01.flac", "Solo", "Album at parent"),
        ("/music/Shared/First/01.flac", "Band", "First"),
        ("/music/Shared/Second/01.flac", "Band", "Second"),
    ]
    .into_iter()
    .map(|(path, artist, album)| {
        let mut tags = crate::tags::RawTags::default();
        tags.insert("album", album);
        tags.insert("artist", artist);
        tags.insert("albumartist", artist);
        crate::model::ScannedFile {
            path: path.into(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    })
    .collect();
    let catalog = crate::model::build(files, vec!["/music".into()], 0, &[]);
    let first = catalog
        .releases
        .iter()
        .find(|row| row.title == "First")
        .unwrap();
    let shared = PathBuf::from("/music/Shared");
    assert!(albums(&catalog, &[]).contains_key(&shared));

    assert!(
        !discographies(&catalog, &[]).contains_key(&shared),
        "a discography would overwrite the album's playlist"
    );
    assert!(
        discographies(&catalog, std::slice::from_ref(&first.folder)).is_empty(),
        "a scope narrowed to one of the band albums must still protect the parent album"
    );
    let both = publication(&catalog, first.id, PublicationScope::Both).unwrap();
    assert_eq!(
        both.keys().map(PathBuf::as_path).collect::<Vec<_>>(),
        [std::path::Path::new(&first.folder)]
    );
    assert!(publication(&catalog, first.id, PublicationScope::Artist).is_err());
}
