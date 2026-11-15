use super::*;
use rusqlite::StatementStatus;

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
