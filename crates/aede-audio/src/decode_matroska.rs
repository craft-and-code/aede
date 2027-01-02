//! Bound EBML extents and metadata before handing a regular file to the demuxer.
use super::DecodeError;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
};

type Result<T> = std::result::Result<T, DecodeError>;
fn error() -> DecodeError {
    DecodeError("invalid or oversized Matroska structure".into())
}

fn vint(file: &mut File, id: bool) -> Result<Option<u64>> {
    let mut first = [0];
    file.read_exact(&mut first).map_err(|_| error())?;
    let width = first[0].leading_zeros() as usize + 1;
    if width > if id { 4 } else { 8 } {
        return Err(error());
    }
    let mut value = u64::from(if id {
        first[0]
    } else {
        first[0] & (0xffu16 >> width) as u8
    });
    for _ in 1..width {
        file.read_exact(&mut first).map_err(|_| error())?;
        value = (value << 8) | u64::from(first[0]);
    }
    Ok(if !id && value == (1u64 << (width * 7)) - 1 {
        None
    } else {
        Some(value)
    })
}

#[derive(Default)]
pub(super) struct Layout {
    pub title: Option<String>,
    pub delays: BTreeMap<u32, u64>,
    pub blocks: BTreeMap<u32, Vec<Block>>,
    pub content_encodings: BTreeSet<u32>,
    pub codec_states: BTreeSet<u32>,
}
impl Layout {
    /// Declared delay and final padding of an AC-3 track. Padding inside the
    /// track would be a hole that this decoder does not reproduce.
    #[cfg(feature = "experimental-ac3")]
    pub fn ac3_trim(&self, track: u32) -> Result<super::ac3::Trim> {
        let delay_ns = self.delays.get(&track).copied().unwrap_or(0);
        let blocks = self.blocks.get(&track).map_or(&[][..], Vec::as_slice);
        let (last, rest) = match blocks.split_last() {
            Some((last, rest)) => (last.padding, rest),
            None => (0, blocks),
        };
        if delay_ns == 0 && blocks.iter().all(|block| block.padding == 0) {
            return Ok(super::ac3::Trim::None);
        }
        // Other codecs reach this too; only an AC-3 track uses the answer.
        let padding_ns = if rest.iter().any(|block| block.padding != 0) {
            u64::MAX
        } else {
            u64::try_from(last).unwrap_or(u64::MAX)
        };
        Ok(super::ac3::Trim::Edges {
            delay_ns,
            padding_ns,
            blocks: blocks.len() as u64,
        })
    }
}
#[derive(Clone)]
pub(super) struct Block {
    pub offset: u64,
    pub length: usize,
    pub padding: i64,
}

