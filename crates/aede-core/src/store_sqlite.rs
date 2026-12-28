//! Embedded SQLite catalog and indexed track navigation.
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use super::{CATALOG_FILE, Catalog, EntityKind, Id, Json, StoreError, json};
use crate::model::Track;
use crate::text;

#[path = "store_sqlite_browse.rs"]
pub mod browse;
#[path = "store_sqlite_incremental.rs"]
mod incremental;

/// Filename of the selected SQLite catalog in Aède's data directory.
pub const FILE: &str = "catalog.sqlite3";
const MIGRATION_BACKUP_PREFIX: &str = "catalog-v1-";
const MIGRATION_BACKUP_SUFFIX: &str = ".sqlite3.bak";
const MIGRATION_BACKUP_LIMIT: u16 = 1000;
const APPLICATION_ID: u32 = 0x4145_4445;
const SCHEMA_VERSION: u32 = 2;
const SCHEMA: &str = concat!(
    include_str!("../schema.sql"),
    "\n",
    include_str!("../track_search.sql")
);
const SEARCH_SCHEMA: &str = include_str!("../track_search.sql");
#[cfg(test)]
#[path = "store_sqlite_legacy_tests.rs"]
pub(super) mod legacy_tests;
#[path = "store_sqlite_normalized.rs"]
mod normalized;
pub(crate) use normalized::validate as validate_database;
#[cfg(test)]
#[path = "store_sqlite_normalized_tests.rs"]
mod normalized_tests;

/// Whether this path selects the SQLite catalog format by its filename.
pub fn is_catalog(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == FILE)
}

/// Whether this filename is reserved for a retained schema-1 snapshot.
pub fn is_migration_backup_name(name: &str) -> bool {
    name.strip_prefix(MIGRATION_BACKUP_PREFIX)
        .and_then(|name| name.strip_suffix(MIGRATION_BACKUP_SUFFIX))
        .and_then(|index| index.parse::<u16>().ok())
        .is_some_and(|index| index < MIGRATION_BACKUP_LIMIT && migration_backup_name(index) == name)
}

fn migration_backup_name(index: u16) -> String {
    format!("{MIGRATION_BACKUP_PREFIX}{index}{MIGRATION_BACKUP_SUFFIX}")
}

