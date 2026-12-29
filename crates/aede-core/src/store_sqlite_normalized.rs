//! Transactional upgrade of the catalogue alone; independent JSON stores stay separate.
use super::*;

pub(crate) fn validate(sql: &Connection) -> Result<(), StoreError> {
    if sql.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(StoreError::Invalid("catalogue foreign key violation"));
    }
    let check: String = sql.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(StoreError::Invalid("catalogue integrity check failed"));
    }
    Ok(())
}

/// The writer lock is held by the caller. SQLite also excludes external writers.
pub(super) fn upgrade(path: &Path) -> Result<bool, StoreError> {
    let reader = match read_connection(path) {
        Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)))
            if code.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK =>
        {
            recover_rollback(path)?;
            read_connection(path)?
        }
        result => result?,
    };
    let version: u32 = reader.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version == SCHEMA_VERSION {
        return Ok(false);
    }
    drop(reader);
    let mut sql = connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    sql.pragma_update(None, "foreign_keys", true)?;
    let transaction = sql.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Another writer may have upgraded while we were acquiring the SQLite lock.
    if transaction.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))?
        == SCHEMA_VERSION
    {
        return Ok(false);
    }
    let catalog = load_on(&transaction)?;
    // Refuse unknown row families, rather than silently dropping future data.
    let unknown: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM catalog_row WHERE kind NOT IN
         ('file','artist','release','release_group','track','recording','work','label','genre','credit','relation','genre_link','analysis'))",
        [], |r| r.get(0),
    )?;
    if unknown {
        return Err(StoreError::Invalid("unknown legacy catalogue row kind"));
    }
    backup(path)?;
    transaction.execute_batch(
        "ALTER TABLE catalog_row RENAME TO legacy_catalog_row;
         DROP INDEX IF EXISTS browse_release_artist;
         DROP INDEX IF EXISTS browse_credit_artist;
         DROP INDEX IF EXISTS browse_credit_target;
         DROP INDEX IF EXISTS browse_genre_target;
         DROP INDEX IF EXISTS browse_relation_artist;
         DROP INDEX IF EXISTS browse_track_file;
         DROP TABLE IF EXISTS track_search;
         DROP TABLE IF EXISTS track_text;",
    )?;
    transaction.execute_batch(SCHEMA)?;
    if let Some(catalog) = &catalog {
        let mut insert = transaction.prepare("INSERT INTO catalog_row VALUES(?,?,?)")?;
        let mut original = transaction
            .prepare("SELECT payload FROM legacy_catalog_row WHERE kind=? AND ordinal=?")?;
        super::super::visit_tables(catalog, |kind, rows| {
            for (ordinal, canonical) in rows.enumerate() {
                let original: Option<String> = original
                    .query_row(params![kind, sql_count(ordinal)?], |r| r.get(0))
                    .optional()?;
                // Canonical fields fill legacy defaults, while unknown metadata survives.
                let mut row = original
                    .as_deref()
                    .map(json::parse)
                    .transpose()
                    .map_err(StoreError::Parse)?
                    .unwrap_or_else(Json::obj);
                let Json::Obj(fields) = canonical else {
                    return Err(StoreError::Invalid("invalid catalogue row"));
                };
                for (key, value) in fields {
                    row.set(&key, value);
                }
                insert.execute(params![kind, sql_count(ordinal)?, row.to_string_compact()])?;
            }
            Ok::<_, StoreError>(())
        })?;
    }
    transaction.execute_batch(
        "DROP TABLE legacy_catalog_row;
         DROP TABLE IF EXISTS browse_label_release;
         DROP TABLE IF EXISTS browse_artist_release;
         DROP TABLE IF EXISTS browse_composer_release;
         DROP TABLE IF EXISTS browse_principal_artist;
         DROP TABLE IF EXISTS browse_artist_genre;
         DROP TABLE IF EXISTS browse_track_navigation;
         DROP TABLE IF EXISTS browse_track_bins;
         DROP TABLE IF EXISTS browse_biography_name;",
    )?;
    if let Some(catalog) = &catalog {
        write_search(&transaction, catalog)?;
    }
    browse::write_indexes(&transaction)?;
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    validate(&transaction)?;
    if let Some(catalog) = &catalog {
        verify_rows(&transaction, catalog)?;
        super::super::migrate_conclusions(catalog, path)?;
    } else if catalog_header(&transaction)?.is_some() {
        return Err(StoreError::Invalid(
            "catalogue migration changed the empty header",
        ));
    }
    transaction.commit()?;
    Ok(true)
}

