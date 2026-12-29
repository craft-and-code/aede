//! One file holding everything Aède knows, so that a disk failure costs a scan
//! and not a year of listening.
//!
//! Eight independently versioned parts are nested whole: the mostly derived
//! catalog (which also holds watched roots), costly byte-level conclusions,
//! irreplaceable user statements, slowly re-fetchable external sources, and
//! private account credentials, parental policies/usage and original integrity references. Versions 1 and 2 carry no accounts; versions 1 through 3 carry no parental store.
//! A version-1 envelope is still accepted: its embedded legacy conclusions
//! are extracted into the fourth store before restoration.
//!
//! # A document of documents, and why that matters
//!
//! These documents are nested **as they are**, each keeping its own `format_version`
//! and read back by its own `from_json`. Nothing here re-encodes a catalog, so
//! a field added to the catalog tomorrow is in the backup tomorrow, with no
//! second writer to forget it — the fault that would otherwise be discovered
//! the day somebody restored one.
//!
//! The consequence worth stating: **each store is refused on its own.** A
//! backup written by an Aède whose catalog format has since moved still
//! restores the notes and the fetched facts, because the catalog's version
//! check has nothing to say about `user.json`. A single check at the top would
//! have thrown away irreplaceable data to protect the rebuildable catalog.
//!
//! # It stores, it never fetches or scans
//!
//! Reading a backup produces documents; writing one consumes them. Nothing
//! here touches the library, and — as everywhere in this program — nothing
//! here touches an audio file.
//! Parental capture applies committed account resets so the archive contains
//! effective restrictions rather than superseded raw policy rows.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::accounts::Accounts;
use crate::conclusions::Conclusions;
use crate::json::Json;
use crate::model::Catalog;
use crate::sources::Sources;
use crate::store::{StoreError, load_snapshot_part};
use crate::user::UserData;

/// The version of the wrapper, which is not the version of what it wraps.
///
/// It changes when the *shape of the envelope* changes — a fourth store, a
/// renamed field — and not when a store inside it moves, because each of those
/// carries its own version and answers for itself.
pub const BACKUP_FORMAT_VERSION: u32 = 6;

/// One store inside a backup, and what this build can do with it.
///
/// Three states rather than an `Option`, because "the backup holds no
/// `sources.json`" and "the backup holds one this build refuses" call for
/// opposite things to be said and opposite things to be done. Collapsed into
/// one, the second would restore as though the file had never existed — which
/// is the quietest possible way to lose a year of fetching.
#[derive(Debug, Clone, Default)]
pub enum Part<T> {
    /// Held, and readable by this build.
    Held(T),
    /// There was no such store when the backup was made.
    #[default]
    Empty,
    /// Present, and refused by that store's own rule. Carries what it said.
    Unreadable(String),
}

impl<T> Part<T> {
    /// The store, when there is one this build can use.
    pub fn held(&self) -> Option<&T> {
        match self {
            Part::Held(value) => Some(value),
            _ => None,
        }
    }

    fn write(
        &self,
        document: &mut Json,
        omitted: &mut Vec<Json>,
        key: &str,
        encode: impl FnOnce(&T) -> Json,
    ) {
        let payload = match self {
            Part::Held(value) => encode(value),
            Part::Empty => Json::Null,
            Part::Unreadable(_) => {
                omitted.push(key.into());
                Json::Null
            }
        };
        document.set(key, payload);
    }

    /// Reads one nested document, keeping the three states apart.
    ///
    /// Omitted stores use `null` for compatibility with older readers. Newer
    /// readers distinguish them using the envelope's list of unreadable parts.
    fn read(
        value: &Json,
        key: &str,
        parse: impl Fn(&Json) -> Result<T, StoreError>,
    ) -> Result<Part<T>, StoreError> {
        match value.get(key) {
            None | Some(Json::Null)
                if value
                    .get("unreadable_parts")
                    .and_then(Json::as_arr)
                    .is_some_and(|parts| parts.iter().any(|part| part.as_str() == Some(key))) =>
            {
                Ok(Part::Unreadable(
                    "store was unreadable at backup time".into(),
                ))
            }
            None | Some(Json::Null) => Ok(Part::Empty),
            Some(document) => match parse(document) {
                Ok(store) => Ok(Part::Held(store)),
                Err(why) => Ok(Part::Unreadable(why.to_string())),
            },
        }
    }
}