fn exists(path: &Path) -> Result<bool, StoreError> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => Err(StoreError::Invalid("catalog must be a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn require_no_journal(path: &Path) -> Result<(), StoreError> {
    // An unreadable header cannot establish that leftover pages are retired.
    // Never let an old WAL/rollback journal be replayed over a repaired file.
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match std::fs::symlink_metadata(sidecar) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => {
                return Err(StoreError::Invalid(
                    "missing or unreadable SQLite catalog has pending journal files; close SQLite connections and recover the journal before publishing a catalog",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn preflight_repair(path: &Path) -> Result<(), StoreError> {
    // Only the main file can identify the database before its pending pages
    // are opened. Preserve an unrecognised database and its recovery files.
    if !exists(path)? || !has_application_header(path, APPLICATION_ID) {
        return require_no_journal(path);
    }
    Ok(())
}

pub(crate) fn has_application_header(path: &Path, application_id: u32) -> bool {
    use std::io::Read;

    // SQLite stores the big-endian application ID at byte offset 68.
    let mut header = [0; 72];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok()
        && header.starts_with(b"SQLite format 3\0")
        && header[68..] == application_id.to_be_bytes()
}

fn recover_rollback(path: &Path) -> Result<(), StoreError> {
    if !has_application_header(path, APPLICATION_ID) {
        return Err(StoreError::Invalid(
            "cannot recover a SQLite journal without an Aède catalog header",
        ));
    }
    drop(connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?);
    Ok(())
}

fn connection(path: &Path, mode: OpenFlags) -> Result<Connection, StoreError> {
    if !exists(path)? {
        require_no_journal(path)?;
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let name = path
        .file_name()
        .ok_or(StoreError::Invalid("missing catalog filename"))?;
    let connection =
        Connection::open_with_flags(parent.join(name), mode | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    let application: u32 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: u32 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if application != APPLICATION_ID || !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(StoreError::Invalid("unrecognized SQLite catalog schema"));
    }
    Ok(connection)
}

fn read_connection(path: &Path) -> Result<Connection, StoreError> {
    connection(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
}

/// Select SQLite for this data directory while retaining the original JSON file.
/// The caller holds the existing data-directory writer lock.
pub fn migrate(data_dir: &Path) -> Result<bool, StoreError> {
    let database = data_dir.join(FILE);
    if exists(&database)? {
        let upgraded = normalized::upgrade(&database)?;
        browse::prepare(&database)?;
        return Ok(upgraded);
    }
    // Refuse a known recovery conflict before initializing the independent conclusions.
    require_no_journal(&database)?;
    let legacy = data_dir.join(CATALOG_FILE);
    let catalog = super::load_snapshot_part(&legacy, super::load_catalog_only)?;
    save_before_publish(&database, catalog.as_ref(), false, false, || {
        if let Some(catalog) = &catalog {
            super::migrate_conclusions(catalog, &database)?;
        }
        Ok(())
    })?;
    Ok(true)
}

/// Clear the SQLite catalog while retaining the selected storage format.
pub fn reset(path: &Path) -> Result<(), StoreError> {
    save(path, None, true)
}

pub(super) fn save(
    path: &Path,
    catalog: Option<&Catalog>,
    replace: bool,
) -> Result<(), StoreError> {
    save_before_publish(path, catalog, replace, false, || Ok(()))
}

pub(super) fn save_before_publish(
    path: &Path,
    catalog: Option<&Catalog>,
    replace: bool,
    scan: bool,
    before_publish: impl FnOnce() -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    if replace && exists(path)? {
        normalized::upgrade(path)?;
    }
    let previous = if replace {
        previous_revision(path, false)?
    } else {
        0
    };
    publish(
        path,
        catalog,
        replace,
        previous,
        if scan {
            Publication::Scan
        } else {
            Publication::Full
        },
        before_publish,
    )
}

fn previous_revision(path: &Path, allow_unreadable: bool) -> Result<i64, StoreError> {
    let read = || {
        if exists(path)? {
            let revision = read_connection(path)?.query_row(
                "SELECT coalesce(max(revision),0) FROM catalog_header",
                [],
                |row| row.get(0),
            )?;
            catalogue_revision(revision)
        } else {
            Ok(0)
        }
    };
    match read() {
        Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)))
            if code.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK =>
        {
            // Recover against the retained main before replacing it. An old
            // journal must never be replayed over a newly published catalogue.
            recover_rollback(path)?;
            read()
        }
        Err(_) if allow_unreadable => Ok(0),
        result => result,
    }
}

/// A confirmed backup replacement may repair a catalogue whose revision is unreadable.
pub(super) fn restore(path: &Path, catalog: &Catalog) -> Result<(), StoreError> {
    preflight_repair(path)?;
    let previous = previous_revision(path, true)?;
    publish(
        path,
        Some(catalog),
        true,
        previous,
        Publication::Repair,
        || Ok(()),
    )
}

enum Publication {
    Scan,
    Full,
    Repair,
}

fn publish(
    path: &Path,
    catalog: Option<&Catalog>,
    replace: bool,
    previous: i64,
    mode: Publication,
    before_publish: impl FnOnce() -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let existing = exists(path)?;
    if !existing {
        // A missing main file does not retire its WAL or rollback evidence.
        // Do not publish a new database underneath those orphaned pages.
        require_no_journal(path)?;
    } else if replace {
        let sql = connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE);
        match sql {
            Ok(sql) => {
                let mode: String = sql.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
                if mode != "delete" {
                    return Err(StoreError::Invalid(
                        "catalogue replacement requires a closed WAL session",
                    ));
                }
            }
            // Explicit repair may replace an unreadable catalogue, but not
            // while pending pages could later overwrite the replacement.
            Err(_) if matches!(mode, Publication::Repair) => require_no_journal(path)?,
            Err(error) => return Err(error),
        }
    }
    let revision = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|age| i64::try_from(age.as_nanos()).ok())
        .unwrap_or(0)
        .max(
            previous
                .checked_add(1)
                .ok_or(StoreError::Invalid("catalog revision overflow"))?,
        );
    let staged = if existing
        && replace
        && previous > 0
        && matches!(mode, Publication::Scan)
        && let Some(catalog) = catalog
    {
        incremental::stage(path, catalog, previous, revision)?
    } else {
        None
    };
    let output = if let Some(output) = staged {
        output
    } else {
        let output = private_output(path)?;
        let mut connection = Connection::open(output.path())?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let transaction = connection.transaction()?;
        transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
        transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        transaction.execute_batch(SCHEMA)?;
        if let Some(catalog) = catalog {
            write_catalog(&transaction, catalog, revision)?;
        }
        browse::write_indexes(&transaction)?;
        normalized::validate(&transaction)?;
        transaction.commit()?;
        connection.close().map_err(|(_, error)| error)?;
        output
    };
    before_publish()?;
    if replace {
        output.publish()
    } else {
        output.publish_new()
    }
    .map_err(io::Error::other)?;
    Ok(())
}

fn private_output(path: &Path) -> Result<crate::copy::TemporaryOutput, StoreError> {
    let output = crate::copy::TemporaryOutput::new(path).map_err(io::Error::other)?;
    let mut file = std::fs::OpenOptions::new();
    file.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        file.mode(0o600);
    }
    drop(file.open(output.path())?);
    Ok(output)
}

fn write_catalog(
    connection: &Connection,
    catalog: &Catalog,
    revision: i64,
) -> Result<(), StoreError> {
    let scanned_at = i64::try_from(catalog.scanned_at)
        .map_err(|_| StoreError::Invalid("catalog date exceeds SQLite range"))?;
    let count = sql_count(catalog.tracks.len())?;
    connection.execute(
        "INSERT INTO catalog_header VALUES(1,?,?,?,?)",
        params![
            super::catalog_header(catalog).to_string_compact(),
            revision,
            scanned_at,
            count
        ],
    )?;
    let mut insert = connection.prepare("INSERT INTO catalog_row VALUES(?,?,?)")?;
    super::visit_tables(catalog, |kind, rows| {
        for (ordinal, row) in rows.enumerate() {
            if row.get("id").is_some() && row.field_u64("id") != u64::try_from(ordinal).ok() {
                return Err(StoreError::Invalid(
                    "catalogue identifiers are not contiguous",
                ));
            }
            insert.execute(params![kind, sql_count(ordinal)?, row.to_string_compact()])?;
        }
        Ok::<_, StoreError>(())
    })?;

    write_search(connection, catalog)
}

fn track_credits(catalog: &Catalog) -> Vec<Vec<&str>> {
    let mut credits = vec![Vec::new(); catalog.tracks.len()];
    for credit in &catalog.credits {
        if credit.entity_kind == EntityKind::Track
            && let Some(fields) = credits.get_mut(credit.entity_id as usize)
        {
            fields.push(credit.role.as_str());
            if let Some(artist) = catalog.artist(credit.artist_id) {
                fields.push(artist.name.as_str());
            }
        }
    }
    credits
}

fn search_text(catalog: &Catalog, track: &Track, credits: &[&str]) -> String {
    let mut searchable = String::new();
    for field in track_search_fields(catalog, track).chain(credits.iter().copied()) {
        searchable.push_str(&text::normalize(field));
        // Search must not join text across two separate fields.
        searchable.push('\u{1f}');
    }
    searchable
}

fn write_search(connection: &Connection, catalog: &Catalog) -> Result<(), StoreError> {
    let credits = track_credits(catalog);
    let mut insert = connection.prepare("INSERT INTO track_text VALUES(?,?)")?;
    for (ordinal, track) in catalog.tracks.iter().enumerate() {
        if track.id as usize != ordinal {
            return Err(StoreError::Invalid("track identifiers are not contiguous"));
        }
        let searchable = search_text(catalog, track, &credits[ordinal]);
        insert.execute(params![track.id, searchable])?;
    }
    rebuild_search_index(connection)
}

fn rebuild_search_index(connection: &Connection) -> Result<(), StoreError> {
    connection.execute(
        "INSERT INTO track_search(track_search) VALUES ('rebuild')",
        [],
    )?;
    Ok(())
}

fn has_search_text(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='track_text')",
        [],
        |row| row.get(0),
    )
}

