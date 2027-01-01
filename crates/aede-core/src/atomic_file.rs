//! Protected replacement writes shared by stores and explicit exports.
//!
//! Existing file permissions are preserved. New outputs grant only owner
//! read/write access on Unix, subject to further restriction by the umask.
//!
//! The copy staging primitive reserves a private directory beside the target;
//! a predictable old `.json.tmp` path is never opened. Publication refuses a
//! symbolic link or other non-regular target and leaves the old file intact
//! when writing fails. This does not defend against another process replacing
//! ancestor directories concurrently, or guarantee durability after power loss.

use std::io;
use std::io::Write;
use std::path::Path;

use crate::copy::TemporaryOutput;

/// Writes complete bytes before replacing an ordinary file and preserves its permissions.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, bytes)?.publish().map_err(io::Error::other)
}

/// Write a complete file without recreating a directory that has disappeared.
pub(crate) fn write_in_existing_parent(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    let output = stage_with_sync(
        path,
        bytes,
        replace,
        TemporaryOutput::new_in_existing_parent,
        std::fs::File::sync_all,
    )?;
    aede_backup::publish(output, path, replace)
}

/// Prepare complete replacement bytes while leaving the destination untouched.
pub(crate) fn stage(path: &Path, bytes: &[u8]) -> io::Result<TemporaryOutput> {
    stage_with_sync(
        path,
        bytes,
        true,
        TemporaryOutput::new,
        std::fs::File::sync_all,
    )
}

fn stage_with_sync(
    path: &Path,
    bytes: &[u8],
    preserve_permissions: bool,
    reserve: impl FnOnce(&Path) -> Result<TemporaryOutput, String>,
    sync: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<TemporaryOutput> {
    aede_backup::stage_with_sync(
        path,
        preserve_permissions,
        reserve,
        |file| file.write_all(bytes),
        sync,
    )
}

#[cfg(test)]
#[path = "atomic_file_tests.rs"]
mod tests;
