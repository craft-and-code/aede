//! Private immutable originals; inventory metadata and full backups retain their exact identities.
use super::*;
use md5::{Digest, Md5};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
/// Managed directory for private original photographs inside the data folder.
pub const DIRECTORY: &str = "physical-photos";
/// Maximum admitted original bytes, independent of the response thumbnail.
pub const MAX_PHOTO_BYTES: usize = 6 * 1024 * 1024;
const MAX_BACKUP_BYTES: usize = 256 * 1024 * 1024;
/// Hex transport avoids introducing another encoding dependency; originals remain binary on disk.
pub fn encode(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 15)]));
    }
    out
}
/// Decode bounded transport bytes without trusting filename extensions.
pub fn decode(value: &str) -> Result<Vec<u8>, StoreError> {
    if !value.len().is_multiple_of(2) || value.len() > MAX_PHOTO_BYTES * 2 {
        return Err(failure("invalid physical photo size"));
    }
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            let digit = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            };
            Ok(digit(p[0]).ok_or(failure("invalid photo encoding"))? * 16
                + digit(p[1]).ok_or(failure("invalid photo encoding"))?)
        })
        .collect()
}
fn components(owner: &str, item: &str, photo: &Photo) -> Result<[String; 4], StoreError> {
    if owner.is_empty()
        || owner.len() > 256
        || !valid_id(item)
        || !valid_id(&photo.id)
        || !["jpg", "png"].contains(&photo.extension.as_str())
    {
        return Err(failure("invalid physical photo identity"));
    }
    Ok([
        DIRECTORY.into(),
        format!("{:x}", Md5::digest(owner.as_bytes())),
        item.into(),
        format!("{}.{}", photo.id, photo.extension),
    ])
}
fn path(
    data: &Path,
    owner: &str,
    item: &str,
    photo: &Photo,
    create: bool,
) -> Result<PathBuf, StoreError> {
    let mut path = data.canonicalize()?;
    let parts = components(owner, item, photo)?;
    for part in &parts[..3] {
        path.push(part);
        if create && !path.try_exists()? {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&path)?;
        }
        let meta = std::fs::symlink_metadata(&path)?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(failure("unsafe physical photo folder"));
        }
    }
    path.push(&parts[3]);
    Ok(path)
}
/// Validate decoded pixels before an immutable original is atomically admitted.
pub fn save(
    data: &Path,
    owner: &str,
    item: &str,
    photo: &Photo,
    bytes: &[u8],
) -> Result<(), StoreError> {
    if bytes.len() > MAX_PHOTO_BYTES {
        return Err(failure("physical photo exceeds 6 MiB"));
    }
    crate::image::validate(bytes, &photo.extension)
        .map_err(|_| failure("invalid physical photo pixels"))?;
    let path = path(data, owner, item, photo, true)?;
    if path.try_exists()? {
        if read(data, owner, item, photo)? == bytes {
            return Ok(());
        }
        return Err(failure("physical photo already exists"));
    }
    crate::atomic_file::write(&path, bytes)?;
    Ok(())
}
/// Read one admitted original beneath its owner-private managed directory.
pub fn read(data: &Path, owner: &str, item: &str, photo: &Photo) -> Result<Vec<u8>, StoreError> {
    let path = path(data, owner, item, photo, false)?;
    read_original(&path, |path| std::fs::File::open(path))
}

