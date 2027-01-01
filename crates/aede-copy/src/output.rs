//! Filesystem checks and isolated temporary output shared by copying and encoding.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// Refuses missing or special sources without opening a potentially blocking
/// FIFO/device. Source symlinks may resolve to an ordinary readable file.
pub fn validate_source(source: &Path) -> Result<(), String> {
    regular_source(source).map(|_| ())
}

pub fn regular_source(source: &Path) -> Result<std::fs::Metadata, String> {
    let metadata =
        std::fs::metadata(source).map_err(|error| format!("{}: {error}", source.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "{}: source is not an ordinary file",
            source.display()
        ));
    }
    Ok(metadata)
}

/// Confirm that the regular source still matches a previously inspected snapshot.
pub fn validate_source_snapshot(source: &Path, before: &std::fs::Metadata) -> Result<(), String> {
    let after = regular_source(source)?;
    if !same_file_snapshot(before, &after) {
        return Err(format!(
            "{}: source changed during transfer; retry when stable",
            source.display()
        ));
    }
    Ok(())
}

/// Tests hard-link publication inside an isolated directory, before transfer.
///
/// Call only for a real transfer with new outputs and without explicit
/// replacement. No-write previews and existing-only resumes do not need it.
pub fn validate_new_publication(base: &Path) -> Result<(), String> {
    let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temporary = TemporaryOutput::new_in_existing_parent(
        &base.join(format!(".aede-link-check-{}-{serial}", std::process::id())),
    )?;
    std::fs::write(temporary.path(), b"").map_err(|error| error.to_string())?;
    std::fs::hard_link(temporary.path(), temporary.directory.join("published"))
        .map_err(|error| new_publication_error(base, error))
}

fn new_publication_error(destination: &Path, error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => format!(
            "{}: output appeared before publication; use --replace to refresh it",
            destination.display()
        ),
        _ => format!(
            "{}: cannot safely publish a new output (filesystem hard links required; --replace explicitly allows rename publication): {error}",
            destination.display()
        ),
    }
}

/// Checks every existing component below a canonical destination base.
///
/// Symbolic links are refused even when they currently resolve inside the base:
/// following them would make a later replacement depend on a different tree.
/// Missing components are allowed; only ordinary directories may be created.
/// This is a local filesystem safety check, not protection against a process
/// concurrently replacing directories while the command runs.
pub fn validate_destination(base: &Path, relative: &Path) -> Result<(), String> {
    inspect_destination(base, relative, false)
}

