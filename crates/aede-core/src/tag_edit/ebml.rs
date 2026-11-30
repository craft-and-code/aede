//! Bounded EBML element extents and same-footprint metadata replacement.
use super::video_binary as io;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
#[derive(Clone, Debug)]
pub(super) struct Element {
    pub id: u64,
    pub start: u64,
    pub body: u64,
    pub end: u64,
    pub width: usize,
    pub unknown: bool,
}
fn vint(file: &mut File, id: bool) -> Result<(u64, usize, bool), String> {
    let mut first = [0];
    file.read_exact(&mut first).map_err(|e| e.to_string())?;
    let width = first[0].leading_zeros() as usize + 1;
    if width > if id { 4 } else { 8 } {
        return Err("invalid EBML integer".into());
    }
    let mut value = u64::from(if id {
        first[0]
    } else {
        first[0] & (0xff_u16 >> width) as u8
    });
    for _ in 1..width {
        file.read_exact(&mut first).map_err(|e| e.to_string())?;
        value = (value << 8) | u64::from(first[0]);
    }
    Ok((value, width, !id && value == (1_u64 << (7 * width)) - 1))
}
pub(super) fn element(file: &mut File, at: u64, end: u64) -> Result<Element, String> {
    file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let (id, _, _) = vint(file, true)?;
    let (size, width, unknown) = vint(file, false)?;
    let body = file.stream_position().map_err(|e| e.to_string())?;
    let finish = if unknown && matches!(id, 0x18538067 | 0x1f43b675) {
        end
    } else if unknown {
        return Err("unknown EBML metadata length".into());
    } else {
        body.checked_add(size)
            .filter(|n| *n <= end)
            .ok_or("EBML element exceeds its parent")?
    };
    if body > end {
        return Err("truncated EBML header".into());
    }
    Ok(Element {
        id,
        start: at,
        body,
        end: finish,
        width,
        unknown,
    })
}
fn level_one(id: u64) -> bool {
    matches!(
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
}
pub(super) fn children(file: &mut File, mut at: u64, end: u64) -> Result<Vec<Element>, String> {
    let mut rows = Vec::new();
    while at < end {
        if rows.len() >= 65536 {
            return Err("too many EBML elements".into());
        }
        let mut e = element(file, at, end)?;
        if e.unknown {
            if e.id != 0x1f43b675 {
                return Err("nested unknown EBML length".into());
            }
            let mut next = e.body;
            let mut count = 0;
            while next < end {
                let child = element(file, next, end)?;
                if level_one(child.id) {
                    break;
                }
                if child.unknown || count >= 1_000_000 {
                    return Err("unbounded Matroska cluster".into());
                }
                next = child.end;
                count += 1;
            }
            e.end = next;
        }
        at = e.end;
        rows.push(e);
    }
    Ok(rows)
}
pub(super) fn data(file: &mut File, e: &Element) -> Result<Vec<u8>, String> {
    io::read(file, e.body, e.end - e.body)
}
pub(super) fn raw(file: &mut File, e: &Element) -> Result<Vec<u8>, String> {
    io::read(file, e.start, e.end - e.start)
}
pub(super) fn uint(file: &mut File, e: &Element) -> Result<u64, String> {
    let bytes = data(file, e)?;
    if bytes.len() > 8 {
        return Err("invalid Matroska unsigned integer".into());
    }
    Ok(bytes.iter().fold(0, |v, b| (v << 8) | u64::from(*b)))
}
pub(super) fn text(file: &mut File, e: &Element) -> Result<String, String> {
    String::from_utf8(data(file, e)?).map_err(|_| "invalid Matroska UTF-8 metadata".into())
}
pub(super) fn size(value: u64, width: usize) -> Result<Vec<u8>, String> {
    if !(1..=8).contains(&width) || value >= (1_u64 << (width * 7)) - 1 {
        return Err("Matroska metadata exceeds its existing size field".into());
    }
    let mut bytes = value.to_be_bytes()[8 - width..].to_vec();
    bytes[0] |= 1 << (8 - width);
    Ok(bytes)
}
pub(super) fn encode_width(id: u64, body: &[u8], width: usize) -> Result<Vec<u8>, String> {
    let bytes = id.to_be_bytes();
    let start = bytes
        .iter()
        .position(|b| *b != 0)
        .ok_or("invalid EBML ID")?;
    let mut out = bytes[start..].to_vec();
    out.extend(size(body.len() as u64, width)?);
    out.extend(body);
    Ok(out)
}
pub(super) fn encode(id: u64, body: &[u8]) -> Result<Vec<u8>, String> {
    let width = (1..=8)
        .find(|w| (body.len() as u64) < (1_u64 << (w * 7)) - 1)
        .ok_or("EBML metadata too large")?;
    encode_width(id, body, width)
}
pub(super) fn void(file: &mut File, e: &Element) -> Result<(), String> {
    let length = e.end - e.start;
    // Only the small header changes; the old metadata becomes uninterpreted padding.
    let width = (1..=8)
        .find(|w| length > *w as u64 && size(length - 1 - *w as u64, *w).is_ok())
        .ok_or("EBML padding too short")?;
    let mut bytes = vec![0xec];
    bytes.extend(size(length - 1 - width as u64, width)?);
    io::write(file, e.start, &bytes)
}
pub(super) fn replace(file: &mut File, slot: &Element, id: u64, body: &[u8]) -> Result<(), String> {
    let length = slot.end - slot.start;
    let mut data = encode(id, body)?;
    if length == data.len() as u64 + 1 {
        let width = (1..=8)
            .find(|w| (body.len() as u64) < (1_u64 << (w * 7)) - 1)
            .ok_or("EBML size")?;
        data = encode_width(id, body, width + 1)?;
    }
    if data.len() as u64 > length {
        return Err("no Matroska metadata slot without moving media".into());
    }
    io::write(file, slot.start, &data)?;
    if (data.len() as u64) < length {
        void(
            file,
            &Element {
                id: 0xec,
                start: slot.start + data.len() as u64,
                body: 0,
                end: slot.end,
                width: 0,
                unknown: false,
            },
        )?;
    }
    Ok(())
}
pub(super) fn crc(file: &mut File, parent: &Element) -> Result<(), String> {
    let checks: Vec<_> = children(file, parent.body, parent.end)?
        .into_iter()
        .filter(|e| e.id == 0xbf)
        .collect();
    if checks.is_empty() {
        return Ok(());
    }
    if checks.len() != 1 || checks[0].end - checks[0].body != 4 {
        return Err("invalid EBML CRC-32 element".into());
    }
    let check = &checks[0];
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let mut value = i as u32;
            for _ in 0..8 {
                value = (value >> 1) ^ if value & 1 != 0 { 0xedb88320 } else { 0 };
            }
            value
        })
    });
    let mut value = !0_u32;
    for (start, end) in [(parent.body, check.start), (check.end, parent.end)] {
        file.seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        let mut left = end - start;
        let mut buffer = [0; 65536];
        while left > 0 {
            let n = left.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..n])
                .map_err(|e| e.to_string())?;
            for b in &buffer[..n] {
                value = (value >> 8) ^ table[((value ^ u32::from(*b)) & 0xff) as usize];
            }
            left -= n as u64;
        }
    }
    io::write(file, check.body, &(!value).to_le_bytes())
}
