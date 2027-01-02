//! Read-only audio members of ISO 9660/Joliet/Rock Ridge and UDF 1.02 images.
//!
//! Internal names are coordinates, never host filesystem paths. Audio parsers
//! currently require a regular file, so only the selected member is streamed
//! to an isolated temporary file; the complete image is never extracted.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::tags::RawTags;

const BLOCK: u64 = 2048;
const MAX_DIRECTORY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 64;

/// Cached audio metadata; its pathname remains the physical image pathname.
#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    /// The selected filesystem, independent of each member's audio container.
    pub filesystem: String,
    /// Exact, sorted internal member names and their own audio metadata.
    pub entries: Vec<Entry>,
}

impl Metadata {
    /// Look up a retained exact name in the deterministic sorted index.
    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries
            .binary_search_by(|entry| entry.path.as_str().cmp(path))
            .ok()
            .and_then(|index| self.entries.get(index))
    }
}

/// One ordinary encoded audio file inside a data image.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Slash-separated relative name, not an operating-system pathname.
    pub path: String,
    /// Encoded member bytes, not the image size.
    pub size: u64,
    /// Metadata read from this member alone.
    pub tags: RawTags,
    pub(crate) cue: Option<crate::cue::Range>,
    pub(crate) chapter: Option<crate::bluray::Range>,
}

/// Exact original-file export coordinates, separate from a host pathname.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// Exact slash-separated member name.
    pub path: String,
    /// Expected encoded length.
    pub size: u64,
    /// Cached codec used only when planning a conversion.
    pub codec: String,
}

impl Entry {
    /// Whether this selection is a timed track from a CUE sheet.
    pub fn is_cue(&self) -> bool {
        self.cue.is_some()
    }

    /// Whether this selection is an interval of a longer programme: a CUE track
    /// or a chapter of a disc or film. It is not a separately encoded file.
    pub fn is_timed(&self) -> bool {
        self.is_cue() || self.chapter.is_some()
    }

    /// Member title for display, with a numbered fallback for untitled timed tracks.
    pub fn display_title(&self) -> Option<Cow<'_, str>> {
        crate::tags::first_text_value(self.tags.all("title"))
            .map(Cow::Borrowed)
            .or_else(|| {
                let chapter = self.chapter.as_ref().map(|range| range.number);
                self.cue
                    .as_ref()
                    .map(|range| u32::from(range.number))
                    .or(chapter)
                    .map(|number| Cow::Owned(format!("Track {number}")))
            })
    }

    /// Source timing identity for caches and in-flight playback checks.
    pub fn cue_frames(&self) -> Option<(u64, u64)> {
        self.cue.as_ref().map(|range| (range.start, range.end))
    }

    /// Validate a CUE interval against its current sheet and recording.
    pub fn validate_cue_source(&self, source: &Path) -> Result<(), String> {
        if let Some(range) = &self.cue {
            crate::cue::Playback::open_checked_decoder(source, self, range)?;
        }
        Ok(())
    }

    /// Validate a timed interval against its current sheet or playlist without decoding audio.
    /// Ordinary image members have no separate boundaries to check.
    pub fn validate_timed_source(&self, source: &Path) -> Result<(), String> {
        self.validate_cue_source(source)?;
        if let Some(range) = &self.chapter {
            #[cfg(feature = "experimental-ac3")]
            if crate::film_chapters::is_film(source) {
                return crate::film_chapters::Playback::checked(source, self, range);
            }
            crate::bluray::Playback::checked(source, self, range)?;
        }
        Ok(())
    }

    /// Retain lightweight coordinates for an original-file copy plan.
    pub fn selection(&self) -> Selection {
        Selection {
            path: self.path.clone(),
            size: self.size,
            codec: self.tags.properties.codec.clone(),
        }
    }
    /// Bounded per-occurrence playback metadata, excluding lyrics and unrelated tags.
    pub fn for_playback(&self) -> Result<Self, &'static str> {
        let fields = self.tags.fields.iter().filter(|(name, _)| {
            name.starts_with("replaygain_") || name.starts_with("r128_") || name.as_str() == "title"
        });
        let mut tags = RawTags {
            properties: self.tags.properties.clone(),
            ..RawTags::default()
        };
        let mut bytes = 0usize;
        for (name, values) in fields {
            for value in values {
                bytes = bytes.saturating_add(name.len()).saturating_add(value.len());
                if bytes > 16384 {
                    return Err("image member playback metadata exceeds its budget");
                }
            }
            tags.fields.insert(name.clone(), values.clone());
        }
        Ok(Self {
            path: self.path.clone(),
            size: self.size,
            tags,
            cue: self.cue.clone(),
            chapter: self.chapter.clone(),
        })
    }
}

