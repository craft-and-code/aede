use super::*;
use crate::store_lock::test_support::Directory;

#[test]
fn oversized_track_titles_and_recording_fields_require_full_publication() {
    let dir = Directory::new("sqlite_patch_large_text");
    let path = dir.path().join(FILE);
    let original = super::super::tests::sample();
    save(&path, Some(&original), false).unwrap();
    let revision = previous_revision(&path, false).unwrap();
    let long = "x".repeat(MAX_BYTES + 1);
    for (kind, field) in [
        ("track", "title"),
        ("recording", "title"),
        ("recording", "key"),
    ] {
        let mut catalog = original.clone();
        match (kind, field) {
            ("track", _) => catalog.tracks[0].title.clone_from(&long),
            (_, "title") => catalog.recordings[0].title.clone_from(&long),
            _ => catalog.recordings[0].key.clone_from(&long),
        }
        assert!(
            stage(&path, &catalog, revision, revision + 1)
                .unwrap()
                .is_none(),
            "{kind}.{field} exceeds the incremental limit"
        );
    }
}

#[test]
fn patch_matches_full_publication_and_keeps_old_readers_current() {
    let dir = Directory::new("sqlite_patch");
    let path = dir.path().join(FILE);
    let mut catalog = super::super::tests::sample();
    save(&path, Some(&catalog), false).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    let id = catalog.tracks[0].recording_id;
    let title = "Zéphyr (Live)";
    catalog.scanned_at += 1;
    catalog.files[0].mtime += 7;
    catalog.files[0]
        .tags
        .insert("title".into(), vec![title.into()]);
    catalog.tracks[0].title = title.into();
    catalog.recordings[id as usize].title = title.into();
    catalog.recordings[id as usize].key = "different".into();
    let rev = reader.revision;
    let output = stage(&path, &catalog, rev, rev + 1)
        .unwrap()
        .expect("eligible edit");
    let reference = dir.path().join("reference.sqlite3");
    save(&reference, Some(&catalog), false).unwrap();
    {
        let sql = Connection::open(output.path()).unwrap();
        sql.execute("ATTACH ? AS gold", [reference.to_str().unwrap()])
            .unwrap();
        let mut tables = sql.prepare("SELECT name FROM gold.sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'track_search%' AND name!='catalog_header'").unwrap();
        for name in tables.query_map([], |r| r.get::<_, String>(0)).unwrap() {
            let name = name.unwrap();
            for (a, b) in [("main", "gold"), ("gold", "main")] {
                assert!(
                    !sql.prepare(&format!(
                        "SELECT * FROM {a}.{name} EXCEPT SELECT * FROM {b}.{name}"
                    ))
                    .unwrap()
                    .exists([])
                    .unwrap(),
                    "{name}"
                );
            }
        }
    }
    // SQLite on Windows can deny renaming an open database.
    #[cfg(windows)]
    drop(reader);
    output.publish().unwrap();
    assert_eq!(
        crate::store::to_json(&load(&path).unwrap().unwrap()),
        crate::store::to_json(&catalog)
    );
    let now = browse::Reader::open(&path).unwrap().unwrap();
    assert_eq!(now.revision, rev + 1);
    assert_eq!(now.tracks(dir.path(), 0, 10, "zephyr").unwrap().ids, [0]);
    #[cfg(not(windows))]
    assert_eq!(reader.tracks(dir.path(), 0, 10, "zephyr").unwrap().total, 0);
    assert!(stage(&path, &catalog, rev, rev + 2).is_err());
    drop(now);
    catalog.releases[0].title = "Renamed".into();
    assert!(stage(&path, &catalog, rev + 1, rev + 2).unwrap().is_none());
    crate::store::save(&catalog, &path).unwrap();
    assert_eq!(load(&path).unwrap().unwrap().releases[0].title, "Renamed");
}

#[test]
fn unchanged_scan_rebuilds_an_incomplete_search_projection() {
    let dir = Directory::new("sqlite_patch_missing_row");
    let path = dir.path().join(FILE);
    let mut catalog = super::super::tests::sample();
    save(&path, Some(&catalog), false).unwrap();
    let revision = previous_revision(&path, false).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM track_text WHERE id=0", [])
        .unwrap();
    catalog.scanned_at += 1;
    assert!(
        stage(&path, &catalog, revision, revision + 1)
            .unwrap()
            .is_none()
    );
    crate::store::save(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    assert_eq!(reader.tracks(dir.path(), 0, 10, "bleus").unwrap().ids, [0]);
}

#[test]
fn scan_repairs_missing_fts_postings_even_when_search_rows_are_present() {
    let dir = Directory::new("sqlite_patch_missing_postings");
    let path = dir.path().join(FILE);
    let mut catalog = super::super::tests::sample();
    save(&path, Some(&catalog), false).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO track_search(track_search,rowid,searchable)
         SELECT 'delete',id,searchable FROM track_text WHERE id=0",
            [],
        )
        .unwrap();
    catalog.scanned_at += 1;
    crate::store::save(&catalog, &path).unwrap();
    let reader = browse::Reader::open(&path).unwrap().unwrap();
    assert_eq!(reader.tracks(dir.path(), 0, 10, "bleus").unwrap().ids, [0]);
}

#[test]
fn unchanged_incremental_scan_rebuilds_missing_browse_totals() {
    let dir = Directory::new("sqlite_patch_missing_bins");
    let path = dir.path().join(FILE);
    let mut catalog = super::super::tests::sample();
    save(&path, Some(&catalog), false).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM browse_track_bins", [])
        .unwrap();
    catalog.scanned_at += 1;

    let revision = previous_revision(&path, false).unwrap();
    let output = stage(&path, &catalog, revision, revision + 1)
        .unwrap()
        .expect("incremental publication");
    output.publish().unwrap();
    let db = read_connection(&path).unwrap();
    let total: i64 = db
        .query_row(
            "SELECT COALESCE(sum(count),0) FROM browse_track_bins",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(total, catalog.tracks.len() as i64);
}
