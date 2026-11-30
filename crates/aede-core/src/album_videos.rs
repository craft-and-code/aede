//! Additional videos adjacent to a confirmed album edition.
use super::*;
use std::io::{Seek, SeekFrom};

const MAX_VIDEO_BYTES: u64 = 128 * 1024 * 1024;
const CHUNK_BYTES: u64 = 512 * 1024;
const COMPACT_CHUNK_BYTES: u64 = 2 * 1024 * 1024;

/// Metadata for a separate video, independent of the audio queue.
pub struct Video {
    /// Opaque identity of the current source file.
    pub id: String,
    /// Stable edition-relative key for the account's album playback selection.
    pub selection_key: String,
    /// Display filename.
    pub name: String,
    /// Duration from the movie header, when known.
    pub duration_ms: Option<u64>,
    /// Total source bytes.
    pub bytes: u64,
    /// Media type of the verified source container.
    pub mime: &'static str,
}

/// Bounded immutable segment of the selected video.
pub struct VideoChunk {
    /// Bytes starting at the requested offset.
    pub bytes: Vec<u8>,
    /// Offset of the next segment, or EOF.
    pub next_offset: Option<u64>,
}

/// An admitted adjacent video, available for bounded random-access reads.
pub struct OpenVideo {
    source: Booklet,
    file: fs::File,
    mime: &'static str,
}

impl OpenVideo {
    /// Exact original size used to resolve HTTP ranges.
    pub fn size(&self) -> u64 {
        self.source.bytes
    }

    /// Media type of the verified source container.
    pub fn mime(&self) -> &'static str {
        self.mime
    }

    /// Read up to 2 MiB and confirm that the original still has its captured identity.
    pub fn read(&mut self, offset: u64, limit: u64) -> Result<Vec<u8>, Error> {
        if offset >= self.size() || limit == 0 {
            return Err(Error::Unavailable);
        }
        if offset == 0 {
            inspect(&mut self.file, &self.source)?;
        }
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(|_| Error::Changed)?;
        let count = (self.size() - offset).min(limit).min(COMPACT_CHUNK_BYTES);
        let mut bytes = vec![0; count as usize];
        self.file
            .read_exact(&mut bytes)
            .map_err(|_| Error::Changed)?;
        if entry(self.source.path.clone())?.id != self.source.id {
            return Err(Error::Changed);
        }
        Ok(bytes)
    }
}

/// Admit media containers only, with a short content check before serving their bytes.
fn container(name: &str) -> Option<&'static str> {
    if name.starts_with('.') {
        return None;
    }
    Some(
        match Path::new(name)
            .extension()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "mp4" | "m4v" | "f4v" => "video/mp4",
            "mov" | "qt" => "video/quicktime",
            "3gp" | "3gpp" => "video/3gpp",
            "3g2" | "3gpp2" => "video/3gpp2",
            "mkv" => "video/x-matroska",
            "webm" => "video/webm",
            "avi" | "divx" => "video/x-msvideo",
            "mpg" | "mpeg" | "mpe" | "mpv" | "vob" | "m2v" | "m2p" => "video/mpeg",
            "ts" | "m2ts" | "mts" => "video/mp2t",
            "ogv" | "ogm" => "video/ogg",
            "wmv" | "asf" => "video/x-ms-asf",
            "flv" => "video/x-flv",
            "mxf" => "video/x-mxf",
            "rm" | "rmvb" => "video/vnd.rn-realvideo",
            "nut" => "video/x-nut",
            "dv" => "video/dv",
            _ => return None,
        },
    )
}

