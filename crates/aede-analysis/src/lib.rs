//! Partition analysis work once and guard optional reports against lost updates.
//! Hosts own the measurement, cache validity, file format and atomic writers.
#![forbid(unsafe_code)]

use std::fs::Metadata;
use std::io;
use std::path::Path;

/// Preserve input order within each group. Only the reuse group should be
/// rechecked for cache hits after decoding, even if a stale entry becomes valid.
pub struct Plan<T> {
    pub pending: Vec<T>,
    pub reused: Vec<T>,
}

pub fn plan<T>(
    items: impl IntoIterator<Item = T>,
    force: bool,
    mut reusable: impl FnMut(&T) -> bool,
) -> Plan<T> {
    let (reused, pending) = items.into_iter().partition(|item| !force && reusable(item));
    Plan { pending, reused }
}

/// Capture the ordinary file before starting measurements. Refuse even a
/// dangling link rather than treating it as an available report name.
pub fn report_snapshot(path: &Path) -> io::Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err(io::Error::other(
            "report destination is not an ordinary file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// A new publication must use an atomic no-clobber writer. Replacements
/// are admitted only when the reviewed destination still matches.
pub fn publish(
    path: &Path,
    expected: Option<&Metadata>,
    create: impl FnOnce() -> io::Result<()>,
    replace: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let Some(expected) = expected else {
        return create();
    };
    if !report_snapshot(path)?
        .as_ref()
        .is_some_and(|observed| aede_copy::same_file_snapshot(expected, observed))
    {
        return Err(io::Error::other(
            "report destination changed during analysis; retry",
        ));
    }
    replace()
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