fn repair_search(connection: &Connection) -> Result<(), StoreError> {
    let has_text = has_search_text(connection)?;
    connection.execute_batch(SEARCH_SCHEMA)?;
    if !has_text && let Some(catalog) = load_on(connection)? {
        return write_search(connection, &catalog);
    }
    // Missing FTS alone needs only the external content, not a full graph load.
    rebuild_search_index(connection)
}

fn sql_count(count: usize) -> Result<i64, StoreError> {
    i64::try_from(count).map_err(|_| StoreError::Invalid("catalog row count exceeds SQLite range"))
}

pub(super) fn load(path: &Path) -> Result<Option<Catalog>, StoreError> {
    if !exists(path)? {
        require_no_journal(path)?;
        return Ok(None);
    }
    let connection = read_connection(path)?;
    connection.execute_batch("BEGIN")?;
    load_on(&connection)
}

fn load_on(connection: &Connection) -> Result<Option<Catalog>, StoreError> {
    let Some((payload, count)) = catalog_header(connection)? else {
        return Ok(None);
    };
    let Json::Obj(mut catalog) = json::parse_unique_keys(&payload).map_err(StoreError::Parse)?
    else {
        return Err(StoreError::Invalid("invalid SQLite catalog header"));
    };
    header_clock(connection, catalog.get("scanned_at").and_then(Json::as_u64))?;
    let mut statement =
        connection.prepare("SELECT kind,ordinal,payload FROM catalog_row ORDER BY kind,ordinal")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let ordinal: i64 = row.get(1)?;
        let payload: String = row.get(2)?;
        let Json::Arr(table) = catalog.entry(kind).or_insert_with(|| Json::Arr(Vec::new())) else {
            return Err(StoreError::Invalid("catalog row collides with header"));
        };
        if sql_count(table.len())? != ordinal {
            return Err(StoreError::Invalid(
                "SQLite catalog rows are not contiguous",
            ));
        }
        table.push(json::parse_unique_keys(&payload).map_err(StoreError::Parse)?);
    }
    let catalog = super::from_json(&Json::Obj(catalog))?;
    if sql_count(catalog.tracks.len())? != count {
        return Err(StoreError::Invalid(
            "SQLite track count differs from catalog",
        ));
    }
    Ok(Some(catalog))
}