// Compare every canonical field, ordered list and row count without retaining a
// second full graph and two complete JSON trees for a large music library.
fn verify_rows(sql: &Connection, catalog: &Catalog) -> Result<(), StoreError> {
    super::super::visit_tables(catalog, |kind, expected| {
        let mut statement = sql.prepare(&format!(
            "SELECT ordinal,payload FROM {} ORDER BY ordinal",
            table(kind)?
        ))?;
        let mut rows = statement.query([])?;
        for (ordinal, expected) in expected.enumerate() {
            let row = rows
                .next()?
                .ok_or(StoreError::Invalid("missing migrated catalogue row"))?;
            let actual: String = row.get(1)?;
            let actual = json::parse(&actual).map_err(StoreError::Parse)?;
            let Json::Obj(fields) = expected else {
                return Err(StoreError::Invalid("invalid catalogue row"));
            };
            if row.get::<_, i64>(0)? != sql_count(ordinal)?
                || fields
                    .iter()
                    .any(|(key, value)| actual.get(key) != Some(value))
            {
                return Err(StoreError::Invalid(
                    "catalogue migration changed graph data",
                ));
            }
        }
        if rows.next()?.is_some() {
            return Err(StoreError::Invalid("unexpected migrated catalogue row"));
        }
        Ok::<_, StoreError>(())
    })
}

fn backup(path: &Path) -> Result<(), StoreError> {
    // The online backup includes committed WAL pages. A plain copy of the main
    // file would not provide that guarantee. Existing backups are never replaced.
    let parent = path
        .parent()
        .ok_or(StoreError::Invalid("missing catalogue directory"))?;
    let destination = free_backup_path(parent)?;
    let output = crate::copy::TemporaryOutput::new(&destination).map_err(io::Error::other)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    drop(options.open(output.path())?);
    read_connection(path)?.backup(
        rusqlite::MAIN_DB,
        output.path(),
        None::<fn(rusqlite::backup::Progress)>,
    )?;
    output.publish_new().map_err(io::Error::other)?;
    Ok(())
}

fn free_backup_path(parent: &Path) -> Result<std::path::PathBuf, StoreError> {
    for number in 0..MIGRATION_BACKUP_LIMIT {
        let candidate = parent.join(migration_backup_name(number));
        // A dangling link occupies the name even when its target is offline.
        match candidate.symlink_metadata() {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(error) => return Err(error.into()),
        }
    }
    Err(StoreError::Invalid(
        "catalogue migration backup limit reached",
    ))
}

pub(super) fn table(kind: &str) -> Result<&'static str, StoreError> {
    match kind {
        "file" => Ok("catalog_file"),
        "artist" => Ok("catalog_artist"),
        "release" => Ok("catalog_release"),
        "release_group" => Ok("catalog_release_group"),
        "track" => Ok("catalog_track"),
        "recording" => Ok("catalog_recording"),
        "work" => Ok("catalog_work"),
        "label" => Ok("catalog_label"),
        "genre" => Ok("catalog_genre"),
        "credit" => Ok("catalog_credit"),
        "relation" => Ok("catalog_relation"),
        "genre_link" => Ok("catalog_genre_link"),
        _ => Err(StoreError::Invalid("unknown catalogue table")),
    }
}