/// Seekable original encoded bytes of one file, without extracting the image.
pub struct Reader {
    source: File,
    snapshot: std::fs::Metadata,
    member: Member,
    position: u64,
    failed: bool,
}

impl Reader {
    /// Open a protected ordinary image and revalidate the requested member.
    pub fn open(image: &Path, selection: &Selection) -> io::Result<Self> {
        let file = crate::tags::bytes::open_regular(image).map_err(external)?;
        Self::from_file(file, selection)
    }

    /// Use an already retained descriptor; the caller owns pathname admission.
    pub fn from_file(mut source: File, selection: &Selection) -> io::Result<Self> {
        if !valid_member(&selection.path) {
            return Err(invalid("invalid image member coordinate"));
        }
        let snapshot = source.metadata()?;
        if !snapshot.is_file() {
            return Err(invalid("image source must be a regular file"));
        }
        let layout = layout(&mut source)?;
        let member = layout
            .members
            .into_iter()
            .find(|m| m.path == selection.path && m.size == selection.size)
            .ok_or_else(|| invalid("image member changed or is unavailable"))?;
        if !crate::scan::same_file_snapshot(&snapshot, &source.metadata()?) {
            return Err(invalid("image changed while its filesystem was opened"));
        }
        Ok(Self {
            source,
            snapshot,
            member,
            position: 0,
            failed: false,
        })
    }

    /// Encoded member bytes, independent of the physical image size.
    pub fn len(&self) -> u64 {
        self.member.size
    }
    /// Whether the retained member is empty.
    pub fn is_empty(&self) -> bool {
        self.member.size == 0
    }
    /// Confirm descriptor and pathname identity before publishing an export.
    pub fn validate_source(&self, image: &Path) -> io::Result<()> {
        self.validate_descriptor()?;
        if !crate::scan::same_file_snapshot(&self.snapshot, &std::fs::metadata(image)?) {
            return Err(invalid("image source changed during member export"));
        }
        Ok(())
    }
    fn validate_descriptor(&self) -> io::Result<()> {
        if !crate::scan::same_file_snapshot(&self.snapshot, &self.source.metadata()?) {
            return Err(invalid("image source changed during member read"));
        }
        Ok(())
    }
    fn read_inner(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let wanted = buffer
            .len()
            .min(usize::try_from(self.len() - self.position).unwrap_or(usize::MAX));
        let mut logical = 0u64;
        let mut copied = 0usize;
        for &(offset, length) in &self.member.extents {
            if self.position >= logical + length {
                logical += length;
                continue;
            }
            let within = self.position - logical;
            let count =
                (wanted - copied).min(usize::try_from(length - within).unwrap_or(usize::MAX));
            self.source.seek(SeekFrom::Start(offset + within))?;
            self.source
                .read_exact(&mut buffer[copied..copied + count])?;
            self.position += count as u64;
            copied += count;
            logical += length;
            if copied == wanted {
                break;
            }
        }
        if copied != wanted {
            return Err(invalid("incomplete image member read"));
        }
        if self.position == self.len() {
            self.validate_descriptor()?;
        }
        Ok(copied)
    }
}
impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.failed {
            return Err(invalid("image member reader is retired"));
        }
        if buffer.is_empty() {
            return Ok(0);
        }
        let result = self.read_inner(buffer);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
