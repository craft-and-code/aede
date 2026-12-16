//! Watched-root and exclusion resolution without losing catalog identity.

use aede_core::model::Catalog;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) fn resolve(path: &Path) -> Result<PathBuf, Box<dyn Error>> {
    resolve_path(path).map_err(|error| identity_error(path, &error.to_string()))
}

/// A deletion names an exact saved spelling before consulting today's target.
/// A moved root or exclusion can now be a link to a separately saved folder.
pub(super) fn resolve_change(raw: &str, removable: &[String]) -> Result<PathBuf, Box<dyn Error>> {
    if removable.iter().any(|held| held == raw) {
        return Ok(PathBuf::from(raw));
    }
    resolve(Path::new(raw))
}

fn identity_error(path: &Path, reason: &str) -> Box<dyn Error> {
    format!(
        "cannot establish root identity for {path:?}: {reason}; reconnect the folder or select its real path before replacing the catalog"
    )
    .into()
}

pub(super) fn resolve_path(path: &Path) -> io::Result<PathBuf> {
    utf8_path(aede_core::scan::resolve_path_identity(path)?)
}

fn utf8_path(path: PathBuf) -> io::Result<PathBuf> {
    if path.to_str().is_none() {
        return Err(io::Error::other("path cannot be represented as UTF-8"));
    }
    Ok(path)
}

pub(super) fn validate_selection(
    previous: Option<&Catalog>,
    roots: &[PathBuf],
    unavailable: &[(PathBuf, PathBuf)],
) -> Result<(), Box<dyn Error>> {
    let Some(previous) = previous else {
        return Ok(());
    };
    if previous
        .roots
        .iter()
        .all(|old| roots.iter().any(|root| Path::new(old).starts_with(root)))
    {
        return Ok(());
    }
    for (raw, identity) in unavailable {
        // The catalog retains canonical paths, not a map of configured
        // aliases. A retargeted or removed link cannot identify which old root
        // was intentionally dropped, even if its new target is also known.
        if raw != identity || !known_identity(previous, identity) {
            return Err(identity_error(
                raw,
                "the previous root association is unknown",
            ));
        }
    }
    Ok(())
}

fn known_identity(previous: &Catalog, identity: &Path) -> bool {
    previous.roots.iter().any(|old| Path::new(old) == identity)
        || previous
            .files
            .iter()
            .any(|file| Path::new(&file.path).starts_with(identity))
}

pub(super) fn validate_result(
    previous: Option<&Catalog>,
    current: &Catalog,
    unavailable: &[(PathBuf, PathBuf)],
    excluded: &[PathBuf],
) -> Result<(), Box<dyn Error>> {
    let Some(previous) = previous else {
        return Ok(());
    };
    let Some((raw, _)) = unavailable
        .iter()
        .find(|(raw, identity)| raw != identity || !known_identity(previous, identity))
    else {
        return Ok(());
    };
    let present: BTreeSet<_> = current
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    let mut excluded_directories = BTreeMap::new();
    // Root deduplication can hide an alias's former target beneath another
    // watched parent. Root coverage alone cannot establish that its files
    // survived; refuse before publishing any graph or private-store changes.
    if previous.files.iter().any(|old| {
        !present.contains(old.path.as_str())
            && !excluded_file(Path::new(&old.path), excluded, &mut excluded_directories)
    }) {
        return Err(identity_error(
            raw,
            "the scan would remove files while the previous root association is unknown",
        ));
    }
    Ok(())
}

fn excluded_file(
    path: &Path,
    excluded: &[PathBuf],
    directories: &mut BTreeMap<PathBuf, Option<PathBuf>>,
) -> bool {
    if excluded.is_empty() {
        return false;
    }
    if excluded.iter().any(|root| path.starts_with(root)) {
        return true;
    }
    let (Some(directory), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let Some(identity) = directories
        .entry(directory.to_path_buf())
        .or_insert_with(|| resolve_path(directory).ok())
        .as_ref()
    else {
        return false;
    };
    // Only an established exclusion can waive the missing-file guard. Unknown
    // historical aliases still require recovery before any store is replaced.
    let identity = identity.join(name);
    if excluded.iter().any(|root| identity.starts_with(root)) {
        return true;
    }
    if fs::symlink_metadata(&identity).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return resolve_path(&identity)
            .is_ok_and(|identity| excluded.iter().any(|root| identity.starts_with(root)));
    }
    false
}

#[cfg(test)]
#[path = "scan_root_identity_tests.rs"]
mod tests;