fn inspect_destination(base: &Path, relative: &Path, create_parents: bool) -> Result<(), String> {
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "{}: output must be a relative file path",
            relative.display()
        ));
    }
    // On Windows a colon can change how a component is interpreted when it
    // is joined or opened, even if the whole path was lexically relative.
    if cfg!(windows) && relative.as_os_str().as_encoded_bytes().contains(&b':') {
        return Err(format!(
            "{}: Windows copy names cannot contain a colon",
            relative.display()
        ));
    }
    let base_metadata =
        std::fs::symlink_metadata(base).map_err(|error| format!("{}: {error}", base.display()))?;
    if !base_metadata.is_dir() {
        return Err(format!(
            "{}: output base is not an ordinary folder",
            base.display()
        ));
    }
    let mut path = base.to_path_buf();
    let count = relative.components().count();
    for (index, part) in relative.components().enumerate() {
        path.push(part.as_os_str());
        let is_parent = index + 1 < count;
        let mut metadata = std::fs::symlink_metadata(&path);
        if create_parents
            && is_parent
            && metadata
                .as_ref()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            // Only create one level. A recursive create could recreate the
            // destination itself if a removable volume disappeared.
            match std::fs::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
            metadata = std::fs::symlink_metadata(&path);
        }
        match metadata {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "{}: symbolic links are refused in a copy destination",
                    path.display()
                ));
            }
            Ok(meta) if is_parent && !meta.is_dir() => {
                return Err(format!("{}: output parent is not a folder", path.display()));
            }
            Ok(meta) if !is_parent && !meta.is_file() => {
                return Err(format!(
                    "{}: output is not an ordinary file",
                    path.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(())
}

/// Checks planned names against the destination's actual filesystem rules.
///
/// The namespace is mirrored inside one isolated temporary directory, then
/// removed. Exclusive file and directory creation detects case/Unicode aliases
/// missed by the portable planner before any real output is changed. Callers
/// must omit this write-based preflight for a no-write dry run.
pub fn validate_filesystem_names<'a>(
    base: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), String> {
    use std::collections::BTreeSet;
    let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temporary = TemporaryOutput::new_in_existing_parent(
        &base.join(format!(".aede-names-check-{}-{serial}", std::process::id())),
    )?;
    let tree = temporary.directory.join("tree");
    std::fs::create_dir(&tree).map_err(|error| error.to_string())?;
    let mut directories = BTreeSet::new();
    for item in paths {
        validate_destination(base, item)?;
        let parts: Vec<_> = item.components().collect();
        let mut relative = PathBuf::new();
        for component in &parts[..parts.len() - 1] {
            relative.push(component.as_os_str());
            if directories.insert(relative.clone()) {
                std::fs::create_dir(tree.join(&relative)).map_err(|error| format!(
                    "{}: destination aliases a different planned folder or refuses its name: {error}", relative.display()
                ))?;
            }
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tree.join(item))
            .map_err(|error| {
                format!(
                    "{}: destination aliases another planned output or refuses its name: {error}",
                    item.display()
                )
            })?;
    }
    Ok(())
}

pub fn regular_destination(destination: &Path) -> Result<Option<std::fs::Metadata>, String> {
    match std::fs::symlink_metadata(destination) {
        Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => Err(format!(
            "{}: refusing to replace or follow a non-regular destination",
            destination.display()
        )),
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", destination.display())),
    }
}

/// A plain copy must stay independent of the source. Canonicalization
/// catches alternate spellings but does not collapse separate hard links.
pub fn independent_destination(
    source: &Path,
    snapshot: &std::fs::Metadata,
    destination: &Path,
) -> Result<Option<std::fs::Metadata>, String> {
    let Some(existing) = regular_destination(destination)? else {
        return Ok(None);
    };
    #[cfg(unix)]
    let alias = {
        use std::os::unix::fs::MetadataExt;
        (snapshot.dev(), snapshot.ino()) == (existing.dev(), existing.ino())
    };
    #[cfg(not(unix))]
    let alias = {
        let _ = snapshot;
        false
    };
    if alias
        || source.canonicalize().map_err(|e| e.to_string())?
            == destination.canonicalize().map_err(|e| e.to_string())?
    {
        return Err(format!(
            "{}: source and destination are the same file",
            destination.display()
        ));
    }
    Ok(Some(existing))
}

/// Identity of a canonical directory, stable when its contents change.
/// Keep the value alive until the last publication or cleanup check.
pub struct DirectoryIdentity {
    #[cfg(not(windows))]
    identity: std::fs::Metadata,
    #[cfg(windows)]
    identity: same_file::Handle,
}

impl DirectoryIdentity {
    pub fn capture(directory: &Path) -> std::io::Result<Self> {
        let metadata = std::fs::symlink_metadata(directory)?;
        if !metadata.is_dir() {
            return Err(std::io::Error::other("expected an ordinary directory"));
        }
        // Keep both handles open when comparing Windows file IDs. Some
        // compatibility layers report a new creation time after adding a child.
        #[cfg(windows)]
        let identity = same_file::Handle::from_path(directory)?;
        #[cfg(not(windows))]
        let identity = metadata;
        Ok(Self { identity })
    }

    pub fn matches(&self, directory: &Path) -> std::io::Result<bool> {
        let current = std::fs::symlink_metadata(directory)?;
        if !current.is_dir() || directory.canonicalize()? != directory {
            return Ok(false);
        }
        #[cfg(windows)]
        if same_file::Handle::from_path(directory)? != self.identity {
            return Ok(false);
        }
        #[cfg(not(windows))]
        if current.created().ok() != self.identity.created().ok() {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (current.dev(), current.ino()) != (self.identity.dev(), self.identity.ino()) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// One exclusively created temporary directory beside a destination file.
///
/// The output lives inside a private directory, so an old `.aede-partial` file
/// cannot redirect either a copy or ffmpeg. The final extension is retained for
/// encoder muxer selection. Dropping the object removes unfinished output.
pub struct TemporaryOutput {
    directory: PathBuf,
    identity: DirectoryIdentity,
    path: PathBuf,
    destination: PathBuf,
}

impl TemporaryOutput {
    /// Prepares an isolated output after refusing a non-regular destination.
    ///
    /// Call [`validate_destination`] with the chosen base before this method
    /// when writing a path taken from a copy plan.
    pub fn new(destination: &Path) -> Result<Self, String> {
        Self::reserve(destination, true)
    }

    /// Stage a planned file below an existing base, creating only subfolders.
    pub fn new_below(base: &Path, relative: &Path) -> Result<Self, String> {
        inspect_destination(base, relative, true)?;
        Self::new_in_existing_parent(&base.join(relative))
    }

    /// Stage a sidecar without recreating a folder that has become unavailable.
    pub fn new_in_existing_parent(destination: &Path) -> Result<Self, String> {
        Self::reserve(destination, false)
    }

    fn reserve(destination: &Path, create_parent: bool) -> Result<Self, String> {
        regular_destination(destination)?;
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if create_parent {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        let parent = parent
            .canonicalize()
            .map_err(|error| format!("{}: {error}", parent.display()))?;
        let name = destination
            .file_name()
            .ok_or_else(|| "output has no file name".to_string())?;
        let destination = parent.join(name);
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for _ in 0..100 {
            let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let directory = parent.join(format!(
                ".aede-partial-{}-{clock}-{serial}",
                std::process::id()
            ));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.recursive(false).create(&directory) {
                Ok(()) => {
                    let mut path = directory.join("output");
                    if let Some(extension) = destination.extension() {
                        path.set_extension(extension);
                    }
                    let identity = DirectoryIdentity::capture(&directory)
                        .map_err(|error| format!("{}: {error}", directory.display()))?;
                    return Ok(Self {
                        directory,
                        identity,
                        path,
                        destination,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("{}: {error}", directory.display())),
            }
        }
        Err("could not reserve a unique temporary output".into())
    }

    /// The isolated output path, carrying the final extension.
    pub fn path(&self) -> &Path {
        &self.path
    }

    // A removable volume can be detached or a parent redirected during a
    // long copy. Never publish from or recursively clean a different tree.
    fn check_directory(&self) -> std::io::Result<()> {
        if !self.identity.matches(&self.directory)? {
            return Err(std::io::Error::other("temporary output directory changed"));
        }
        Ok(())
    }

    /// Check the original staging directory and its regular output before
    /// using the generated bytes for a comparison instead of publication.
    pub fn check_staged(&self) -> std::io::Result<()> {
        self.check_directory()?;
        if !std::fs::symlink_metadata(&self.path)?.is_file() {
            return Err(std::io::Error::other("expected a regular staged file"));
        }
        Ok(())
    }

    /// Publishes a complete file, replacing an ordinary existing target.
    ///
    /// Use [`Self::publish_new`] unless replacement was explicitly requested.
    pub fn publish(self) -> Result<(), String> {
        self.check_staged().map_err(|error| error.to_string())?;
        regular_destination(&self.destination)?;
        std::fs::rename(&self.path, &self.destination)
            .map_err(|error| format!("{}: {error}", self.destination.display()))
    }

    /// Publishes a complete new file without replacing any existing target.
    ///
    /// Creating the hard link is atomic even if a target appears after the
    /// initial check. Filesystems without hard links are refused; an explicit
    /// replacement can instead use [`Self::publish`]. No partial final file
    /// is exposed and no check-then-rename fallback can destroy another file.
    pub fn publish_new(self) -> Result<(), String> {
        self.check_staged().map_err(|error| error.to_string())?;
        std::fs::hard_link(&self.path, &self.destination)
            .map_err(|error| new_publication_error(&self.destination, error))
    }

    pub fn link_new(&self) -> std::io::Result<()> {
        self.check_staged()?;
        std::fs::hard_link(&self.path, &self.destination)
    }
}

impl Drop for TemporaryOutput {
    fn drop(&mut self) {
        if self.check_directory().is_err() {
            return;
        }
        // Windows can copy a source's read-only bit, which otherwise prevents
        // temporary-link deletion. Restore it through the retained file
        // handle: successful no-replace publication shares that inode, and
        // a pathname can meanwhile be replaced by another writer.
        #[cfg(windows)]
        let restore = self
            .check_staged()
            .ok()
            .and_then(|()| std::fs::File::open(&self.path).ok())
            .and_then(|file| {
                let permissions = file.metadata().ok()?.permissions();
                if !permissions.readonly() {
                    return None;
                }
                let mut writable = permissions.clone();
                writable.set_readonly(false);
                file.set_permissions(writable).ok()?;
                Some((file, permissions))
            });
        let _ = std::fs::remove_dir_all(&self.directory);
        #[cfg(windows)]
        if let Some((file, permissions)) = restore {
            let _ = file.set_permissions(permissions);
        }
    }
}

/// Compares an ordinary file with planned bytes using a fixed-size buffer.
/// An unrelated destination must not be allocated in full to resume a playlist.
pub fn file_matches_bytes(path: &Path, mut expected: &[u8]) -> Result<bool, String> {
    use std::io::BufRead;
    let file = open_comparison_input(path)?;
    let before = file.metadata().map_err(|error| error.to_string())?;
    if before.len() != expected.len() as u64 {
        return Ok(false);
    }
    let mut reader = std::io::BufReader::new(file);
    loop {
        let bytes = match reader.fill_buf() {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result.map_err(|error| error.to_string())?,
        };
        if bytes.is_empty() {
            return if expected.is_empty() {
                confirm_comparison(path, reader.get_ref(), &before)
            } else {
                Ok(false)
            };
        }
        if !expected.starts_with(bytes) {
            return Ok(false);
        }
        let consumed = bytes.len();
        expected = &expected[consumed..];
        reader.consume(consumed);
    }
}

fn open_comparison_input(path: &Path) -> Result<std::fs::File, String> {
    regular_source(path)?;
    let file = std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err(format!(
            "{}: source is not an ordinary file",
            path.display()
        ));
    }
    Ok(file)
}

fn confirm_comparison(
    path: &Path,
    file: &std::fs::File,
    before: &std::fs::Metadata,
) -> Result<bool, String> {
    let opened = file.metadata().map_err(|error| error.to_string())?;
    let current = regular_source(path)?;
    if !same_file_snapshot(before, &opened) || !same_file_snapshot(before, &current) {
        return Err(format!(
            "{}: file changed during comparison",
            path.display()
        ));
    }
    Ok(true)
}

/// Compares ordinary file contents using fixed-size buffers, independent of file size.
pub fn files_match(left: &Path, right: &Path) -> Result<bool, String> {
    let mut file = open_comparison_input(left)?;
    let before = file.metadata().map_err(|error| error.to_string())?;
    if !file_matches_reader(&mut file, before.len(), right)? {
        return Ok(false);
    }
    confirm_comparison(left, &file, &before)
}

pub fn file_matches_reader(
    mut left: impl std::io::Read,
    size: u64,
    path: &Path,
) -> Result<bool, String> {
    use std::io::Read;
    let mut right = open_comparison_input(path)?;
    let before = right.metadata().map_err(|error| error.to_string())?;
    if size != before.len() {
        return Ok(false);
    }
    let mut a = vec![0; 1 << 20];
    let mut b = vec![0; 1 << 20];
    let mut remaining = size;
    loop {
        let n = read_retry(&mut left, &mut a).map_err(|error| error.to_string())?;
        if n == 0 {
            if remaining != 0
                || read_retry(&mut right, &mut b).map_err(|error| error.to_string())? != 0
            {
                return Ok(false);
            }
            return confirm_comparison(path, &right, &before);
        }
        let Some(unread) = remaining.checked_sub(n as u64) else {
            return Ok(false);
        };
        remaining = unread;
        right
            .read_exact(&mut b[..n])
            .map_err(|error| error.to_string())?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

fn read_retry(reader: &mut impl std::io::Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match reader.read(buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

/// Compare size, timestamps and, on Unix, inode identity and status-change time.
pub fn same_file_snapshot(before: &std::fs::Metadata, after: &std::fs::Metadata) -> bool {
    if before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || before.created().ok() != after.created().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev()
            || before.ino() != after.ino()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