impl Seek for Reader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        if self.failed {
            return Err(invalid("image member reader is retired"));
        }
        let position = match position {
            SeekFrom::Start(at) => i128::from(at),
            SeekFrom::Current(delta) => i128::from(self.position) + i128::from(delta),
            SeekFrom::End(delta) => i128::from(self.len()) + i128::from(delta),
        };
        if position < 0 || position > i128::from(self.len()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek exceeds image member bounds",
            ));
        }
        self.position = position as u64;
        Ok(self.position)
    }
}

#[derive(Debug, Clone)]
struct Member {
    path: String,
    size: u64,
    extents: Vec<(u64, u64)>,
}

struct Layout {
    filesystem: String,
    members: Vec<Member>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
fn external(error: impl std::fmt::Display) -> io::Error {
    invalid(error.to_string())
}

fn iso_error(error: hadris_iso::Error) -> io::Error {
    let kind = if error.source_ref().is_some() {
        error.kind().into()
    } else {
        io::ErrorKind::InvalidData
    };
    io::Error::new(kind, error.to_string())
}
fn udf_error(error: hadris_udf::Error) -> io::Error {
    match error {
        hadris_udf::Error::Io(error) => iso_error(error),
        other => external(other),
    }
}
fn tag_error(error: io::Error) -> crate::tags::TagError {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::Unsupported | io::ErrorKind::UnexpectedEof => {
            crate::tags::TagError::MalformedDetail(error.to_string())
        }
        _ => crate::tags::TagError::Io(error),
    }
}

/// Validate a coordinate without normalizing or following image symlinks.
pub fn valid_member(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 16_384
        && path.split('/').all(|part| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && !part.contains(['\\', '\0', ':'])
                && !part.chars().any(char::is_control)
        })
}

/// Stable entity coordinate; the host image pathname is kept separately.
pub fn key(image: &str, member: &str) -> String {
    format!("image:{}:{image}:{member}", image.len())
}

/// Read every admitted audio member without changing the source image.
pub fn inspect(path: &Path) -> Result<Metadata, crate::tags::TagError> {
    let mut source = crate::tags::bytes::open_regular(path)?;
    inspect_from_file(&mut source)
}

pub(crate) fn inspect_from_file(source: &mut File) -> Result<Metadata, crate::tags::TagError> {
    let layout = layout(source).map_err(tag_error)?;
    let mut entries = Vec::new();
    for member in &layout.members {
        if !crate::tags::is_audio_path(Path::new(&member.path))
            || Path::new(&member.path)
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("iso"))
        {
            continue;
        }
        let temporary = materialize(source, member, || false).map_err(tag_error)?;
        let tags =
            crate::tags::read_audio_member(temporary.path()).map_err(|error| match error {
                crate::tags::TagError::Io(error) => tag_error(error),
                other => other,
            })?;
        if tags.sacd.is_some() || tags.data_image.is_some() {
            return Err(invalid("nested optical images are not audio members").into());
        }
        entries.push(Entry {
            path: member.path.clone(),
            size: member.size,
            tags,
            cue: None,
            chapter: None,
        });
    }
    Ok(Metadata {
        filesystem: layout.filesystem,
        entries,
    })
}

pub(crate) fn has_signature(source: &mut File) -> io::Result<bool> {
    let (iso, udf) = signatures(source)?;
    Ok(iso || udf)
}

fn signatures(source: &mut File) -> io::Result<(bool, bool)> {
    let mut udf = false;
    let mut iso = false;
    for sector in 16..80 {
        let mut descriptor = [0; 7];
        source.seek(SeekFrom::Start(sector * BLOCK))?;
        if let Err(error) = source.read_exact(&mut descriptor) {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                break;
            }
            return Err(error);
        }
        iso |= &descriptor[1..6] == b"CD001";
        udf |= matches!(&descriptor[1..6], b"NSR02" | b"NSR03");
        if sector == 16 && !iso && !udf && &descriptor[1..6] != b"BEA01" {
            break;
        }
    }
    source.rewind()?;
    Ok((iso, udf))
}

/// An isolated, automatically removed regular-file view of one audio member.
/// Keep this guard alive until all consumers of [`Self::path`] have closed.
pub struct Materialized(crate::copy::TemporaryOutput);
impl Materialized {
    /// Reopen and select an exact internal name, refusing stale cached sizes.
    pub fn open(image: &Path, member: &str, size: u64) -> io::Result<Self> {
        Self::open_cancellable(image, member, size, || false)
    }