// Full graph loads and indexed readers must admit the same publication metadata.
// In particular, migration must refuse an invalid source before its schema commits.
fn header_clock(connection: &Connection, expected: Option<u64>) -> Result<(i64, u64), StoreError> {
    let (revision, scanned_at): (i64, i64) = connection.query_row(
        "SELECT revision,scanned_at FROM catalog_header WHERE singleton=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let scanned_at =
        u64::try_from(scanned_at).map_err(|_| StoreError::Invalid("invalid SQLite scan date"))?;
    if expected != Some(scanned_at) {
        return Err(StoreError::Invalid("inconsistent SQLite scan date"));
    }
    Ok((catalogue_revision(revision)?, scanned_at))
}

fn catalogue_revision(revision: i64) -> Result<i64, StoreError> {
    if revision < 0 {
        return Err(StoreError::Invalid("invalid SQLite catalogue revision"));
    }
    Ok(revision)
}

fn catalog_header(connection: &Connection) -> Result<Option<(String, i64)>, StoreError> {
    let header = connection
        .query_row(
            "SELECT payload, track_count FROM catalog_header WHERE singleton=1",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    if header.is_none()
        && (connection
            .prepare("SELECT 1 FROM catalog_row")?
            .exists([])?
            || (has_search_text(connection)?
                && connection.prepare("SELECT 1 FROM track_text")?.exists([])?))
    {
        return Err(StoreError::Invalid("SQLite catalog has rows but no header"));
    }
    Ok(header)
}

struct IndexedHeader {
    payload: Json,
    revision: i64,
    scanned_at: u64,
    track_count: usize,
}

// Both public page readers must validate the same pinned publication, even for
// filtered pages whose match count replaces the catalogue total.
fn indexed_header(sql: &Connection, schema: u32) -> Result<Option<IndexedHeader>, StoreError> {
    let Some((payload, count)) = catalog_header(sql)? else {
        return Ok(None);
    };
    let payload = json::parse_unique_keys(&payload).map_err(StoreError::Parse)?;
    let format = payload.field_u32("format_version").unwrap_or_default();
    if !(1..=super::FORMAT_VERSION).contains(&format) {
        return Err(StoreError::Version {
            found: format,
            expected: super::FORMAT_VERSION,
        });
    }
    super::validate_catalogue_folder_paths(&payload)?;
    let (revision, scanned_at) = header_clock(sql, payload.field_u64("scanned_at"))?;
    let last = if schema == 1 {
        "SELECT max(ordinal) FROM catalog_row WHERE kind='track'"
    } else {
        "SELECT max(ordinal) FROM track"
    };
    let last: Option<Id> = sql.query_row(last, [], |row| row.get(0))?;
    if last.map_or(0, |id| i64::from(id) + 1) != count {
        return Err(StoreError::Invalid(
            "SQLite track count differs from catalog",
        ));
    }
    let track_count =
        usize::try_from(count).map_err(|_| StoreError::Invalid("invalid SQLite track count"))?;
    Ok(Some(IndexedHeader {
        payload,
        revision,
        scanned_at,
        track_count,
    }))
}

/// Text fields shared by the JSON search and the SQLite index.
pub fn track_search_fields<'a>(
    catalog: &'a Catalog,
    track: &'a Track,
) -> impl Iterator<Item = &'a str> {
    let release = track.release_id.and_then(|id| catalog.release(id));
    let tags = if track.image_member.is_some() {
        catalog.image_entry(track).map(|entry| &entry.tags.fields)
    } else {
        catalog.file(track.file_id).map(|file| &file.tags)
    };
    std::iter::once(track.title.as_str())
        .chain(tags.into_iter().flat_map(|tags| {
            tags.iter().flat_map(|(key, values)| {
                std::iter::once(key.as_str()).chain(values.iter().map(String::as_str))
            })
        }))
        .chain(release.map(|release| release.title.as_str()))
        .chain(
            release
                .and_then(|release| release.album_artist_id)
                .and_then(|id| catalog.artist(id))
                .map(|artist| artist.name.as_str()),
        )
}

