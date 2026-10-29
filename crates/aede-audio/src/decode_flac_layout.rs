//! Bounded RFC 9639 channel-mask fields; arbitrary metadata bodies stay skipped.
use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom},
};
const KEY: &[u8] = b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=";
#[derive(Debug)]
pub(super) enum CommentError {
    Opaque,
    Layout,
    Io(io::Error),
}
impl fmt::Display for CommentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Opaque => f.write_str("unneeded malformed FLAC comments"),
            Self::Layout => f.write_str("invalid FLAC speaker-mask metadata"),
            Self::Io(e) => e.fmt(f),
        }
    }
}
impl From<io::Error> for CommentError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
fn length(source: &mut (impl Read + Seek + ?Sized), end: u64) -> Result<u64, CommentError> {
    if source
        .stream_position()?
        .checked_add(4)
        .is_none_or(|n| n > end)
    {
        return Err(CommentError::Opaque);
    }
    let mut b = [0; 4];
    source.read_exact(&mut b)?;
    Ok(u64::from(u32::from_le_bytes(b)))
}
fn skip(
    source: &mut (impl Read + Seek + ?Sized),
    length: u64,
    end: u64,
) -> Result<(), CommentError> {
    let at = source
        .stream_position()?
        .checked_add(length)
        .filter(|n| *n <= end)
        .ok_or(CommentError::Opaque)?;
    source.seek(SeekFrom::Start(at))?;
    Ok(())
}
pub(super) fn comment(
    source: &mut (impl Read + Seek + ?Sized),
    end: u64,
) -> Result<Option<u32>, CommentError> {
    let mut mask = None;
    let result = (|| {
        let vendor = length(source, end)?;
        skip(source, vendor, end)?;
        let count = length(source, end)?;
        if count > end.saturating_sub(source.stream_position()?) / 4 {
            return Err(CommentError::Opaque);
        }
        if count > 65_536 {
            return Err(CommentError::Layout);
        }
        for _ in 0..count {
            let bytes = length(source, end)?;
            let entry_end = source
                .stream_position()?
                .checked_add(bytes)
                .filter(|n| *n <= end)
                .ok_or(CommentError::Opaque)?;
            let mut key = [0; KEY.len()];
            let n = (bytes as usize).min(KEY.len());
            source.read_exact(&mut key[..n])?;
            if n == KEY.len() && key[..n].eq_ignore_ascii_case(KEY) {
                let remaining = bytes as usize - n;
                if !(3..=66).contains(&remaining) {
                    return Err(CommentError::Layout);
                }
                let mut value = [0; 66];
                source.read_exact(&mut value[..remaining])?;
                let value =
                    std::str::from_utf8(&value[..remaining]).map_err(|_| CommentError::Layout)?;
                if !value.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("0x")) {
                    return Err(CommentError::Layout);
                }
                let parsed =
                    u32::from_str_radix(&value[2..], 16).map_err(|_| CommentError::Layout)?;
                if mask.is_some_and(|m| m != parsed) {
                    return Err(CommentError::Layout);
                }
                mask = Some(parsed);
            }
            source.seek(SeekFrom::Start(entry_end))?;
        }
        Ok(mask)
    })();
    result.map_err(|e| {
        if mask.is_some() && matches!(e, CommentError::Opaque) {
            CommentError::Layout
        } else {
            e
        }
    })
}
pub(super) fn append(prefix: &mut Vec<u8>, mask: u32) {
    let field = format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x{mask:x}");
    let mut comment = Vec::new();
    comment.extend(0u32.to_le_bytes());
    comment.extend(1u32.to_le_bytes());
    comment.extend((field.len() as u32).to_le_bytes());
    comment.extend(field.as_bytes());
    prefix[4] &= 0x7f;
    prefix.extend([0x84, 0, 0, comment.len() as u8]);
    prefix.extend(comment);
}
#[cfg(test)]
#[path = "decode_flac_layout_tests.rs"]
mod tests;

/// Apply only to native/Ogg FLAC Vorbis comments, after codec-defined properties.
pub(super) fn apply_metadata(
    format: &mut dyn symphonia::core::formats::FormatReader,
    params: &mut symphonia::core::codecs::CodecParameters,
) -> Result<(), super::DecodeError> {
    let mut mask = None;
    if let Some(revision) = format.metadata().current() {
        for tag in revision.tags() {
            if !tag
                .key
                .eq_ignore_ascii_case("WAVEFORMATEXTENSIBLE_CHANNEL_MASK")
            {
                continue;
            }
            let value = tag.value.to_string();
            if !value.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("0x")) {
                return Err(super::DecodeError(CommentError::Layout.to_string()));
            }
            let parsed = u32::from_str_radix(&value[2..], 16)
                .map_err(|_| super::DecodeError(CommentError::Layout.to_string()))?;
            if mask.is_some_and(|mask| mask != parsed) {
                return Err(super::DecodeError(CommentError::Layout.to_string()));
            }
            mask = Some(parsed);
        }
    }
    if let Some(mask) = mask {
        if format.tracks().len() != 1 {
            return Err(super::DecodeError(
                "multiplexed FLAC speaker metadata is not qualified".into(),
            ));
        }
        let count = params
            .channels
            .ok_or_else(|| super::DecodeError(CommentError::Layout.to_string()))?
            .count();
        params.channels = Some(
            symphonia::core::audio::Channels::from_bits(mask)
                .filter(|m| m.count() == count && mask != 0)
                .ok_or_else(|| super::DecodeError(CommentError::Layout.to_string()))?,
        );
    }
    Ok(())
}
