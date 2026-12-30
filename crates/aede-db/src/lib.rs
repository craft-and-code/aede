//! Protect a pre-migration SQLite image without coupling the applications
//! to a particular SQLite binding. The host supplies the online backup.
#![forbid(unsafe_code)]
use aede_copy::TemporaryOutput;
use std::fs::{File, OpenOptions};
use std::io;
use std::io::Read;
use std::path::{Path, PathBuf};

const LIMIT: u16 = 1000;

/// Identify the main file before allowing SQLite to replay a hot rollback
/// journal. The live version must be read through SQLite after recovery.
pub fn schema_from_header(path: &Path, application_id: u32) -> io::Result<i32> {
    let mut header = [0; 72];
    File::open(path)?.read_exact(&mut header)?;
    if !header.starts_with(b"SQLite format 3\0") || header[68..] != application_id.to_be_bytes() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Unknown SQLite application",
        ));
    }
    Ok(i32::from_be_bytes([
        header[60], header[61], header[62], header[63],
    ]))
}

/// Each application supplies its catalogue filename stem and source version.
pub struct Snapshots {
    stem: &'static str,
    version: u32,
}

impl Snapshots {
    pub const fn new(stem: &'static str, version: u32) -> Self {
        Self { stem, version }
    }

    pub fn name(&self, index: u16) -> String {
        format!("{}-v{}-{index}.sqlite3.bak", self.stem, self.version)
    }

    /// Recognise only names the publisher can produce, including the slot limit.
    pub fn contains(&self, name: &str) -> bool {
        name.strip_suffix(".sqlite3.bak")
            .and_then(|s| s.rsplit_once('-'))
            .and_then(|(_, n)| n.parse::<u16>().ok())
            .is_some_and(|n| n < LIMIT && self.name(n) == name)
    }

    /// A preview does not reserve a slot. Even a dangling link occupies it.
    pub fn next_path(&self, parent: &Path) -> io::Result<Option<PathBuf>> {
        if self.stem.is_empty() || self.stem.contains(['/', '\\', ':', '\0']) {
            return Err(io::Error::other("Invalid catalogue name"));
        }
        for index in 0..LIMIT {
            let path = parent.join(self.name(index));
            match path.symlink_metadata() {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            if !has_sidecars(&path)? {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }
}

fn has_sidecars(path: &Path) -> io::Result<bool> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match Path::new(&name).symlink_metadata() {
            Ok(_) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// Stage a private, standalone database beside the final path. Close the
/// SQLite connection before publication so no committed pages are left out.
pub struct Image {
    file: File,
    output: TemporaryOutput,
    destination: PathBuf,
}

impl Image {
    pub fn create(destination: &Path) -> io::Result<Self> {
        let output =
            TemporaryOutput::new_in_existing_parent(destination).map_err(io::Error::other)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(output.path())?;
        Ok(Self {
            file,
            output,
            destination: destination.to_owned(),
        })
    }

    pub fn path(&self) -> &Path {
        self.output.path()
    }

    /// The atomic no-clobber publication also guards a slot taken after preview.
    pub fn publish(self) -> io::Result<()> {
        if has_sidecars(self.path())? || has_sidecars(&self.destination)? {
            return Err(io::Error::other("SQLite image has recovery files"));
        }
        // The path must still name the private file that SQLite populated.
        self.output.check_staged()?;
        let original = self.file.metadata()?;
        if !aede_copy::same_file_snapshot(&original, &self.path().symlink_metadata()?) {
            return Err(io::Error::other("SQLite image was replaced"));
        }
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&original) != 1 {
            return Err(io::Error::other("SQLite image has another hard link"));
        }
        if original.len() == 0 {
            return Err(io::Error::other("Empty SQLite image"));
        }
        self.file.sync_all()?;
        drop(self.file);
        self.output.publish_new().map_err(io::Error::other)
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
