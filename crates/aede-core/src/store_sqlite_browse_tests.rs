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
