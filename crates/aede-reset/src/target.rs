//! Bind confirmation to the files inspected before the prompt.
use std::fs::Metadata;
use std::io;
use std::path::Path;

/// A catalogue and, for SQLite, its recovery logs. Callers hold their normal
/// writer lock and supply the same file comparison used for their other writes.
pub struct Target {
    main: Option<Metadata>,
    logs: Option<[Option<Metadata>; 2]>,
}

fn inspect(path: &Path) -> io::Result<Option<Metadata>> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !meta.is_file() {
        return Err(io::Error::other(format!(
            "Expected a regular file: {path:?}"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(io::Error::other(format!(
                "File has another hard link: {path:?}"
            )));
        }
    }
    Ok(Some(meta))
}

impl Target {
    /// A single file without a journal.
    pub fn file(path: &Path) -> io::Result<Self> {
        Ok(Self {
            main: inspect(path)?,
            logs: None,
        })
    }

    /// Check all SQLite paths before opening even a read-only connection.
    /// Shared memory is mutable during a read and cannot identify a revision.
    pub fn sqlite(path: &Path) -> io::Result<Self> {
        let main = inspect(path)?;
        let sidecar = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            inspect(Path::new(&name))
        };
        let wal = sidecar("-wal")?;
        let journal = sidecar("-journal")?;
        let shm = sidecar("-shm")?;
        if main.is_none() && (wal.is_some() || journal.is_some() || shm.is_some()) {
            return Err(io::Error::other(
                "Missing catalogue with SQLite recovery files. Preserve the directory and restore into a separate empty location.",
            ));
        }
        // Opening an idle SQLite database can create an empty WAL.
        let logs = [wal, journal].map(|entry| entry.filter(|meta| meta.len() != 0));
        Ok(Self {
            main,
            logs: Some(logs),
        })
    }

    pub fn exists(&self) -> bool {
        self.main.is_some()
    }

    /// Revalidate the selected path after review and before publication.
    pub fn check(
        &self,
        path: &Path,
        same: impl Fn(&Metadata, &Metadata) -> bool,
    ) -> io::Result<()> {
        let current = if self.logs.is_some() {
            Self::sqlite(path)?
        } else {
            Self::file(path)?
        };
        fn files(target: &Target) -> impl Iterator<Item = &Option<Metadata>> {
            std::iter::once(&target.main).chain(target.logs.iter().flatten())
        }
        for (before, after) in files(self).zip(files(&current)) {
            let unchanged = match (before, after) {
                (Some(a), Some(b)) => same(a, b),
                (None, None) => true,
                _ => false,
            };
            if !unchanged {
                return Err(io::Error::other(format!(
                    "File changed after review: {path:?}"
                )));
            }
        }
        Ok(())
    }
}