/// Everything Aède knows, at one moment.
///
/// Not comparable, and not by omission: a `Catalog` is not `Eq` — two catalogs
/// of the same library are equal in no useful sense — so a test that wanted to
/// prove a round trip compares what the documents say rather than the structs.
#[derive(Debug, Clone)]
pub struct Backup {
    /// Exact private physical-photo originals, separate from scanned music artwork.
    pub physical_photos: Part<Vec<crate::physical::assets::Asset>>,
    /// Validated independently versioned references and resumable integrity evidence.
    pub integrity: Part<Json>,
    /// When it was written, in seconds since the epoch.
    pub made_at: u64,
    /// The version of Aède that wrote it.
    ///
    /// For a reader, not for the program: nothing branches on it, because the
    /// independent stores each state their own format and a version string is a poor
    /// substitute for that. What it answers is "which build made this", which
    /// is the first question asked of a file that will not restore.
    pub made_by: String,
    /// The scanned graph and watched roots.
    pub catalog: Part<Catalog>,
    /// Byte-level verdicts and imported measurements, independently restorable.
    pub conclusions: Part<Conclusions>,
    /// What the user said. The part nothing can rebuild.
    pub user: Part<UserData>,
    /// What other sources said. Re-fetchable, slowly.
    pub sources: Part<Sources>,
    /// Private salted password verifiers and stable personal owners; no sessions.
    pub accounts: Part<Accounts>,
    /// Administrator-owned parental policies and conservative listening usage.
    pub parental: Part<crate::parental::ParentalStore>,
}

impl Backup {
    /// `true` when there is nothing in here worth writing.
    ///
    /// A backup of an empty data folder would restore an empty data folder, and
    /// reporting success for it teaches the reader that the command worked —
    /// which is exactly the belief that costs them the library later.
    pub fn is_empty(&self) -> bool {
        self.physical_photos.held().is_none()
            && self.integrity.held().is_none()
            && self.catalog.held().is_none()
            && self.conclusions.held().is_none()
            && self.user.held().is_none()
            && self.sources.held().is_none()
            && self.accounts.held().is_none()
            && self.parental.held().is_none()
    }

    fn check_photo_records(&self) -> Result<(), StoreError> {
        crate::physical::assets::match_records(
            self.user
                .held()
                .map_or(&[], |user| user.physical_items.as_slice()),
            self.physical_photos.held().map_or(&[], Vec::as_slice),
        )
    }
}

/// The envelope, with independently restorable documents and photo originals.
pub fn to_json(backup: &Backup) -> Json {
    let mut root = Json::obj();
    root.set("format_version", BACKUP_FORMAT_VERSION.into());
    root.set("made_at", backup.made_at.into());
    root.set("made_by", backup.made_by.clone().into());
    let mut omitted = Vec::new();
    backup
        .physical_photos
        .write(&mut root, &mut omitted, "physical_photos", |rows| {
            crate::physical::value_json(serde_json::json!(rows))
        });
    backup
        .integrity
        .write(&mut root, &mut omitted, "integrity", Json::clone);
    backup
        .catalog
        .write(&mut root, &mut omitted, "catalog", crate::store::to_json);
    backup.conclusions.write(
        &mut root,
        &mut omitted,
        "conclusions",
        crate::conclusions::to_json,
    );
    backup
        .user
        .write(&mut root, &mut omitted, "user", crate::user::to_json);
    backup
        .sources
        .write(&mut root, &mut omitted, "sources", crate::sources::to_json);
    backup.accounts.write(
        &mut root,
        &mut omitted,
        "accounts",
        crate::accounts::to_json,
    );
    backup.parental.write(
        &mut root,
        &mut omitted,
        "parental",
        crate::parental::to_json,
    );
    if !omitted.is_empty() {
        root.set("unreadable_parts", Json::Arr(omitted));
    }
    root
}