// Targeted SQL reads of the same fields, including raw punctuation which the
// normalized substring index cannot represent. All SQL fragments are internal.
const TRACK_SEARCH_JOINS: &str =
    "LEFT JOIN catalog_release r ON r.kind='release' AND r.ordinal=t.release_id
    LEFT JOIN catalog_artist a ON a.kind='artist' AND a.ordinal=r.album_artist_id
    LEFT JOIN catalog_file f ON f.kind='file' AND f.ordinal=t.file_id";

fn track_search_predicate(transform: &str, needle: &str) -> String {
    format!(
        "(instr({transform}(t.title),{needle})>0
         OR instr({transform}(r.title),{needle})>0
         OR instr({transform}(a.name),{needle})>0
         OR EXISTS (SELECT 1 FROM json_each(
             CASE WHEN json_extract(t.metadata_json,'$.image_member') IS NULL
                  THEN json_extract(f.metadata_json,'$.tags')
                  ELSE (SELECT json_extract(member.value,'$.tags')
                        FROM json_each(f.metadata_json,'$.data_image.entries') member
                        WHERE json_extract(member.value,'$.path') =
                              json_extract(t.metadata_json,'$.image_member'))
             END) j
             WHERE instr({transform}(j.key),{needle})>0 OR EXISTS
                 (SELECT 1 FROM json_each(j.value) v WHERE instr({transform}(v.value),{needle})>0))
         OR EXISTS (SELECT 1 FROM catalog_credit c LEFT JOIN catalog_artist ca
             ON ca.kind='artist' AND ca.ordinal=c.artist_id
             WHERE c.kind='credit' AND c.entity_kind='track' AND c.entity_id=+t.ordinal
               AND (instr({transform}(c.role),{needle})>0 OR instr({transform}(ca.name),{needle})>0)))"
    )
}