    /// Stop staging cooperatively between bounded payload chunks.
    pub fn open_cancellable(
        image: &Path,
        member: &str,
        size: u64,
        mut cancelled: impl FnMut() -> bool,
    ) -> io::Result<Self> {
        if cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "image member staging cancelled",
            ));
        }
        if !valid_member(member) {
            return Err(invalid("invalid image member coordinate"));
        }
        let mut source = crate::tags::bytes::open_regular(image).map_err(external)?;
        let before = source.metadata()?;
        let layout = layout(&mut source)?;
        let found = layout
            .members
            .iter()
            .find(|m| m.path == member && m.size == size)
            .ok_or_else(|| invalid("image member changed or is unavailable"))?;
        let result = materialize(&mut source, found, &mut cancelled)?;
        if !crate::scan::same_file_snapshot(&before, &source.metadata()?)
            || !crate::scan::same_file_snapshot(&before, &std::fs::metadata(image)?)
        {
            return Err(invalid("image changed while its member was staged"));
        }
        if cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "image member staging cancelled",
            ));
        }
        Ok(result)
    }
    /// Real private pathname for a parser/decoder requiring a regular file.
    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

fn materialize(
    source: &mut File,
    member: &Member,
    mut cancelled: impl FnMut() -> bool,
) -> io::Result<Materialized> {
    let extension = Path::new(&member.path)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| s.len() <= 8 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("audio");
    let temporary = crate::copy::TemporaryOutput::new(
        &std::env::temp_dir().join(format!("aede-image-member.{extension}")),
    )
    .map_err(external)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(temporary.path())?;
    let mut remaining = member.size;
    let mut buffer = [0; 64 * 1024];
    for &(offset, length) in &member.extents {
        source.seek(SeekFrom::Start(offset))?;
        let mut extent_left = length.min(remaining);
        while extent_left != 0 {
            if cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "image member staging cancelled",
                ));
            }
            let count = extent_left.min(buffer.len() as u64) as usize;
            source.read_exact(&mut buffer[..count])?;
            output.write_all(&buffer[..count])?;
            extent_left -= count as u64;
            remaining -= count as u64;
        }
    }
    if remaining != 0 {
        return Err(invalid("incomplete image member extents"));
    }
    output.flush()?;
    drop(output);
    if cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "image member staging cancelled",
        ));
    }
    Ok(Materialized(temporary))
}

fn layout(source: &mut File) -> io::Result<Layout> {
    if aede_audio::dsd::sacd::has_signature(source)? {
        return Err(invalid(
            "SACD uses native track selections, not data-image members",
        ));
    }
    // Prefer UDF in bridge images, selecting exactly one namespace to avoid
    // duplicated tracks or a fallback hiding an unsupported UDF filesystem.
    let (iso, udf) = signatures(source)?;
    let mut result = if udf {
        udf_layout(source)?
    } else if iso {
        iso_layout(source)?
    } else {
        return Err(invalid("not an ISO 9660 or UDF data image"));
    };
    result.members.sort_by(|a, b| a.path.cmp(&b.path));
    if result.members.windows(2).any(|p| p[0].path == p[1].path) {
        return Err(invalid("ambiguous duplicate image member name"));
    }
    let size = source.metadata()?.len();
    for member in &result.members {
        let mut total = 0u64;
        for &(offset, length) in &member.extents {
            if offset.checked_add(length).is_none_or(|end| end > size) {
                return Err(invalid("image member exceeds the physical image"));
            }
            total = total
                .checked_add(length)
                .ok_or_else(|| invalid("image extent overflow"))?;
        }
        if total < member.size {
            return Err(invalid("short image member allocation"));
        }
    }
    Ok(result)
}

