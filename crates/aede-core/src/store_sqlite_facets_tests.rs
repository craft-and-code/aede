use super::{ARTIST_GENRE_INDEX, Connection, FACET_INDEXES, INDEXES, params};
use crate::store::sqlite::SCHEMA;
use rusqlite::{Batch, StatementStatus, fallible_iterator::FallibleIterator};

#[test]
fn building_facets_without_composers_does_not_rescan_all_credits_per_track() {
    let smaller = facet_build_steps(64);
    let larger = facet_build_steps(128);
    assert!(
        larger < smaller * 3,
        "doubling the catalogue increased SQLite work from {smaller} to {larger} steps"
    );
}

fn facet_build_steps(tracks: i64) -> i32 {
    let sql = Connection::open_in_memory().unwrap();
    // Query-cost fixtures deliberately omit the rest of the graph.
    sql.pragma_update(None, "foreign_keys", false).unwrap();
    sql.execute_batch(SCHEMA).unwrap();
    sql.execute(
        "WITH RECURSIVE sequence(id) AS (
             VALUES(0) UNION ALL SELECT id+1 FROM sequence WHERE id+1 < ?1
         )
         INSERT INTO catalog_row
         SELECT 'credit',id,json_object('entity_kind','track','entity_id',id,
                                        'role','performer','artist_id',id,'source','tags') FROM sequence
         UNION ALL
         SELECT 'track',id,json_object('file_id',id,'title','Track','release_id',0,'recording_id',id) FROM sequence
         UNION ALL
         SELECT 'recording',id,json_object('title','Recording','key','recording','work_ids',json_array(id)) FROM sequence",
        params![tracks],
    )
    .unwrap();
    sql.execute_batch(INDEXES).unwrap();

    sqlite_steps(&sql, FACET_INDEXES)
}

#[test]
fn building_artist_genres_skips_track_genres_and_preserves_release_genres() {
    let without_track_genres = artist_genre_build_steps(0);
    let with_track_genres = artist_genre_build_steps(1024);
    assert!(
        with_track_genres < without_track_genres * 2,
        "adding unrelated track genres increased SQLite work from {without_track_genres} \
         to {with_track_genres} steps"
    );
}

fn artist_genre_build_steps(track_genres: i64) -> i32 {
    let sql = Connection::open_in_memory().unwrap();
    // Query-cost fixtures deliberately omit the rest of the graph.
    sql.pragma_update(None, "foreign_keys", false).unwrap();
    sql.execute_batch(SCHEMA).unwrap();
    sql.execute_batch(INDEXES).unwrap();
    sql.execute_batch(FACET_INDEXES).unwrap();
    sql.execute_batch(
        "INSERT INTO browse_artist_release VALUES (7,0),(8,0);
         INSERT INTO catalog_row VALUES
           ('genre_link',0,json_object('entity_kind','release','entity_id',0,'genre_id',2));",
    )
    .unwrap();
    sql.execute(
        "WITH RECURSIVE sequence(id) AS (
             SELECT 0 WHERE ?1>0 UNION ALL SELECT id+1 FROM sequence WHERE id+1 < ?1
         )
         INSERT INTO catalog_row
         SELECT 'genre_link', id+1, json_object('entity_kind','track','entity_id',id,'genre_id',9)
         FROM sequence",
        params![track_genres],
    )
    .unwrap();

    let steps = sqlite_steps(&sql, ARTIST_GENRE_INDEX);
    let rows = sql
        .prepare("SELECT genre,artist FROM browse_artist_genre ORDER BY artist")
        .unwrap()
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows, [(2, 7), (2, 8)]);
    steps
}

fn sqlite_steps(sql: &Connection, statements: &str) -> i32 {
    let mut batch = Batch::new(sql, statements);
    let mut steps = 0;
    while let Some(mut statement) = batch.next().unwrap() {
        statement.execute([]).unwrap();
        steps += statement.get_status(StatementStatus::VmStep);
    }
    steps
}
