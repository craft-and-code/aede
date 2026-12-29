//! Explicit personal-store migration. The existing user.json entry point stays
//! present for backups and for older engines, which reject the marker version.
//! Every switch and mutation runs under the same directory lock as JSON.
use super::{USER_FILE, USER_MAX_BYTES, UserData, to_json};
use crate::{copy::TemporaryOutput, json::Json, store::StoreError};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[path = "user_sqlite_rows.rs"]
mod rows;
#[cfg(test)]
#[path = "user_sqlite_tests.rs"]
mod tests;

/// Independent personal database. Never included in catalogue replacement.
pub const FILE: &str = "personal.sqlite3";
const APP: u32 = 0x4145_5053;
const VERSION: u32 = 1;
const JOURNAL: &str = "personal.sqlite3-journal";
const MARKER: &str = "{\"format_version\":4294967295,\"storage\":\"personal.sqlite3\"}\n";
const INVALID: StoreError = StoreError::Invalid("invalid personal SQLite data");
const CONFLICT: StoreError = StoreError::Invalid(
    "personal store and selector disagree; check both files before retrying migration",
);

/// Reserved names for the active database, recovery files and protected snapshots.
pub fn reserved(name: &str) -> bool {
    matches!(
        name,
        FILE | JOURNAL | "personal.sqlite3-wal" | "personal.sqlite3-shm"
    ) || name.starts_with("personal-before-") && name.ends_with(".bak")
}