fn inspect(file: &mut fs::File, source: &Booklet) -> Result<(&'static str, Option<u64>), Error> {
    let mime = container(&source.name).ok_or(Error::Unavailable)?;
    if matches!(
        mime,
        "video/mp4" | "video/quicktime" | "video/3gpp" | "video/3gpp2"
    ) {
        let duration =
            crate::tags::mp4::video_duration(file, source.bytes).map_err(|_| Error::Unavailable)?;
        return Ok((mime, duration));
    }
    let mut header = [0; 620];
    let length = source.bytes.min(header.len() as u64) as usize;
    file.read_exact(&mut header[..length])
        .map_err(|_| Error::Changed)?;
    let header = &header[..length];
    let valid = match mime {
        "video/x-matroska" | "video/webm" => header.starts_with(b"\x1a\x45\xdf\xa3"),
        "video/x-msvideo" => header.starts_with(b"RIFF") && header.get(8..12) == Some(b"AVI "),
        "video/mpeg" => matches!(header, [0, 0, 1, 0xba | 0xb3, ..]),
        "video/mp2t" => [(0, 188), (4, 192), (0, 204)]
            .iter()
            .any(|&(offset, width)| {
                (0..3).all(|packet| header.get(offset + packet * width) == Some(&0x47))
            }),
        "video/ogg" => header.starts_with(b"OggS"),
        "video/x-ms-asf" => {
            header.starts_with(b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9\x00\xaa\x00\x62\xce\x6c")
        }
        "video/x-flv" => header.starts_with(b"FLV\x01"),
        "video/x-mxf" => header.starts_with(b"\x06\x0e\x2b\x34\x02\x05\x01\x01"),
        "video/vnd.rn-realvideo" => header.starts_with(b".RMF"),
        "video/x-nut" => header.starts_with(b"nut/multimedia container\0"),
        "video/dv" => header.starts_with(b"\x1f\x07\x00"),
        _ => false,
    };
    valid.then_some((mime, None)).ok_or(Error::Unavailable)
}

impl AlbumSource {
    fn video_files(&self) -> Result<Vec<Booklet>, Error> {
        let mut files = std::collections::BTreeMap::new();
        for folder in &self.folders {
            let entries = match discover_named(folder, &self.roots, &self.excluded, |name| {
                container(name).is_some()
            }) {
                Ok(entries) => entries,
                Err(Error::Unavailable) => continue,
                Err(error) => return Err(error),
            };
            for entry in entries {
                files.insert(entry.id.clone(), entry);
            }
            if files.len() > 32 {
                return Err(Error::TooLarge);
            }
        }
        let mut files: Vec<_> = files.into_values().collect();
        files.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Ok(files)
    }

    /// Read movie headers only. No video payload is transferred.
    pub fn videos(&self) -> Result<Vec<Video>, Error> {
        Ok(self
            .video_files()?
            .into_iter()
            .filter_map(|entry| {
                let mut file = open(&entry).ok()?;
                let (mime, duration_ms) = inspect(&mut file, &entry).ok()?;
                Some(Video {
                    selection_key: self.video_selection_key(&entry.path),
                    id: entry.id,
                    name: entry.name,
                    bytes: entry.bytes,
                    duration_ms,
                    mime,
                })
            })
            .collect())
    }

    fn video_selection_key(&self, path: &Path) -> String {
        let relative = self
            .roots
            .iter()
            .filter_map(|root| path.strip_prefix(root).ok())
            .min_by_key(|p| p.components().count())
            .unwrap_or(path);
        let mut hash = 0xcbf29ce484222325_u64;
        for byte in relative.as_os_str().as_encoded_bytes() {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
        format!("{hash:016x}")
    }
    /// Resolve one current regular adjacent video by its stable library-relative selection key.
    pub fn video_tag_path(&self, key: &str) -> Result<PathBuf, Error> {
        let mut entries = self
            .video_files()?
            .into_iter()
            .filter(|entry| self.video_selection_key(&entry.path) == key);
        let entry = entries.next().ok_or(Error::Changed)?;
        if entries.next().is_some() {
            return Err(Error::Changed);
        }
        let mut file = open(&entry)?;
        inspect(&mut file, &entry)?;
        Ok(entry.path)
    }
    /// Open only a confirmed adjacent video with the exact opaque identity.
    pub fn open_video(&self, id: &str) -> Result<OpenVideo, Error> {
        let selected = self
            .video_files()?
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or(Error::Changed)?;
        let file = open(&selected)?;
        let mime = container(&selected.name).ok_or(Error::Unavailable)?;
        Ok(OpenVideo {
            source: selected,
            file,
            mime,
        })
    }

    /// Recheck the source identity before and after reading each legacy segment.
    pub fn video_chunk(&self, id: &str, offset: u64, compact: bool) -> Result<VideoChunk, Error> {
        let chunk_bytes = if compact {
            COMPACT_CHUNK_BYTES
        } else {
            CHUNK_BYTES
        };
        let mut selected = self.open_video(id)?;
        if selected.size() > MAX_VIDEO_BYTES {
            return Err(Error::TooLarge);
        }
        if !offset.is_multiple_of(chunk_bytes) {
            return Err(Error::Unavailable);
        }
        let bytes = selected.read(offset, chunk_bytes)?;
        let next = offset + bytes.len() as u64;
        Ok(VideoChunk {
            bytes,
            next_offset: (next < selected.size()).then_some(next),
        })
    }
}

fn open(selected: &Booklet) -> Result<fs::File, Error> {
    let file = crate::tags::bytes::open_regular(&selected.path).map_err(|_| Error::Changed)?;
    let meta = file.metadata().map_err(|_| Error::Changed)?;
    if stamp(selected.path.clone(), &meta)?.id != selected.id {
        return Err(Error::Changed);
    }
    Ok(file)
}
