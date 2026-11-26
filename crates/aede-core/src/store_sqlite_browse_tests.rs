use super::*;
use rusqlite::StatementStatus;

#[test]
fn artist_artwork_reads_principal_folders_without_guest_releases() {
    use crate::{model::ScannedFile, store_lock::test_support::Directory, tags::RawTags};

    let directory = Directory::new("artist-artwork");
    let legacy = super::super::super::catalog_path(directory.path());
    let files = (0..513)
        .map(|index| {
            let (folder, album_artist) = if index == 0 {
                ("/music/Performer/Own".to_owned(), "Performer")
            } else {
                (format!("/music/Other/Guest {index}"), "Other")
            };
            let mut tags = RawTags::default();
            for (key, value) in [
                ("title", "Song"),
                ("album", folder.rsplit('/').next().unwrap()),
                ("artist", "Performer"),
                ("albumartist", album_artist),
            ] {
                tags.insert(key, value);
            }
            ScannedFile {
                path: format!("{folder}/song.flac"),
                tags,
                size: 1,
                mtime: 1,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalogue = crate::model::build(files, vec!["/music".into()], 42, &[]);
    super::super::super::save_catalog_only(&catalogue, &legacy).unwrap();
    super::super::migrate(directory.path()).unwrap();
    let path = super::super::super::catalog_path(directory.path());
    let reader = Reader::open(&path).unwrap().unwrap();
    let artist = catalogue
        .artists
        .iter()
        .find(|row| row.name == "Performer")
        .unwrap();
    let previous = reader
        .select_artists(
            0,
            1,
            &Selection {
                reference: Some(&artist.key),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(previous.catalog.releases.len(), 513);
    let artwork = reader.artist_artwork(&artist.key).unwrap();
    assert_eq!(artwork.artists.len(), 1);
    assert_eq!(artwork.releases.len(), 1);
    assert_eq!(artwork.releases[0].folder, "/music/Performer/Own");
    assert!(artwork.credits.is_empty());
}

#[test]
fn finding_a_late_ordinary_track_does_not_scan_other_tracks() {
    let sql = Connection::open_in_memory().unwrap();
    sql.execute_batch(SCHEMA).unwrap();
    sql.execute_batch(
        "WITH RECURSIVE sequence(id) AS (
             VALUES(0) UNION ALL SELECT id+1 FROM sequence WHERE id<1023
         )
         INSERT INTO catalog_row
         SELECT 'track',id,json_object('file_id',id,'title','Track') FROM sequence
         UNION ALL
         SELECT 'file',id,json_object('path','/music/'||id) FROM sequence;
         INSERT INTO catalog_row VALUES
           ('file',1024,json_object('path','/music/image')),
           ('track',1024,json_object('file_id',1024,'title','Track','image_member','audio.flac')),
           ('file',1025,json_object('path','/music/sacd')),
           ('track',1025,json_object('file_id',1025,'title','Track','sacd',json_object()));",
    )
    .unwrap();
    navigation::install(&sql).unwrap();

    let mut lookup = sql.prepare(ORDINARY_TRACK).unwrap();
    for (path, expected) in [
        ("/music/1023", true),
        ("/music/image", false),
        ("/music/sacd", false),
        ("/music/missing", false),
    ] {
        lookup.reset_status(StatementStatus::VmStep);
        assert_eq!(
            lookup
                .query_row([path], |row| row.get::<_, bool>(0))
                .unwrap(),
            expected
        );
        let steps = lookup.get_status(StatementStatus::VmStep);
        assert!(steps < 1024, "{path} needed {steps} SQLite instructions");
    }
}

#[test]
fn edition_grouping_precedes_pagination_and_keeps_the_preferred_cover_row() {
    use crate::{
        model::{Artist, Release, ReleaseGroup},
        store_lock::test_support::Directory,
        user::EntityRef,
    };
    let directory = Directory::new("edition-pages");
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            key: "example-artist".into(),
            name: "Example Artist".into(),
            ..Default::default()
        }],
        releases: (0..4)
            .map(|id| Release {
                id,
                title: "Example".into(),
                album_artist_id: Some(0),
                key: "example".into(),
                folder: format!("/music/{id}"),
                release_group_id: (id < 2).then_some(0),
                ..Default::default()
            })
            .collect(),
        release_groups: vec![ReleaseGroup {
            id: 0,
            release_ids: vec![0, 1],
            mbid: "example-group".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let path = super::super::super::catalog_path(directory.path());
    super::super::super::save_catalog_only(&catalog, &path).unwrap();
    super::super::migrate(directory.path()).unwrap();
    let path = super::super::super::catalog_path(directory.path());
    let reader = Reader::open(&path).unwrap().unwrap();
    let preferred = EntityRef::of(&catalog, EntityKind::Release, 1).unwrap();
    let projected = reader.album_edition_catalog().unwrap();
    assert_eq!(
        crate::user::preferred_editions::cover_overrides(
            &projected,
            std::slice::from_ref(&preferred)
        ),
        vec![(
            EntityRef::of(&catalog, EntityKind::Release, 0).unwrap(),
            preferred.clone()
        )]
    );
    let ids = reader.album_edition_representatives(&[preferred]).unwrap();
    assert_eq!(ids, vec![1, 2, 3]);
    let selection = Selection {
        edition_ids: Some(&ids),
        by_name: true,
        alphabet_index: true,
        histogram: true,
        ..Default::default()
    };
    let first = reader.select_albums(0, 1, &selection).unwrap();
    let next = reader.select_albums(1, 2, &selection).unwrap();
    assert_eq!(first.total, 3);
    assert_eq!(first.ids, vec![1]);
    assert_eq!(first.catalog.release(1).unwrap().folder, "/music/1");
    assert_eq!(next.total, 3);
    assert_eq!(next.ids, vec![2, 3]);
    assert_eq!(first.order.unwrap().alphabet.unwrap()[0].count, 3);
    assert_eq!(
        reader
            .select_albums(0, 10, &Selection::default())
            .unwrap()
            .total,
        4
    );
}

#[test]
fn sqlite_preferred_artwork_switches_between_tagged_and_cue_editions() {
    use crate::{
        cue::{FORMAT, Range},
        data_image::{Entry, Metadata},
        model::{Artist, AudioFile, Release, ReleaseGroup, Track},
        store_lock::test_support::Directory,
        tags::{AudioProperties, RawTags},
        user::{EntityRef, preferred_editions},
    };

    let member = "cue-track-01";
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            key: "example artist".into(),
            name: "Example Artist".into(),
            ..Default::default()
        }],
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/flac/track.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/cue/album.ape".into(),
                size: 1,
                properties: AudioProperties {
                    container: "ape".into(),
                    ..Default::default()
                },
                data_image: Some(Metadata {
                    filesystem: FORMAT.into(),
                    entries: vec![Entry {
                        path: member.into(),
                        size: 1,
                        tags: RawTags {
                            properties: AudioProperties {
                                codec: "ape".into(),
                                sample_rate: Some(44_100),
                                bit_depth: Some(16),
                                channels: Some(2),
                                duration_ms: Some(10_000),
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        cue: Some(Range {
                            sheet: "album.cue".into(),
                            number: 1,
                            start: 0,
                            end: 441_000,
                        }),
                    }],
                }),
                ..Default::default()
            },
        ],
        tracks: (0..2)
            .map(|id| Track {
                id,
                file_id: id,
                release_id: Some(id),
                image_member: (id == 1).then(|| member.into()),
                title: "Opening".into(),
                track_no: Some(1),
                duration_ms: Some(10_000),
                ..Default::default()
            })
            .collect(),
        releases: (0..2)
            .map(|id| Release {
                id,
                title: "Example Album".into(),
                key: "example album".into(),
                year: Some(2003),
                album_artist_id: Some(0),
                folder: if id == 0 { "/music/flac" } else { "/music/cue" }.into(),
                cover_path: Some(format!("/music/cover-{id}.jpg")),
                release_group_id: (id == 0).then_some(0),
                track_ids: vec![id],
                ..Default::default()
            })
            .collect(),
        release_groups: vec![ReleaseGroup {
            id: 0,
            mbid: "11111111-1111-4111-8111-111111111111".into(),
            release_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(catalog.cue_edition_group(&catalog.releases[1]), Some(0));
    let directory = Directory::new("cue-edition-covers");
    let path = super::super::super::catalog_path(directory.path());
    super::super::super::save_catalog_only(&catalog, &path).unwrap();
    super::super::migrate(directory.path()).unwrap();

    let refs = [0, 1].map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap());
    let mut data = crate::user::UserData::default();
    for current in [1, 0, 1] {
        preferred_editions::choose(
            &catalog,
            &mut data,
            "alice",
            &refs[0],
            Some(&refs[current]),
            1,
        )
        .unwrap();
        let current_ref = preferred_editions::selected(&catalog, &data, "alice", &refs[0])
            .unwrap()
            .unwrap();
        let reader = Reader::open(&super::super::super::catalog_path(directory.path()))
            .unwrap()
            .unwrap();
        let projection = reader.album_edition_catalog().unwrap();
        assert_eq!(
            preferred_editions::cover_overrides(&projection, std::slice::from_ref(&current_ref)),
            vec![(refs[1 - current].clone(), refs[current].clone())]
        );
        assert_eq!(
            reader
                .album_edition_representatives(&[current_ref])
                .unwrap(),
            [current as u32]
        );
    }
}
