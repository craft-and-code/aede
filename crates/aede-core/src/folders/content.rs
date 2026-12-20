//! Revision-bound small reads shared by preview and streaming download adapters.
use super::*;
use std::io::{Read, Seek, SeekFrom};
/// Maximum decoded bytes per response, independent of the file's total size.
pub const CHUNK_BYTES: usize = 64 * 1024;
/// One current file segment; a changed revision refuses mixed-version downloads.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    /// Requested opaque selector.
    pub id: String,
    /// File basename, not an authorized client destination.
    pub name: String,
    /// Original file size.
    pub size: u64,
    /// Precise metadata identity, not a cryptographic content digest.
    pub revision: String,
    /// Byte offset of this segment.
    pub offset: u64,
    /// Exact original bytes, bounded by CHUNK_BYTES.
    pub bytes: Vec<u8>,
    /// Next byte offset, or verified EOF.
    pub next_offset: Option<u64>,
}
fn revision(id: &str, metadata: &fs::Metadata) -> Result<String, Error> {
    let mut hash = Md5::new();
    hash.update(id.as_bytes());
    hash.update(metadata.len().to_le_bytes());
    hash.update(format!("{:?}", metadata.modified().map_err(Error::io)?));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(metadata.dev().to_le_bytes());
        hash.update(metadata.ino().to_le_bytes());
        hash.update(metadata.ctime().to_le_bytes());
        hash.update(metadata.ctime_nsec().to_le_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}
impl Scope {
    /// Validate the current file and return its size and download revision without reading bytes.
    pub fn file_revision(&self, id: &str) -> Result<(u64, String), Error> {
        let held = self.read_chunk_bounded(id, 0, None, 0)?;
        Ok((held.size, held.revision))
    }

    /// Read a regular file without following child links; hosts recheck their owner before reply.
    pub fn read_chunk(
        &self,
        id: &str,
        offset: u64,
        expected: Option<&str>,
    ) -> Result<Chunk, Error> {
        self.read_chunk_bounded(id, offset, expected, CHUNK_BYTES)
    }

    fn read_chunk_bounded(
        &self,
        id: &str,
        offset: u64,
        expected: Option<&str>,
        byte_limit: usize,
    ) -> Result<Chunk, Error> {
        if offset != 0 && expected.is_none() {
            return Err(Error::Invalid);
        }
        let target = self.resolve(id)?;
        if target.directory {
            return Err(Error::Invalid);
        }
        let before = fs::symlink_metadata(&target.path).map_err(Error::io)?;
        if !before.is_file() {
            return Err(Error::Unavailable);
        }
        let held = revision(id, &before)?;
        if expected.is_some_and(|e| e != held) || offset > before.len() {
            return Err(Error::Changed);
        }
        let mut file = fs::File::open(&target.path).map_err(Error::io)?;
        let opened = file.metadata().map_err(Error::io)?;
        if !opened.is_file() || revision(id, &opened)? != held {
            return Err(Error::Changed);
        }
        let count = (before.len() - offset).min(byte_limit as u64) as usize;
        let mut bytes = vec![0; count];
        if count > 0 {
            file.seek(SeekFrom::Start(offset)).map_err(Error::io)?;
            file.read_exact(&mut bytes).map_err(|_| Error::Changed)?;
        }
        if self.resolve(id)?.path != target.path
            || revision(id, &file.metadata().map_err(|_| Error::Changed)?)? != held
            || revision(
                id,
                &fs::symlink_metadata(&target.path).map_err(|_| Error::Changed)?,
            )? != held
        {
            return Err(Error::Changed);
        }
        self.confirm()?;
        let next = offset + bytes.len() as u64;
        Ok(Chunk {
            id: id.into(),
            name: target
                .path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or(Error::Invalid)?
                .into(),
            size: before.len(),
            revision: held,
            offset,
            bytes,
            next_offset: (next < before.len()).then_some(next),
        })
    }
}