fn read_original(
    path: &Path,
    open: impl FnOnce(&Path) -> std::io::Result<std::fs::File>,
) -> Result<Vec<u8>, StoreError> {
    use crate::scan::same_file_snapshot;

    let before = std::fs::symlink_metadata(path)?;
    if !before.is_file() || before.len() > MAX_PHOTO_BYTES as u64 {
        return Err(failure("unsafe physical photo file"));
    }
    let file = open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || !same_file_snapshot(&before, &opened) {
        return Err(failure("physical photo changed while reading"));
    }
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_PHOTO_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PHOTO_BYTES {
        return Err(failure("physical photo exceeds 6 MiB"));
    }
    let current = std::fs::symlink_metadata(path)?;
    if bytes.len() as u64 != opened.len()
        || !current.is_file()
        || !same_file_snapshot(&opened, &file.metadata()?)
        || !same_file_snapshot(&opened, &current)
    {
        return Err(failure("physical photo changed while reading"));
    }
    Ok(bytes)
}
/// One complete original held by a self-contained backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    /// Immutable personal owner; never selected by HTTP input.
    pub owner: String,
    /// Exact immutable identity of the referring copy.
    pub item: String,
    /// Validated persisted photo value.
    pub photo: Photo,
    /// Bounded exact original bytes encoded for a full backup.
    pub hex: String,
}
/// A complete archive requires readable, valid originals within its byte budget.
pub fn capture(data: &Path, rows: &[Record]) -> Result<Option<Vec<Asset>>, StoreError> {
    capture_with_budget(data, rows, MAX_BACKUP_BYTES)
}
/// Capture originals within a caller's smaller envelope budget, without allocating its excess.
pub fn capture_with_budget(
    data: &Path,
    rows: &[Record],
    byte_limit: usize,
) -> Result<Option<Vec<Asset>>, StoreError> {
    let mut out = vec![];
    let mut total = 0;
    for row in rows {
        for photo in &row.photos {
            let bytes = read(data, &row.owner, &row.id, photo)?;
            total += bytes.len();
            if total > byte_limit.min(MAX_BACKUP_BYTES) {
                return Err(failure("physical photos exceed the backup byte budget"));
            }
            crate::image::validate(&bytes, &photo.extension)
                .map_err(|_| failure("invalid physical photo original"))?;
            out.push(Asset {
                owner: row.owner.clone(),
                item: row.id.clone(),
                photo: photo.clone(),
                hex: encode(&bytes),
            });
        }
    }
    Ok((!out.is_empty()).then_some(out))
}
/// Validate identities, byte budgets and every decoded original before restoration.
pub fn validate_archive(rows: &[Asset]) -> Result<(), StoreError> {
    let mut seen = BTreeSet::new();
    let mut total = 0;
    for row in rows {
        components(&row.owner, &row.item, &row.photo)?;
        if !seen.insert((&row.owner, &row.item, &row.photo.id)) {
            return Err(failure("duplicate physical photo in backup"));
        }
        let bytes = decode(&row.hex)?;
        total += bytes.len();
        if total > MAX_BACKUP_BYTES {
            return Err(failure("physical photo backup exceeds its budget"));
        }
        crate::image::validate(&bytes, &row.photo.extension)
            .map_err(|_| failure("invalid physical photo in backup"))?;
    }
    Ok(())
}

/// Require a one-to-one match between the original images and their inventory records.
pub(crate) fn match_records(items: &[Record], assets: &[Asset]) -> Result<(), StoreError> {
    let mut expected = BTreeMap::new();
    for row in items {
        for photo in &row.photos {
            let key = (row.owner.as_str(), row.id.as_str(), photo.id.as_str());
            if expected.insert(key, photo).is_some() {
                return Err(failure("duplicate physical photo reference in backup"));
            }
        }
    }
    for asset in assets {
        let key = (
            asset.owner.as_str(),
            asset.item.as_str(),
            asset.photo.id.as_str(),
        );
        match expected.remove(&key) {
            Some(photo) if photo == &asset.photo => {}
            Some(_) => {
                return Err(failure(
                    "physical photo metadata differs from its backup record",
                ));
            }
            None => return Err(failure("physical photo has no matching record in backup")),
        }
    }
    if !expected.is_empty() {
        return Err(failure("physical photo missing from backup"));
    }
    Ok(())
}

/// Refuse destination collisions and unsafe existing ancestors before any backup part is published.
pub fn preflight(data: &Path, rows: &[Asset]) -> Result<(), StoreError> {
    validate_archive(rows)?;
    for row in rows {
        match read(data, &row.owner, &row.item, &row.photo) {
            Ok(bytes) if bytes == decode(&row.hex)? => {}
            Ok(_) => return Err(failure("physical photo already exists")),
            Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
/// Restore immutable originals before publishing their referring personal records.
pub fn restore(data: &Path, rows: &[Asset]) -> Result<(), StoreError> {
    validate_archive(rows)?;
    for row in rows {
        save(data, &row.owner, &row.item, &row.photo, &decode(&row.hex)?)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "physical_assets_tests.rs"]
mod tests;