fn iso_layout(source: &mut File) -> io::Result<Layout> {
    use hadris_iso::read::IsoImage;
    let image = IsoImage::open(BoundedImage::new(source, false)?).map_err(iso_error)?;
    let root = image
        .root_dirs()
        .iter()
        .filter(|root| {
            matches!(
                root.entry_type(),
                hadris_iso::file::EntryType::Joliet { .. }
            )
        })
        .max_by_key(|root| root.entry_type())
        .copied()
        .or_else(|| image.root_dirs().try_best_choice())
        .ok_or_else(|| invalid("image contains no directory namespace"))?;
    let joliet = matches!(
        root.entry_type(),
        hadris_iso::file::EntryType::Joliet { .. }
    );
    let mut queue = vec![(String::new(), root.dir_ref(), 0usize)];
    let mut visited = BTreeSet::new();
    let mut members = Vec::new();
    let mut count = 0;
    while let Some((parent, directory, depth)) = queue.pop() {
        if depth > MAX_DEPTH
            || directory.size as u64 > MAX_DIRECTORY_BYTES
            || !visited.insert((directory.extent.0, directory.size))
        {
            return Err(invalid("cyclic or excessive ISO directory tree"));
        }
        for entry in image.open_dir(directory).entries() {
            let entry = entry.map_err(iso_error)?;
            if entry.is_special() {
                continue;
            }
            count += 1;
            if count > MAX_ENTRIES {
                return Err(invalid("too many image directory entries"));
            }
            if entry
                .rrip
                .as_ref()
                .is_some_and(|r| r.symlink_target.is_some() || r.is_relocated)
            {
                continue;
            }
            let alternate = entry.rrip.as_ref().and_then(|r| r.alternate_name.as_ref());
            let name = if let Some(name) = alternate {
                name.clone()
            } else if joliet {
                let raw = entry.name();
                if raw.len() % 2 != 0 {
                    return Err(invalid("invalid Joliet name"));
                }
                String::from_utf16(
                    &raw.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|v| u16::from_be_bytes([v[0], v[1]]))
                        .collect::<Vec<_>>(),
                )
                .map_err(external)?
            } else {
                std::str::from_utf8(entry.name())
                    .map_err(external)?
                    .to_owned()
            };
            let name = match name.rsplit_once(';') {
                Some((name, version))
                    if alternate.is_none()
                        && !version.is_empty()
                        && version.bytes().all(|c| c.is_ascii_digit()) =>
                {
                    name
                }
                _ => &name,
            };
            if !valid_member(name) || name.contains('/') {
                return Err(invalid("invalid ISO entry name"));
            }
            let path = if parent.is_empty() {
                name.to_owned()
            } else {
                format!("{parent}/{name}")
            };
            if entry.is_directory() {
                queue.push((
                    path,
                    entry.as_dir_ref(&image).map_err(iso_error)?,
                    depth + 1,
                ));
            } else {
                members.push(Member {
                    path,
                    size: entry.total_size(),
                    extents: entry
                        .extents()
                        .map(|e| (e.sector.0 as u64 * BLOCK, u64::from(e.length)))
                        .collect(),
                });
            }
        }
    }
    Ok(Layout {
        filesystem: if joliet {
            "joliet"
        } else if image.supports_rrip() {
            "rock-ridge"
        } else {
            "iso9660"
        }
        .into(),
        members,
    })
}