struct Budget {
    layout: Layout,
    elements: usize,
    metadata: u64,
    segment: Option<u64>,
    starts: BTreeSet<u64>,
    seeks: Vec<u64>,
}
fn walk(
    file: &mut File,
    mut at: u64,
    end: u64,
    depth: usize,
    parent: u64,
    cluster: bool,
    unknown: bool,
    budget: &mut Budget,
) -> Result<u64> {
    if depth > 16 {
        return Err(error());
    }
    while at < end {
        budget.elements += 1;
        if budget.elements > 1_000_000 {
            return Err(error());
        }
        file.seek(SeekFrom::Start(at)).map_err(|_| error())?;
        let id = vint(file, true)?.ok_or_else(error)?;
        if unknown
            && parent == 0x1f43b675
            && matches!(
                id,
                0x1f43b675
                    | 0x1549a966
                    | 0x1654ae6b
                    | 0x1254c367
                    | 0x114d9b74
                    | 0x1c53bb6b
                    | 0x1941a469
                    | 0x1043a770
            )
        {
            return Ok(at);
        }
        let length = vint(file, false)?;
        let body = file.stream_position().map_err(|_| error())?;
        let mut finish = match length {
            Some(length) => body
                .checked_add(length)
                .filter(|n| *n <= end)
                .ok_or_else(error)?,
            None if matches!(id, 0x18538067 | 0x1f43b675) => end,
            None => return Err(error()),
        };
        if parent == 0x18538067 {
            budget.starts.insert(at);
        }
        if id == 0x18538067 {
            budget.segment = Some(body);
        }
        let master = matches!(
            id,
            0x1a45dfa3
                | 0x18538067
                | 0x114d9b74
                | 0x4dbb
                | 0x1549a966
                | 0x1654ae6b
                | 0xae
                | 0xe1
                | 0xe0
                | 0x1254c367
                | 0x7373
                | 0x63c0
                | 0x67c8
                | 0x1f43b675
                | 0xa0
                | 0x75a1
                | 0xa6
        );
        let in_cluster = cluster || id == 0x1f43b675;
        if id == 0xae {
            let (mut track, mut delay) = (None, 0);
            let mut content_encoding = false;
            let mut child = body;
            while child < finish {
                file.seek(SeekFrom::Start(child)).map_err(|_| error())?;
                let kind = vint(file, true)?.ok_or_else(error)?;
                let size = vint(file, false)?.ok_or_else(error)?;
                let start = file.stream_position().map_err(|_| error())?;
                child = start
                    .checked_add(size)
                    .filter(|end| *end <= finish)
                    .ok_or_else(error)?;
                content_encoding |= kind == 0x6d80;
                if matches!(kind, 0xd7 | 0x56aa) {
                    if size == 0 || size > 8 {
                        return Err(error());
                    }
                    let mut bytes = [0; 8];
                    file.read_exact(&mut bytes[8 - size as usize..])
                        .map_err(|_| error())?;
                    let n = u64::from_be_bytes(bytes);
                    if kind == 0xd7 {
                        track = Some(u32::try_from(n).map_err(|_| error())?);
                    } else {
                        delay = n;
                    }
                }
            }
            let track = track.ok_or_else(error)?;
            budget.layout.delays.insert(track, delay);
            if content_encoding {
                budget.layout.content_encodings.insert(track);
            }
        }
        if id == 0xa3 || id == 0xa0 {
            let (mut offset, mut length, mut padding) = (body, finish - body, 0i64);
            let mut codec_state = false;
            if id == 0xa0 {
                let mut child = body;
                let mut found = false;
                while child < finish {
                    file.seek(SeekFrom::Start(child)).map_err(|_| error())?;
                    let kind = vint(file, true)?.ok_or_else(error)?;
                    let size = vint(file, false)?.ok_or_else(error)?;
                    let start = file.stream_position().map_err(|_| error())?;
                    child = start
                        .checked_add(size)
                        .filter(|end| *end <= finish)
                        .ok_or_else(error)?;
                    codec_state |= kind == 0xa4;
                    if kind == 0xa1 {
                        if found {
                            return Err(error());
                        }
                        found = true;
                        offset = start;
                        length = size;
                    } else if kind == 0x75a2 {
                        if size == 0 || size > 8 {
                            return Err(error());
                        }
                        let mut bytes = [0; 8];
                        file.read_exact(&mut bytes[8 - size as usize..])
                            .map_err(|_| error())?;
                        if bytes[8 - size as usize] & 0x80 != 0 {
                            bytes[..8 - size as usize].fill(0xff);
                        }
                        padding = i64::from_be_bytes(bytes);
                    }
                }
                if !found {
                    return Err(error());
                }
            }
            if length > 16 * 1024 * 1024 {
                return Err(error());
            }
            file.seek(SeekFrom::Start(offset)).map_err(|_| error())?;
            let track =
                u32::try_from(vint(file, false)?.ok_or_else(error)?).map_err(|_| error())?;
            if codec_state {
                budget.layout.codec_states.insert(track);
            }
            budget.layout.blocks.entry(track).or_default().push(Block {
                offset,
                length: length as usize,
                padding,
            });
        }
        if master {
            finish = walk(
                file,
                body,
                finish,
                depth + 1,
                id,
                in_cluster,
                length.is_none(),
                budget,
            )?;
        } else {
            let size = finish - body;
            if size > 16 * 1024 * 1024 {
                return Err(error());
            }
            if !in_cluster {
                budget.metadata = budget.metadata.checked_add(size).ok_or_else(error)?;
                if budget.metadata > 32 * 1024 * 1024 {
                    return Err(error());
                }
            }
            if id == 0x7ba9 && parent == 0x1549a966 {
                if size > 65536 {
                    return Err(error());
                }
                let mut bytes = vec![0; size as usize];
                file.read_exact(&mut bytes).map_err(|_| error())?;
                budget.layout.title = Some(String::from_utf8(bytes).map_err(|_| error())?);
            }
            if id == 0x53ac && parent == 0x4dbb {
                if size == 0 || size > 8 {
                    return Err(error());
                }
                let mut bytes = [0; 8];
                file.read_exact(&mut bytes[8 - size as usize..])
                    .map_err(|_| error())?;
                let position = budget
                    .segment
                    .and_then(|base| base.checked_add(u64::from_be_bytes(bytes)))
                    .ok_or_else(error)?;
                budget.seeks.push(position);
            }
        }
        at = finish;
    }
    Ok(at)
}

pub(super) fn validate(file: &mut File, start: u64) -> Result<Option<Layout>> {
    let length = file.metadata().map_err(|_| error())?.len();
    let mut magic = [0; 4];
    file.seek(SeekFrom::Start(start)).map_err(|_| error())?;
    let count = file.read(&mut magic).map_err(|_| error())?;
    file.seek(SeekFrom::Start(0)).map_err(|_| error())?;
    if count < 4 || magic != [0x1a, 0x45, 0xdf, 0xa3] {
        return Ok(None);
    }
    let mut budget = Budget {
        layout: Layout::default(),
        elements: 0,
        metadata: 0,
        segment: None,
        starts: BTreeSet::new(),
        seeks: Vec::new(),
    };
    walk(file, start, length, 0, 0, false, false, &mut budget)?;
    if budget.segment.is_none()
        || budget
            .seeks
            .iter()
            .any(|position| !budget.starts.contains(position))
    {
        return Err(error());
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| error())?;
    Ok(Some(budget.layout))
}

#[cfg(test)]
#[path = "decode_matroska_tests.rs"]
mod tests;
