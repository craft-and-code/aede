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

/// Writes complete bytes before replacing an ordinary file and preserves its permissions.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let permissions = match std::fs::symlink_metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let output = crate::copy::TemporaryOutput::new(path).map_err(io::Error::other)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(output.path())?;
    file.write_all(bytes)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    drop(file);
    output.publish().map_err(io::Error::other)
}

#[cfg(all(test, unix))]
#[path = "atomic_file_tests.rs"]
mod tests;