fn udf_layout(source: &mut File) -> io::Result<Layout> {
    let volume = hadris_udf::UdfVolume::open(BoundedImage::new(source.try_clone()?, true)?)
        .map_err(udf_error)?;
    if volume.info().udf_revision != hadris_udf::UdfRevision::V1_02 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "only UDF 1.02 data images are supported",
        ));
    }
    if volume.info().block_size != BLOCK as u32 {
        return Err(invalid("unsupported UDF logical block size"));
    }
    let partition = volume.info().partition_start;
    let partition_length = volume.info().partition_length;
    if partition_length == 0
        || (u64::from(partition) + u64::from(partition_length)) * BLOCK > source.metadata()?.len()
    {
        return Err(invalid("UDF partition exceeds the physical image"));
    }
    let mut queue = vec![(String::new(), volume.root_dir().map_err(udf_error)?, 0usize)];
    let mut visited = BTreeSet::new();
    let mut members = Vec::new();
    let mut count = 0;
    while let Some((parent, directory, depth)) = queue.pop() {
        if depth > MAX_DEPTH {
            return Err(invalid("UDF directory depth limit exceeded"));
        }
        for entry in directory.entries() {
            count += 1;
            if count > MAX_ENTRIES {
                return Err(invalid("too many image directory entries"));
            }
            let name = entry.name();
            if !valid_member(name) || name.contains('/') {
                return Err(invalid("invalid UDF entry name"));
            }
            let path = if parent.is_empty() {
                name.to_owned()
            } else {
                format!("{parent}/{name}")
            };
            if entry.icb.partition_ref_num != 0 || entry.icb.logical_block_num >= partition_length {
                return Err(invalid("unsupported UDF partition mapping"));
            }
            if entry.is_dir() {
                if !visited.insert(entry.icb.logical_block_num) {
                    return Err(invalid("cyclic UDF directory tree"));
                }
                queue.push((
                    path,
                    volume.read_directory(&entry.icb).map_err(udf_error)?,
                    depth + 1,
                ));
            } else if let Some(member) = udf_member(
                source,
                partition,
                partition_length,
                entry.icb.logical_block_num,
                path,
            )? {
                if member.size != entry.size {
                    return Err(invalid("inconsistent UDF member size"));
                }
                members.push(member);
            }
        }
    }
    Ok(Layout {
        filesystem: "udf-1.02".into(),
        members,
    })
}

fn le32(bytes: &[u8], offset: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or_else(|| invalid("short UDF field"))?
            .try_into()
            .map_err(external)?,
    ))
}
fn udf_member(
    source: &mut File,
    partition: u32,
    partition_length: u32,
    block: u32,
    path: String,
) -> io::Result<Option<Member>> {
    let offset = (u64::from(partition) + u64::from(block)) * BLOCK;
    source.seek(SeekFrom::Start(offset))?;
    let mut bytes = [0; BLOCK as usize];
    source.read_exact(&mut bytes)?;
    use hadris_udf::descriptor::{DescriptorTag, TagIdentifier};
    let word = |at| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let tag = DescriptorTag {
        tag_identifier: word(0),
        descriptor_version: word(2),
        tag_checksum: bytes[4],
        reserved: bytes[5],
        tag_serial_number: word(6),
        descriptor_crc: word(8),
        descriptor_crc_length: word(10),
        tag_location: le32(&bytes, 12)?,
    };
    let base = match tag.identifier() {
        TagIdentifier::FileEntry => 176,
        TagIdentifier::ExtendedFileEntry => 216,
        _ => return Err(invalid("invalid UDF file entry")),
    };
    tag.validate(tag.identifier(), block).map_err(external)?;
    if tag.descriptor_crc_length as usize > bytes.len() - 16 || !tag.verify_crc(&bytes[16..]) {
        return Err(invalid("invalid UDF member descriptor CRC"));
    }
    // ECMA-167 ICB type 5 is a regular byte stream. Symlinks and device nodes
    // must never be reinterpreted as audio, even with an audio suffix.
    if bytes[27] != 5 {
        return Ok(None);
    }
    let size = u64::from_le_bytes(bytes[56..64].try_into().map_err(external)?);
    let flags = u16::from_le_bytes([bytes[34], bytes[35]]) & 7;
    let start = base + le32(&bytes, base - 8)? as usize;
    let length = le32(&bytes, base - 4)? as usize;
    let allocations = bytes
        .get(
            start
                ..start
                    .checked_add(length)
                    .ok_or_else(|| invalid("UDF allocation overflow"))?,
        )
        .ok_or_else(|| invalid("invalid UDF allocation window"))?;
    let mut extents = Vec::new();
    if flags == 3 {
        extents.push((offset + start as u64, allocations.len() as u64));
    } else {
        let stride = match flags {
            0 => 8,
            1 => 16,
            _ => return Err(invalid("unsupported UDF allocation descriptors")),
        };
        if allocations.len() % stride != 0 {
            return Err(invalid("partial UDF allocation descriptor"));
        }
        for ad in allocations.chunks_exact(stride) {
            let raw_length = le32(ad, 0)?;
            if raw_length >> 30 != 0 {
                return Err(invalid("unrecorded/continued UDF extents are unsupported"));
            }
            if raw_length == 0 {
                break;
            }
            if stride == 16 && u16::from_le_bytes([ad[8], ad[9]]) != 0 {
                return Err(invalid("unsupported UDF extent partition"));
            }
            extents.push((
                (u64::from(partition) + u64::from(le32(ad, 4)?)) * BLOCK,
                u64::from(raw_length),
            ));
        }
    }
    let partition_end = (u64::from(partition) + u64::from(partition_length)) * BLOCK;
    if extents.iter().any(|(offset, length)| {
        offset
            .checked_add(*length)
            .is_none_or(|end| end > partition_end)
    }) {
        return Err(invalid("UDF member exceeds its partition"));
    }
    Ok(Some(Member {
        path,
        size,
        extents,
    }))
}

