//! Atomic local library publication with exclusive writers and revision conflicts.
use super::*;
use library::Library;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
/// Fixed-directory library. Callers choose no filename through the generic UI operation.
pub struct Store {
    files: DocumentStore,
    codec: Codec,
}
/// Shared local-user directory, independent of any application's catalogue/account.
/// `AEDE_PRESETS_DIR` is an explicit absolute override for CLI automation/tests.
pub fn default_directory() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("AEDE_PRESETS_DIR") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("AEDE_PRESETS_DIR must be absolute.".into());
        }
        return Ok(path);
    }
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    let base = base
        .filter(|p| p.is_absolute())
        .ok_or("Local preset configuration directory unavailable.")?;
    Ok(base.join("aede").join("dsp-presets"))
}
impl Store {
    /// Construct an adapter without creating directories or reading files.
    pub fn at(root: impl Into<PathBuf>, codec: Codec) -> Self {
        Self {
            files: DocumentStore::at(root),
            codec,
        }
    }
    /// Use the same local-user library in every host.
    pub fn shared(codec: Codec) -> Result<Self, String> {
        Ok(Self::at(default_directory()?, codec))
    }
    /// One bounded JSON operation. Failed mutations leave the previous library untouched.
    /// Mutations require the revision returned by `list`; built-ins are read-only.
    pub fn execute(&self, request: &str) -> Result<String, String> {
        let request = parse(request, MAX_DOCUMENT_BYTES)?;
        let before = self.files.read()?;
        let mut library = before
            .as_deref()
            .map(|text| Library::read(text, self.codec))
            .transpose()?
            .unwrap_or_else(|| Library::empty(self.codec));
        let (write, result) = library.execute(&request)?;
        if write {
            let bytes = library.document().to_string();
            self.files.replace(before.as_deref(), &bytes)?;
        }
        Ok(result.to_string())
    }
}

/// Private bounded snapshot shared by preset persistence and disposable external-data caches.
/// The caller owns the document format; filenames and optimistic publication stay fixed here.
pub struct DocumentStore {
    root: PathBuf,
}
impl DocumentStore {
    /// Select an isolated directory without accessing it.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    /// Read bounded regular-file UTF-8, refusing unsafe directory/file selections.
    pub fn read(&self) -> Result<Option<String>, String> {
        if let Ok(meta) = fs::symlink_metadata(&self.root)
            && (!meta.is_dir() || meta.file_type().is_symlink())
        {
            return Err("Unsafe preset directory.".into());
        }
        read(&self.root.join("library.json"))
    }

    /// Replace only the exact snapshot previously read. Failed/conflicting writes keep it intact.
    pub fn replace(&self, before: Option<&str>, after: &str) -> Result<(), String> {
        if after.len() > MAX_LIBRARY_BYTES {
            return Err("Local document exceeds 32 MiB.".into());
        }
        private_directory(&self.root)?;
        let _lock = Lock::new(self.root.join("library.lock"))?;
        if self.read()?.as_deref() != before {
            return Err("Preset library changed; refresh before editing.".into());
        }
        publish(&self.root, after.as_bytes())
    }
}

fn read(path: &Path) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_LIBRARY_BYTES as u64 {
        return Err("Unsafe or oversized preset library.".into());
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Preset library is not a regular file.".into());
    }
    let mut bytes = String::new();
    file.take(MAX_LIBRARY_BYTES as u64 + 1)
        .read_to_string(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_LIBRARY_BYTES {
        return Err("Preset library exceeds 32 MiB.".into());
    }
    Ok(Some(bytes))
}
fn private_directory(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|e| e.to_string())?;
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("Unsafe preset directory.".into());
    }
    Ok(())
}
fn create(path: &Path) -> Result<fs::File, String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|e| format!("Cannot reserve preset file (another editor may be active): {e}"))
}
struct Lock(PathBuf);
impl Lock {
    fn new(path: PathBuf) -> Result<Self, String> {
        create(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn publish(root: &Path, bytes: &[u8]) -> Result<(), String> {
    // The writer lock owns this staging name. Existing files are never truncated or deleted.
    let path = root.join("library.pending");
    let mut file = create(&path)?;
    let outcome = (|| {
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&path, root.join("library.json")).map_err(|e| e.to_string())
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&path);
    }
    outcome
}
