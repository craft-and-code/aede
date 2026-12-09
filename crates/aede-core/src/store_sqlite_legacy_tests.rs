pub(super) const LEGACY_SCHEMA: &str = "
    CREATE TABLE catalog_header (
        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
        payload TEXT NOT NULL, revision INTEGER NOT NULL,
        scanned_at INTEGER NOT NULL, track_count INTEGER NOT NULL
    );
    CREATE TABLE catalog_row (
        kind TEXT NOT NULL, ordinal INTEGER NOT NULL, payload TEXT NOT NULL,
        PRIMARY KEY (kind, ordinal)
    ) WITHOUT ROWID;
    CREATE TABLE track_text (id INTEGER PRIMARY KEY, searchable TEXT NOT NULL);
    CREATE VIRTUAL TABLE track_search USING fts5(
        searchable, content='track_text', content_rowid='id', tokenize='trigram'
    );
";

// Malformed JSON admission tests retain the schema-1 storage vocabulary.
// Typed schema-2 constraints have independent regressions.
pub(in crate::store) fn save_fixture(path: &std::path::Path, catalog: &super::Catalog) {
    if path.exists() {
        std::fs::remove_file(path).unwrap();
    }
    let sql = super::Connection::open(path).unwrap();
    sql.execute_batch(LEGACY_SCHEMA).unwrap();
    sql.pragma_update(None, "application_id", super::APPLICATION_ID)
        .unwrap();
    sql.pragma_update(None, "user_version", 1).unwrap();
    super::write_catalog(&sql, catalog, 12345).unwrap();
    // Real schema-1 publications already carry these index names. Upgrading
    // must rebind them to typed tables in the same transaction.
    sql.execute_batch("CREATE INDEX browse_release_artist ON catalog_row(json_extract(payload,'$.album_artist_id')) WHERE kind='release';
        CREATE INDEX browse_credit_artist ON catalog_row(json_extract(payload,'$.artist_id')) WHERE kind='credit';
        CREATE INDEX browse_credit_target ON catalog_row(json_extract(payload,'$.entity_kind'),json_extract(payload,'$.entity_id')) WHERE kind='credit';
        CREATE INDEX browse_genre_target ON catalog_row(json_extract(payload,'$.entity_kind'),json_extract(payload,'$.entity_id')) WHERE kind='genre_link';
        CREATE INDEX browse_relation_artist ON catalog_row(json_extract(payload,'$.source_id')) WHERE kind='relation';
        CREATE INDEX browse_track_file ON catalog_row(json_extract(payload,'$.file_id')) WHERE kind='track';").unwrap();
}