/// Ordered identities from an indexed track page and the revision that supplied them.
pub struct TrackWindow {
    /// Track positions in catalogue order.
    pub ids: Vec<Id>,
    /// Total matching tracks before pagination.
    pub total: usize,
    /// Scan timestamp associated with these tracks.
    pub scanned_at: u64,
    /// Monotonic publication identifier for the current database.
    pub revision: i64,
}

/// Read a bounded window, using an indexed seek for the unfiltered list.
pub fn track_window(
    path: &Path,
    offset: usize,
    limit: usize,
    query: &str,
) -> Result<TrackWindow, StoreError> {
    let sql = read_connection(path)?;
    sql.execute_batch("BEGIN")?;
    let schema = sql.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let header = indexed_header(&sql, schema)?
        .ok_or(StoreError::Invalid("missing SQLite catalog header"))?;
    let (ids, total) = track_window_on(&sql, header.track_count, offset, limit, query)?;
    Ok(TrackWindow {
        ids,
        total,
        scanned_at: header.scanned_at,
        revision: header.revision,
    })
}

fn track_window_on(
    connection: &Connection,
    mut total: usize,
    offset: usize,
    limit: usize,
    query: &str,
) -> Result<(Vec<Id>, usize), StoreError> {
    if !(1..=200).contains(&limit) || query.len() > 1024 {
        return Err(StoreError::Invalid("invalid SQLite track window"));
    }
    let offset = i64::try_from(offset).unwrap_or(i64::MAX);
    let limit =
        i64::try_from(limit).map_err(|_| StoreError::Invalid("invalid track page limit"))?;
    let query = text::SearchText::new(query);
    let mut ids = Vec::new();
    if let Some(term) = &query {
        let needle = term.needle();
        let phrase = format!("\"{}\"", needle.replace('"', "\"\""));
        let from = if matches!(term, text::SearchText::Literal(_)) {
            format!("track_text CROSS JOIN catalog_track t ON t.kind='track' AND t.ordinal=track_text.id
                     {TRACK_SEARCH_JOINS} WHERE {} AND ?2 IS NOT NULL",
                     track_search_predicate("trim", "?1"))
        } else if needle.chars().count() >= 3 {
            "track_search JOIN track_text ON track_text.id=track_search.rowid
             WHERE track_search MATCH ?2 AND instr(track_text.searchable,?1)>0"
                .into()
        } else {
            "track_text WHERE instr(searchable,?1)>0 AND ?2 IS NOT NULL".into()
        };
        let matches: i64 = connection.query_row(
            &format!("SELECT count(*) FROM {from}"),
            params![needle, phrase],
            |row| row.get(0),
        )?;
        total = usize::try_from(matches)
            .map_err(|_| StoreError::Invalid("invalid SQLite track count"))?;
        let mut page = connection.prepare(&format!(
            "SELECT track_text.id FROM {from} ORDER BY track_text.id LIMIT ?3 OFFSET ?4"
        ))?;
        for row in page.query_map(params![needle, phrase, limit, offset], |row| row.get(0))? {
            ids.push(row?);
        }
    } else {
        let mut page =
            connection.prepare("SELECT id FROM track_text WHERE id>=? ORDER BY id LIMIT ?")?;
        for row in page.query_map(params![offset, limit], |row| row.get(0))? {
            ids.push(row?);
        }
    }
    // Only the unfiltered catalogue has dense IDs. A missing index row cannot
    // shift a page to its neighbour or return that neighbour twice.
    if ids.len() != (limit as usize).min(total.saturating_sub(offset as usize))
        || (query.is_none()
            && ids
                .iter()
                .enumerate()
                .any(|(index, id)| *id as usize != offset as usize + index))
    {
        return Err(StoreError::Invalid(
            "SQLite track index differs from catalog",
        ));
    }
    Ok((ids, total))
}

#[cfg(test)]
#[path = "store_sqlite_tests.rs"]
mod tests;
