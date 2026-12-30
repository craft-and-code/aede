//! Shared archive transport. Applications own the archive format, validation,
//! destination reservations, private data policy and user confirmation.
#![forbid(unsafe_code)]
use aede_copy::TemporaryOutput;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::path::Path;

/// Inspect both the original directory entry and its target. The host can
/// enforce a stricter policy on links and permissions for private archives.
pub struct Source<'a> {
    path: &'a Path,
    pub link: Metadata,
    pub opened: Metadata,
    pub file: File,
}

impl<'a> Source<'a> {
    pub fn open(path: &'a Path) -> io::Result<Self> {
        Self::open_with(path, |path| File::open(path))
    }

    pub fn open_with(
        path: &'a Path,
        open: impl FnOnce(&Path) -> io::Result<File>,
    ) -> io::Result<Self> {
        let link = std::fs::symlink_metadata(path)?;
        let inspected = std::fs::metadata(path)?;
        check_regular_source(&inspected)?;
        let file = open(path)?;
        let opened = file.metadata()?;
        check_regular_source(&opened)?;
        check_unchanged_source(&inspected, &opened)?;
        Ok(Self {
            path,
            link,
            opened,
            file,
        })
    }

    /// Check both the still-open handle and the path at the end of the read.
    pub fn verify(&self) -> io::Result<()> {
        check_unchanged_source(&self.opened, &self.file.metadata()?)?;
        check_unchanged_source(&self.opened, &std::fs::metadata(self.path)?)
    }
}

fn check_regular_source(metadata: &std::fs::Metadata) -> io::Result<()> {
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "backup source is not an ordinary file",
        ));
    }
    Ok(())
}

fn check_unchanged_source(
    inspected: &std::fs::Metadata,
    current: &std::fs::Metadata,
) -> io::Result<()> {
    inspected.modified()?;
    if !aede_copy::same_file_snapshot(inspected, current) {
        return Err(std::io::Error::other(
            "backup source changed while reading; retry",
        ));
    }
    Ok(())
}

pub fn read_document(input: &mut impl Read, expected: u64) -> io::Result<String> {
    let limit = expected.checked_add(1).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "backup source is too large",
        )
    })?;
    let mut text = String::new();
    input.take(limit).read_to_string(&mut text)?;
    if text.len() as u64 != expected {
        return Err(std::io::Error::other(
            "backup source changed while reading; retry",
        ));
    }
    Ok(text)
}

/// A disconnected destination volume must never be recreated as a directory.
pub fn check_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !std::fs::metadata(parent)?.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            "backup parent is not a folder",
        ));
    }
    Ok(())
}

/// Stage a streaming write in a private sibling. The caller can check the
/// complete file again before publication. Dropping the stage cancels it.
pub fn stage_with_sync(
    path: &Path,
    preserve_permissions: bool,
    reserve: impl FnOnce(&Path) -> Result<TemporaryOutput, String>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<TemporaryOutput> {
    let permissions = if preserve_permissions {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => Some(metadata.permissions()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let output = reserve(path).map_err(io::Error::other)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(output.path())?;
    write(&mut file)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    // A buffered write can succeed before a volume reports a writeback failure.
    sync(&file)?;
    drop(file);
    Ok(output)
}

/// Atomically replace an approved target or link a new name without clobbering.
pub fn publish(output: TemporaryOutput, path: &Path, replace: bool) -> io::Result<()> {
    if replace {
        output.publish().map_err(io::Error::other)
    } else {
        output.link_new().map_err(|error| {
            let detail = match error.kind() {
                io::ErrorKind::AlreadyExists => "destination appeared before publication",
                _ => "cannot publish without replacement; the filesystem must support hard links",
            };
            io::Error::new(
                error.kind(),
                format!("{}: {detail}: {error}", path.display()),
            )
        })
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