// Filesystem metadata has a separate budget from streamed audio payloads.
// Bound foreign readers' directory allocations before they see a directory ICB.
struct BoundedImage<T> {
    inner: T,
    length: u64,
    budget: u64,
    udf: bool,
}
impl<T: Read + Seek> BoundedImage<T> {
    fn new(mut inner: T, udf: bool) -> io::Result<Self> {
        let length = inner.seek(SeekFrom::End(0))?;
        inner.rewind()?;
        Ok(Self {
            inner,
            length,
            budget: 128 * 1024 * 1024,
            udf,
        })
    }
}
impl<T: Read + Seek> Read for BoundedImage<T> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.len() as u64 > self.budget || buffer.len() as u64 > MAX_DIRECTORY_BYTES {
            return Err(invalid("image filesystem metadata budget exceeded"));
        }
        let position = self.inner.stream_position()?;
        let count = buffer
            .len()
            .min(usize::try_from(self.length.saturating_sub(position)).unwrap_or(usize::MAX));
        self.inner.read_exact(&mut buffer[..count])?;
        self.budget -= count as u64;
        if self.udf
            && count >= 446
            && u16::from_le_bytes([buffer[0], buffer[1]]) == 6
            && (le32(buffer, 264)? != 6
                || le32(buffer, 268)? != 1
                || buffer[440..446] != [1, 6, 1, 0, 0, 0])
        {
            return Err(invalid("only a single physical UDF partition is supported"));
        }
        if self.udf
            && count >= 24
            && u16::from_le_bytes([buffer[0], buffer[1]]) == 5
            && u16::from_le_bytes([buffer[22], buffer[23]]) != 0
        {
            return Err(invalid("unsupported UDF physical partition number"));
        }
        if self.udf
            && count >= 216
            && matches!(u16::from_le_bytes([buffer[0], buffer[1]]), 261 | 266)
            && buffer[27] == 4
        {
            let base = if buffer[0] == 5 { 176 } else { 216 };
            let start = base + le32(buffer, base - 8)? as usize;
            let length = le32(buffer, base - 4)? as usize;
            let allocations = buffer
                .get(
                    start
                        ..start
                            .checked_add(length)
                            .ok_or_else(|| invalid("directory allocation overflow"))?,
                )
                .ok_or_else(|| invalid("invalid UDF directory allocation"))?;
            let flags = u16::from_le_bytes([buffer[34], buffer[35]]) & 7;
            let stride = match flags {
                0 => 8,
                1 => 16,
                3 => 0,
                _ => return Err(invalid("unsupported UDF directory allocation")),
            };
            let size = if stride == 0 {
                allocations.len() as u64
            } else {
                allocations
                    .chunks_exact(stride)
                    .try_fold(0u64, |total, ad| {
                        total
                            .checked_add(u64::from(le32(ad, 0)? & 0x3fff_ffff))
                            .ok_or_else(|| invalid("directory size overflow"))
                    })?
            };
            if size > MAX_DIRECTORY_BYTES {
                return Err(invalid("UDF directory allocation budget exceeded"));
            }
        }
        Ok(count)
    }
}
impl<T: Read + Seek> Seek for BoundedImage<T> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let at = self.inner.seek(position)?;
        if at > self.length {
            return Err(invalid("image metadata points outside the file"));
        }
        Ok(at)
    }
}

#[cfg(test)]
#[path = "data_image_tests.rs"]
mod tests;