/// Reads back what [`to_json`] wrote.
///
/// Versions 1 through 6 are understood; other envelope shapes are refused rather
/// than guessed at. A *store* inside a readable
/// envelope is never fatal: it comes back as [`Part::Unreadable`] with what its
/// own reader said, and the other stores remain restorable.
pub fn from_json(value: &Json) -> Result<Backup, StoreError> {
    let found = value.field_u32("format_version").unwrap_or(0);
    if !matches!(found, 1..=BACKUP_FORMAT_VERSION) {
        return Err(StoreError::Version {
            found,
            expected: BACKUP_FORMAT_VERSION,
        });
    }
    let catalog = Part::read(value, "catalog", crate::store::from_json)?;
    let conclusions = if found == 1 {
        match catalog.held() {
            Some(catalog) => {
                let gathered = Conclusions::from_catalog(catalog);
                if gathered.files.is_empty() && gathered.analyses.is_empty() {
                    Part::Empty
                } else {
                    Part::Held(gathered)
                }
            }
            None => Part::Empty,
        }
    } else {
        Part::read(value, "conclusions", crate::conclusions::from_json)?
    };
    let physical_photos = if found >= 6 {
        match Part::read(value, "physical_photos", |value| {
            let rows: Vec<crate::physical::assets::Asset> =
                serde_json::from_str(&value.to_string_compact())
                    .map_err(|_| StoreError::Invalid("invalid physical photo archive"))?;
            crate::physical::assets::validate_archive(&rows)?;
            Ok(rows)
        })? {
            Part::Held(rows) if rows.is_empty() => Part::Empty,
            part => part,
        }
    } else {
        Part::Empty
    };
    Ok(Backup {
        physical_photos,
        integrity: if found >= 5 {
            Part::read(value, "integrity", |value| {
                crate::integrity_store::from_json(value).map(|_| value.clone())
            })?
        } else {
            Part::Empty
        },
        made_at: value.field_u64("made_at").unwrap_or(0),
        made_by: value.field_str("made_by").unwrap_or_default(),
        catalog,
        conclusions,
        user: Part::read(value, "user", crate::user::from_json)?,
        sources: Part::read(value, "sources", crate::sources::from_json)?,
        parental: if found >= 4 {
            Part::read(value, "parental", crate::parental::from_json)?
        } else {
            Part::Empty
        },
        accounts: if found >= 3 {
            Part::read(value, "accounts", crate::accounts::from_json)?
        } else {
            Part::Empty
        },
    })
}

/// Writes a backup through isolated temporary output and atomic replacement.
///
/// The parent folder must already exist. Final symbolic links and special
/// destinations are refused; replacing a hard-link alias never writes through
/// to its original inode. New files are private to their owner on Unix;
/// existing destination permissions are preserved. Caller confirmation belongs
/// to the CLI. This does not guarantee power-loss durability or protect against
/// another process concurrently replacing ancestor directories.
pub fn write(backup: &Backup, path: &Path) -> Result<(), StoreError> {
    write_with_mode(backup, path, true)
}

/// Publish a new backup without replacing a file that appears at the destination.
pub fn write_new(backup: &Backup, path: &Path) -> Result<(), StoreError> {
    write_with_mode(backup, path, false)
}

fn write_with_mode(backup: &Backup, path: &Path, replace: bool) -> Result<(), StoreError> {
    if let Part::Unreadable(_) = &backup.physical_photos {
        return Err(StoreError::Invalid(
            "physical photos could not be backed up",
        ));
    }
    if let Part::Unreadable(_) = &backup.integrity {
        return Err(StoreError::Invalid(
            "integrity references could not be captured; refusing an incomplete backup",
        ));
    }
    backup.check_photo_records()?;
    if let Some(value) = backup.integrity.held() {
        crate::integrity_store::from_json(value)?;
    }
    if let Part::Held(parental) = &backup.parental {
        parental
            .validate()
            .map_err(|_| StoreError::Invalid("inconsistent parental backup part"))?;
    }
    if !matches!(backup.accounts, Part::Empty) || !matches!(backup.parental, Part::Empty) {
        crate::accounts::check_private_file(path)?;
    }
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !std::fs::metadata(parent)?.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            "backup parent is not a folder",
        )
        .into());
    }
    // Pretty rather than compact, and deliberately: this file exists to be
    // opened by a worried person, and half of what it is for is that they can
    // see their notes are in there.
    crate::atomic_file::write_in_existing_parent(
        path,
        to_json(backup).to_string_pretty().as_bytes(),
        replace,
    )?;
    Ok(())
}