fn exists(path: &Path) -> Result<bool, StoreError> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(StoreError::Invalid(
            "personal SQLite store must be a regular file",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn database(selector: &Path) -> Result<Option<PathBuf>, StoreError> {
    let path = selector.with_file_name(FILE);
    let present = exists(&path)?;
    // Only the ordinary rollback journal is supported. Never install a new
    // main file below a journal or on top of a symlink.
    for name in ["personal.sqlite3-wal", "personal.sqlite3-shm", JOURNAL] {
        if exists(&selector.with_file_name(name))? && (!present || name != JOURNAL) {
            return Err(StoreError::Invalid(
                "unexpected personal SQLite recovery file",
            ));
        }
    }
    Ok(present.then_some(path))
}

fn marker(selector: &Path) -> Result<bool, StoreError> {
    match fs::symlink_metadata(selector) {
        Ok(m) if m.is_file() && m.len() == MARKER.len() as u64 => {
            Ok(fs::read(selector)? == MARKER.as_bytes())
        }
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn selected(selector: &Path) -> Result<Option<PathBuf>, StoreError> {
    if selector.file_name().is_none_or(|name| name != USER_FILE) {
        return Ok(None);
    }
    let db = database(selector)?;
    if marker(selector)? != db.is_some() {
        return Err(CONFLICT);
    }
    Ok(db)
}

/// Active personal data file, excluding the legacy selector when SQLite is selected.
pub fn active_path(dir: &Path) -> Result<PathBuf, StoreError> {
    let selector = super::user_path(dir);
    Ok(selected(&selector)?.unwrap_or(selector))
}

fn pending_restore_recovery(path: &Path) -> Result<bool, StoreError> {
    let pending = exists(&path.with_file_name(JOURNAL))?;
    if pending && !crate::store::sqlite::has_application_header(path, APP) {
        return Err(StoreError::Invalid(
            "personal SQLite journal cannot be recovered without an Aède personal-store header",
        ));
    }
    Ok(pending)
}

pub(crate) fn preflight_restore(dir: &Path) -> Result<PathBuf, StoreError> {
    let path = active_path(dir)?;
    // Opening a database with write access can recover its journal. The
    // preview checks ownership from the header and leaves recovery to staging.
    if path.file_name().is_some_and(|name| name == FILE) && !pending_restore_recovery(&path)? {
        drop(open(&path, false)?);
    }
    Ok(path)
}

fn open(path: &Path, write: bool) -> Result<Connection, StoreError> {
    let mode = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let sql = Connection::open_with_flags(
        parent.join(path.file_name().ok_or(INVALID)?),
        mode | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let app: u32 = sql.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: u32 = sql.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let journal: String = sql.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
    if app != APP || version != VERSION || journal != "delete" {
        return Err(INVALID);
    }
    Ok(sql)
}

pub(super) fn load(path: &Path) -> Result<UserData, StoreError> {
    let mut sql = open(path, false)?;
    let snapshot = sql.transaction()?;
    rows::read(&snapshot, None, None)
}

/// Read-only projection for indexed annotation routes. Never save a projection.
/// Returns None for a JSON store, which requires normal full-document loading.
pub fn annotations(
    data_dir: &Path,
    owner: &str,
    target: Option<&super::EntityRef>,
) -> Result<Option<UserData>, StoreError> {
    let Some(path) = selected(&super::user_path(data_dir))? else {
        return Ok(None);
    };
    let mut sql = open(&path, false)?;
    let snapshot = sql.transaction()?;
    let token = target.map(super::EntityRef::to_token);
    rows::read(&snapshot, Some(owner), token.as_deref()).map(Some)
}

pub(super) fn save(path: &Path, document: Json) -> Result<(), StoreError> {
    let mut sql = open(path, true)?;
    let tx = sql.transaction()?;
    rows::write(&tx, document, false)?;
    tx.commit()?;
    Ok(())
}

fn private_stage(path: &Path, bytes: &[u8]) -> Result<TemporaryOutput, StoreError> {
    let stage = crate::atomic_file::stage(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o600))?;
    }
    Ok(stage)
}

pub(super) fn stage(path: &Path, document: Json) -> Result<TemporaryOutput, StoreError> {
    if exists(path)? {
        pending_restore_recovery(path)?;
        drop(open(path, true)?);
        if exists(&path.with_file_name(JOURNAL))? {
            return Err(CONFLICT);
        }
    }
    let output = private_stage(path, &[])?;
    let mut sql = Connection::open(output.path())?;
    let tx = sql.transaction()?;
    tx.pragma_update(None, "application_id", APP)?;
    tx.pragma_update(None, "user_version", VERSION)?;
    let expected = document.to_string_compact();
    rows::write(&tx, document, true)?;
    crate::store::sqlite::validate_database(&tx)?;
    tx.commit()?;
    sql.close().map_err(|(_, err)| err)?;
    if to_json(&load(output.path())?).to_string_compact() != expected {
        return Err(INVALID);
    }
    Ok(output)
}

fn backup_path(dir: &Path, suffix: &str) -> Result<PathBuf, StoreError> {
    for number in 0..1000 {
        let path = dir.join(format!("personal-before-{number:03}.{suffix}.bak"));
        // An occupied snapshot name is never reused, even if its link
        // target is missing or it names a directory.
        match path.symlink_metadata() {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error.into()),
        }
    }
    Err(StoreError::Invalid("no free personal backup name"))
}

fn current(path: &Path) -> Result<(UserData, String), StoreError> {
    if !exists(path)? {
        return Err(StoreError::Invalid("no personal JSON document to migrate"));
    }
    let raw = crate::store::read_text_bounded(path, USER_MAX_BYTES as u64)?;
    let data = super::parse_document(&raw)?;
    Ok((data, raw))
}

/// Opt in under the directory writer lock. Retry after an interrupted switch
/// only if the two independently decoded documents still agree.
pub fn migrate(dir: &Path) -> Result<bool, StoreError> {
    let selector = super::user_path(dir);
    let path = dir.join(FILE);
    let db = database(&selector)?;
    if marker(&selector)? {
        let db = db.ok_or(CONFLICT)?;
        drop(open(&db, true)?);
        load(&db)?;
        return Ok(false);
    }
    let (data, raw) = current(&selector)?;
    let document = super::validated_document(&data)?;
    let pending = if db.is_some() {
        if to_json(&load(&path)?) != document {
            return Err(CONFLICT);
        }
        None
    } else {
        Some(stage(&path, document)?)
    };
    let backup = backup_path(dir, "json")?;
    private_stage(&backup, raw.as_bytes())?
        .publish_new()
        .map_err(io::Error::other)?;
    let activate = private_stage(&selector, MARKER.as_bytes())?;
    if let Some(output) = pending {
        output.publish_new().map_err(io::Error::other)?;
    }
    activate.publish().map_err(io::Error::other)?;
    Ok(true)
}

/// Switch back under the directory writer lock. Export current data, never
/// restore an old JSON backup. A matching pair can resume after interruption.
pub fn revert(dir: &Path) -> Result<bool, StoreError> {
    let selector = super::user_path(dir);
    let Some(db) = database(&selector)? else {
        if marker(&selector)? {
            return Err(CONFLICT);
        }
        current(&selector)?;
        return Ok(false);
    };
    drop(open(&db, true)?);
    if exists(&dir.join("personal.sqlite3-journal"))? {
        return Err(CONFLICT);
    }
    let document = super::validated_document(&load(&db)?)?;
    let activate = if marker(&selector)? {
        let text = document
            .to_string_pretty_bounded(USER_MAX_BYTES)
            .map_err(|_| INVALID)?;
        let staged = private_stage(&selector, text.as_bytes())?;
        if to_json(&current(staged.path())?.0) != document {
            return Err(INVALID);
        }
        Some(staged)
    } else {
        if to_json(&current(&selector)?.0) != document {
            return Err(CONFLICT);
        }
        None
    };
    // Finish the private snapshot before the switch. Linking the live inode
    // directly would leave a mutable backup on a failed selector replacement.
    let backup = private_stage(&backup_path(dir, "sqlite3")?, &[])?;
    open(&db, false)?.backup(
        rusqlite::MAIN_DB,
        backup.path(),
        None::<fn(rusqlite::backup::Progress)>,
    )?;
    if to_json(&load(backup.path())?) != document {
        return Err(INVALID);
    }
    backup.publish_new().map_err(io::Error::other)?;
    if let Some(output) = activate {
        output.publish().map_err(io::Error::other)?;
    }
    // Until unlink a retry sees two identical versions. Ordinary reads fail
    // closed instead of silently choosing stale data.
    fs::remove_file(db)?;
    Ok(true)
}
