//! Private atomic profile publication; migration is admitted only by the exclusive launcher.
use super::{Configuration, random};
use crate::secret_storage::Codec;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
const LIMIT: u64 = 128 * 1024;
const PURPOSE: &str = "server-profile";
fn admit_metadata(meta: &fs::Metadata, directory: bool) -> Result<(), String> {
    if (directory && !meta.is_dir())
        || (!directory
            && (!meta.is_file() || meta.len() > LIMIT + crate::secret_storage::OVERHEAD as u64))
    {
        return Err("Profil serveur invalide ou lien symbolique refusé.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("Le profil serveur doit rester privé (0700/0600).".into());
        }
    }
    Ok(())
}
fn admit(path: &Path, directory: bool) -> Result<(), String> {
    admit_metadata(
        &fs::symlink_metadata(path).map_err(|_| "Profil serveur illisible.")?,
        directory,
    )
}
fn raw(root: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(root) {
        Ok(_) => admit(root, true)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Profil serveur illisible.".into()),
    }
    raw_file(&root.join("server.json"))
}
fn raw_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let before = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Profil serveur illisible.".into()),
    };
    admit_metadata(&before, false)?;
    let mut file = fs::File::open(path).map_err(|_| "Profil serveur illisible.")?;
    let opened = file.metadata().map_err(|_| "Profil serveur illisible.")?;
    admit_metadata(&opened, false)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != opened.dev() || before.ino() != opened.ino() {
            return Err("Profil serveur modifié pendant sa lecture.".into());
        }
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(LIMIT + crate::secret_storage::OVERHEAD as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Profil serveur illisible.")?;
    let after = file.metadata().map_err(|_| "Profil serveur illisible.")?;
    if bytes.len() as u64 != opened.len()
        || bytes.len() as u64 > LIMIT + crate::secret_storage::OVERHEAD as u64
        || opened.len() != after.len()
        || opened.modified().ok() != after.modified().ok()
    {
        return Err("Profil serveur trop volumineux ou modifié pendant sa lecture.".into());
    }
    Ok(Some(bytes))
}
fn decode(bytes: &[u8], storage: &Codec) -> Result<Configuration, String> {
    let plaintext;
    let bytes = if Codec::is_sealed(bytes) {
        plaintext = storage.open(PURPOSE, bytes)?;
        &plaintext
    } else {
        bytes
    };
    if bytes.len() as u64 > LIMIT {
        return Err("Profil serveur trop volumineux.".into());
    }
    let value: Configuration = serde_json::from_slice(bytes)
        .map_err(|_| "Profil serveur corrompu ; conservé sans modification.")?;
    value.validate()?;
    Ok(value)
}
pub(crate) fn read(root: &Path, storage: &Codec) -> Result<Configuration, String> {
    raw(root)?.as_deref().map_or_else(
        || Ok(Configuration::default()),
        |bytes| decode(bytes, storage),
    )
}
pub(crate) fn save(root: &Path, config: &Configuration, storage: &Codec) -> Result<(), String> {
    config.validate()?;
    let plaintext = serde_json::to_vec(config).map_err(|_| "Configuration invalide.")?;
    if plaintext.len() as u64 > LIMIT {
        return Err("Configuration trop volumineuse.".into());
    }
    let bytes = storage.seal(PURPOSE, &plaintext)?;
    publish(root, &bytes)
}
fn publish(root: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_file(root, "server.json", bytes)
}
fn publish_file(root: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    prepare_root(root)?;
    let path = root.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => admit(&path, false)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Profil serveur illisible.".into()),
    }
    let temporary = root.join(format!(".server-{}.tmp", random()?));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|_| "Écriture du profil impossible.")?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(test)]
        if name == "server.json" {
            super::test_support::before_initial_publication(root)?;
        }
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result.map_err(|_| "Publication du profil impossible.".into())
}
/// Preserve the exact admitted encrypted snapshot, rather than re-encrypting an archive with a different key.
pub(crate) fn archive(root: &Path, destination: &Path, storage: &Codec) -> Result<(), String> {
    let bytes = raw(root)?.ok_or("Profil serveur absent.")?;
    decode(&bytes, storage)?;
    if !Codec::is_sealed(&bytes) {
        return Err("Le profil doit être chiffré avant son archivage.".into());
    }
    publish(destination, &bytes)
}
pub(crate) fn prepare_root(root: &Path) -> Result<(), String> {
    if !root.exists() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(root)
            .map_err(|_| "Création du profil impossible.")?;
    }
    admit(root, true)
}
fn archives(root: &Path, mut visit: impl FnMut(&Path) -> Result<(), String>) -> Result<(), String> {
    let path = root.join("archives");
    match fs::symlink_metadata(&path) {
        Ok(_) => admit(&path, true)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Archives du profil illisibles.".into()),
    }
    for entry in fs::read_dir(path).map_err(|_| "Archives du profil illisibles.")? {
        let entry = entry.map_err(|_| "Archives du profil illisibles.")?;
        // Only the archive names created by this application are managed here.
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        admit(&entry.path(), true)?;
        visit(&entry.path())?;
    }
    Ok(())
}
fn migrate(root: &Path, storage: &Codec) -> Result<(), String> {
    // Preflight every existing archive before creating a key for a missing current profile.
    // A missing vault must never be replaced merely because server.json was removed.
    let preflight = |path: &Path| {
        read(path, storage)?;
        temporaries(path, storage, false)
    };
    preflight(root)?;
    archives(root, preflight)?;
    let seal_existing = |path: &Path| {
        if let Some(bytes) = raw(path)?
            && !Codec::is_sealed(&bytes)
        {
            let config = decode(&bytes, storage)?;
            save(path, &config, storage)?;
        }
        temporaries(path, storage, true)
    };
    if raw(root)?.is_none() {
        save(root, &Configuration::default(), storage)?;
    }
    seal_existing(root)?;
    archives(root, seal_existing)
}
// Earlier versions could leave a partially written plaintext staging file after a crash.
// Preserve its exact bytes, including incomplete JSON, while encrypting only managed names.
fn temporaries(root: &Path, storage: &Codec, apply: bool) -> Result<(), String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root).map_err(|_| "Profil serveur illisible.")? {
        let entry = entry.map_err(|_| "Profil serveur illisible.")?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(id) = name
            .strip_prefix(".server-")
            .and_then(|n| n.strip_suffix(".tmp"))
        else {
            continue;
        };
        if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        names.push(name.to_owned());
    }
    // Snapshot names first: atomic replacement also creates and removes staging entries here.
    for name in names {
        let bytes = raw_file(&root.join(&name))?.ok_or("Profil temporaire absent.")?;
        if Codec::is_sealed(&bytes) {
            // A crash can truncate an encrypted staging file. It remains encrypted and
            // must not prevent opening the valid published profile, nor authorize a new key.
            storage.require_existing_key()?;
        } else {
            if bytes.len() as u64 > LIMIT {
                return Err("Profil temporaire trop volumineux.".into());
            }
            if apply {
                publish_file(root, &name, &storage.seal(PURPOSE, &bytes)?)?;
            }
        }
    }
    Ok(())
}
pub(crate) struct ProfileLock(fs::File);
impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
pub(crate) fn lock(root: &Path, storage: &Codec) -> Result<ProfileLock, String> {
    // Reads before ownership never migrate or publish a default configuration.
    read(root, storage)?;
    prepare_root(root)?;
    let path = root.join("desktop.lock");
    match fs::symlink_metadata(&path) {
        Ok(_) => admit(&path, false)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Verrou du profil illisible.".into()),
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|_| "Verrou du profil indisponible.")?;
    file.try_lock()
        .map_err(|_| "Une autre application Aède utilise déjà ce profil.".to_string())?;
    let lock = ProfileLock(file);
    read(root, storage)?;
    migrate(root, storage)?;
    Ok(lock)
}