/// Reads a backup from an ordinary local file, refusing blocking special files.
/// A backup with credentials also requires a private, non-symlink source.
/// The opened file's identity and permissions are checked, and changes during
/// reading are refused. Reading cannot grow past its inspected length.
pub fn read(path: &Path) -> Result<Backup, StoreError> {
    read_with_open(path, |path| std::fs::File::open(path))
}

fn read_with_open(
    path: &Path,
    open: impl FnOnce(&Path) -> std::io::Result<std::fs::File>,
) -> Result<Backup, StoreError> {
    let path_metadata = std::fs::symlink_metadata(path)?;
    let inspected = std::fs::metadata(path)?;
    check_regular_source(&inspected)?;
    let mut file = open(path)?;
    let opened = file.metadata()?;
    check_regular_source(&opened)?;
    check_unchanged_source(&inspected, &opened)?;
    let text = read_document(&mut file, opened.len())?;
    check_unchanged_source(&opened, &file.metadata()?)?;
    check_unchanged_source(&opened, &std::fs::metadata(path)?)?;
    let value = crate::json::parse_unique_keys(&text).map_err(StoreError::BackupParse)?;
    let backup = from_json(&value)?;
    if !matches!(backup.accounts, Part::Empty) || !matches!(backup.parental, Part::Empty) {
        crate::accounts::validate_private_read(&path_metadata, &opened)?;
        crate::accounts::validate_private_read(&opened, &file.metadata()?)?;
        crate::accounts::validate_private_read(&opened, &std::fs::symlink_metadata(path)?)?;
    }
    Ok(backup)
}

fn check_regular_source(metadata: &std::fs::Metadata) -> Result<(), StoreError> {
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "backup source is not an ordinary file",
        )
        .into());
    }
    Ok(())
}

fn check_unchanged_source(
    inspected: &std::fs::Metadata,
    current: &std::fs::Metadata,
) -> Result<(), StoreError> {
    inspected.modified()?;
    if !crate::scan::same_file_snapshot(inspected, current) {
        return Err(std::io::Error::other("backup source changed while reading; retry").into());
    }
    Ok(())
}

fn read_document(input: &mut impl Read, expected: u64) -> Result<String, StoreError> {
    let limit = expected.checked_add(1).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "backup source is too large",
        )
    })?;
    let mut text = String::new();
    input.take(limit).read_to_string(&mut text)?;
    if text.len() as u64 != expected {
        return Err(std::io::Error::other("backup source changed while reading; retry").into());
    }
    Ok(text)
}

// A promotion commits its reset with credentials, so raw parental bytes can still
// describe obsolete rules. Export effective rules without changing either source.
fn capture_parental(
    data: &Path,
    accounts: Option<&Accounts>,
) -> Part<crate::parental::ParentalStore> {
    let captured = (|| {
        let mut policies =
            crate::parental::ParentalStore::load_optional(&crate::parental::path(data))?;
        if let Some(accounts) = accounts {
            for account in accounts.all() {
                if account.parental_reset_revision() > 0 {
                    policies
                        .get_or_insert_with(Default::default)
                        .apply_account_reset(&account.id, account.parental_reset_revision())?;
                }
            }
        }
        Ok::<_, String>(policies)
    })();
    match captured {
        Ok(Some(value)) => Part::Held(value),
        Ok(None) => Part::Empty,
        Err(error) => Part::Unreadable(error),
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;

fn backup_catalog_path(data: &Path) -> Result<PathBuf, StoreError> {
    // Check the SQLite location even when ordinary lookup falls back to JSON.
    crate::store::sqlite::preflight_repair(&data.join(crate::store::sqlite::FILE))?;
    Ok(crate::store::catalog_path(data))
}

/// Capture all stores and referenced originals independently. Unreadable parts remain explicit and their original bytes are untouched.
pub fn capture(data: &Path) -> Backup {
    let catalog = part(
        backup_catalog_path(data)
            .and_then(|path| load_snapshot_part(&path, crate::store::load_catalog_only)),
    );
    let conclusions = match part(load_snapshot_part(
        &crate::conclusions::conclusions_path(data),
        crate::conclusions::load,
    )) {
        Part::Empty => catalog
            .held()
            .map(Conclusions::from_catalog)
            .filter(|c| !c.files.is_empty() || !c.analyses.is_empty())
            .map(Part::Held)
            .unwrap_or(Part::Empty),
        other => other,
    };
    let user = part(load_snapshot_part(
        &crate::user::user_path(data),
        crate::user::load,
    ));
    let physical_photos = match user.held() {
        Some(user) => part(crate::physical::assets::capture(data, &user.physical_items)),
        None => Part::Empty,
    };
    let accounts = part(crate::accounts::load(&crate::accounts::accounts_path(data)));
    let parental = capture_parental(data, accounts.held());
    Backup {
        physical_photos,
        integrity: part(
            crate::integrity_store::Store::capture(data).and_then(|held| {
                held.map(|held| crate::integrity_store::to_json(&held))
                    .transpose()
            }),
        ),
        made_at: crate::clock::now_seconds(),
        made_by: env!("CARGO_PKG_VERSION").into(),
        catalog,
        conclusions,
        user,
        sources: part(load_snapshot_part(
            &crate::sources::sources_path(data),
            crate::sources::load_all,
        )),
        accounts,
        parental,
    }
}
/// Validate every held store destination before any publication. Missing/unreadable backup parts preserve current stores.
pub fn preflight(held: &Backup, data: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let data = data.canonicalize()?;
    if let Part::Unreadable(_) = &held.physical_photos {
        return Err("unreadable physical photos in backup".into());
    }
    held.check_photo_records()?;
    if let Some(assets) = held.physical_photos.held() {
        crate::physical::assets::preflight(&data, assets)?;
    }
    let personal_path = if held.user.held().is_some() {
        crate::user::sqlite::preflight_restore(&data)?
    } else {
        crate::user::user_path(&data)
    };
    if let Some(value) = held.integrity.held() {
        crate::integrity_store::from_json(value)?;
    }
    let catalog_path = if held.catalog.held().is_some() {
        // A known SQLite recovery conflict must be refused before replacing integrity evidence.
        backup_catalog_path(&data)?
    } else {
        crate::store::catalog_path(&data)
    };
    if let Some(policies) = held.parental.held() {
        let current_accounts = if held.accounts.held().is_none() {
            crate::accounts::load(&crate::accounts::accounts_path(&data))?
        } else {
            None
        };
        if let Some(accounts) = held.accounts.held().or(current_accounts.as_ref()) {
            for account in accounts.all() {
                let reset = account.parental_reset_revision();
                let policy = policies.policy(&account.id);
                if reset > 0
                    && policy.revision <= reset
                    && (policy.policy != crate::parental::Policy::default()
                        || policy.locked_by.is_some())
                {
                    return Err("parental backup predates a confirmed account promotion; restore matching credentials or reconfigure the current policy explicitly".into());
                }
            }
        }
    } else if let Some(restored_accounts) = held.accounts.held() {
        // No retained policies means there is nothing a credential rollback could revive.
        // In particular, restoring credentials alone can still repair an unreadable store.
        if let Some(policies) =
            crate::parental::ParentalStore::load_optional(&crate::parental::path(&data))?
            && policies.has_configured_policy()
        {
            let current_accounts = crate::accounts::load(&crate::accounts::accounts_path(&data))?;
            for account in current_accounts
                .iter()
                .flat_map(|accounts| accounts.all())
                .chain(restored_accounts.all())
            {
                let policy = policies.policy(&account.id);
                if policy.policy == crate::parental::Policy::default() && policy.locked_by.is_none()
                {
                    continue;
                }
                let resets = |accounts: Option<&Accounts>| {
                    accounts.is_some_and(|accounts| {
                        accounts.all().iter().any(|row| {
                            row.id == account.id
                                && row.parental_reset_revision() > 0
                                && row.parental_reset_revision() >= policy.revision
                        })
                    })
                };
                if resets(current_accounts.as_ref()) != resets(Some(restored_accounts)) {
                    return Err("credential backup would change retained parental rules; include matching parental data or a current normalized parental snapshot".into());
                }
            }
        }
    }
    for (name, present, private) in [
        (
            crate::integrity_store::path(&data),
            held.integrity.held().is_some(),
            false,
        ),
        (catalog_path, held.catalog.held().is_some(), false),
        (
            crate::conclusions::conclusions_path(&data),
            held.conclusions.held().is_some(),
            false,
        ),
        (personal_path, held.user.held().is_some(), false),
        (
            crate::sources::sources_path(&data),
            held.sources.held().is_some(),
            false,
        ),
        (
            crate::accounts::accounts_path(&data),
            held.accounts.held().is_some(),
            true,
        ),
        (
            crate::parental::path(&data),
            held.parental.held().is_some(),
            true,
        ),
    ] {
        if !present {
            continue;
        }
        if private {
            crate::accounts::check_private_file(&name)?;
        }
        crate::copy::validate_destination(
            &data,
            Path::new(
                name.file_name()
                    .ok_or("store destination has no file name")?,
            ),
        )?;
    }
    Ok(())
}
/// Restore readable parts under the caller's writer lock. Saves are individually atomic, not one multi-file transaction.
/// Restoring credentials rotates their epoch before any store is written and invalidates old sessions.
pub fn restore_to(held: &Backup, data: &Path) -> Result<usize, Box<dyn std::error::Error>> {
    let _work = crate::integrity_run::work_lock(data)?;
    preflight(held, data)?;
    // Prepare the full personal replacement before changing any other store.
    // In particular, a portable archive can repair missing SQLite tables.
    let personal = held
        .user
        .held()
        .map(|value| crate::user::stage(value, &crate::user::user_path(data)))
        .transpose()?;
    let accounts = held
        .accounts
        .held()
        .map(|original| {
            let mut accounts = original.clone();
            accounts.revoke_all().map(|()| accounts)
        })
        .transpose()?;
    let mut count = 0;
    if let Some(c) = held.catalog.held() {
        // A live WAL reader or a failed recovery can still prevent replacement.
        // Keep the current integrity references if the catalogue cannot be restored.
        crate::store::restore_catalog(c, &crate::store::catalog_path(data))?;
        count += 1;
    }
    if let Some(value) = held.integrity.held() {
        let mut references = crate::integrity_store::from_json(value)?;
        // An explicitly restored reference set supersedes derived cache evidence from the old library state.
        references.legacy_captured = true;
        crate::integrity_store::save(&references, data)?;
        count += 1;
    }
    if let Some(c) = held.conclusions.held() {
        crate::conclusions::save(c, &crate::conclusions::conclusions_path(data))?;
        count += 1;
    }
    if let Some(assets) = held.physical_photos.held() {
        crate::physical::assets::restore(data, assets)?;
        count += 1;
    }
    if let Some(output) = personal {
        output.publish().map_err(std::io::Error::other)?;
        count += 1;
    }
    if let Some(c) = held.sources.held() {
        crate::sources::save(c, &crate::sources::sources_path(data))?;
        count += 1;
    }
    if let Some(c) = accounts.as_ref() {
        crate::accounts::save(c, &crate::accounts::accounts_path(data))?;
        count += 1;
    }
    if let Some(c) = held.parental.held() {
        c.save(&crate::parental::path(data))?;
        count += 1;
    }
    if count == 0 {
        return Err("nothing in this backup can be restored by this build".into());
    }
    Ok(count)
}

/// Preserve absent and unreadable stores as distinct backup parts.
pub fn part<T>(result: Result<Option<T>, StoreError>) -> Part<T> {
    match result {
        Ok(Some(value)) => Part::Held(value),
        Ok(None) => Part::Empty,
        Err(error) => Part::Unreadable(error.to_string()),
    }
}
