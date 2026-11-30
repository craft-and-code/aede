//! Update RIFF/INFO text without moving stream headers, media, padding or AVI/OpenDML indexes.
use super::{Fields, video_binary as io};
use aede_audio::integrity::TransportDigest;
use std::{
    fs::{File, OpenOptions},
    path::Path,
};
const KEYS: &[(&str, [u8; 4])] = &[
    ("title", *b"INAM"),
    ("artist", *b"IART"),
    ("album", *b"IPRD"),
    ("album_artist", *b"IAAR"),
    ("composer", *b"IMUS"),
    ("year", *b"ICRD"),
    ("genre", *b"IGNR"),
    ("track", *b"IPRT"),
    ("disc", *b"IDIS"),
    ("comment", *b"ICMT"),
];
#[derive(Clone)]
struct Chunk {
    id: [u8; 4],
    start: u64,
    body: u64,
    end: u64,
    next: u64,
}
fn chunks(file: &mut File, mut at: u64, end: u64) -> Result<Vec<Chunk>, String> {
    let mut rows = Vec::new();
    while at < end {
        if rows.len() >= 65536 || end - at < 8 {
            return Err("invalid AVI chunk table".into());
        }
        let header = io::read(file, at, 8)?;
        let size = u32::from_le_bytes(header[4..].try_into().map_err(|_| "AVI size")?) as u64;
        let body = at + 8;
        let finish = body
            .checked_add(size)
            .filter(|n| *n <= end)
            .ok_or("AVI chunk exceeds its parent")?;
        let next = finish
            .checked_add(size % 2)
            .filter(|n| *n <= end)
            .ok_or("missing AVI chunk padding")?;
        rows.push(Chunk {
            id: header[..4].try_into().map_err(|_| "AVI ID")?,
            start: at,
            body,
            end: finish,
            next,
        });
        at = next;
    }
    Ok(rows)
}
struct Layout {
    roots: Vec<Chunk>,
    rows: Vec<Chunk>,
    info: Vec<Chunk>,
}
fn layout(file: &mut File) -> Result<Layout, String> {
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let roots = chunks(file, 0, size)?;
    if roots.is_empty() || roots.len() > 64 {
        return Err("invalid AVI RIFF roots".into());
    }
    let mut rows = Vec::new();
    let mut info = Vec::new();
    let mut media = false;
    let mut headers = false;
    for (index, root) in roots.iter().enumerate() {
        let kind = io::read(file, root.body, 4)?;
        if root.id != *b"RIFF" || kind.as_slice() != if index == 0 { b"AVI " } else { b"AVIX" } {
            return Err("unsupported AVI RIFF layout".into());
        }
        for row in chunks(file, root.body + 4, root.end)? {
            if row.id == *b"LIST" {
                if row.end - row.body < 4 {
                    return Err("truncated AVI list".into());
                }
                match io::read(file, row.body, 4)?.as_slice() {
                    b"INFO" => info.push(row.clone()),
                    b"hdrl" => headers = true,
                    b"movi" => media = true,
                    _ => {}
                }
            }
            rows.push(row);
            if rows.len() > 65536 {
                return Err("too many AVI chunks".into());
            }
        }
    }
    if !headers || !media || info.iter().map(|c| c.end - c.start).sum::<u64>() > io::MAX_META {
        return Err("missing AVI streams or oversized metadata".into());
    }
    Ok(Layout { roots, rows, info })
}
fn key(id: [u8; 4]) -> String {
    if id == *b"ITRK" {
        return "track".into();
    }
    KEYS.iter()
        .find(|(_, code)| *code == id)
        .map(|(name, _)| (*name).into())
        .unwrap_or_else(|| format!("extra:{}", String::from_utf8_lossy(&id)))
}
fn code(name: &str) -> Result<[u8; 4], String> {
    if let Some((_, code)) = KEYS.iter().find(|(key, _)| *key == name) {
        return Ok(*code);
    }
    name.strip_prefix("extra:")
        .filter(|s| {
            s.len() == 4
                && s.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
        .and_then(|s| s.as_bytes().try_into().ok())
        .ok_or_else(|| "unsupported AVI INFO text key".into())
}
fn text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    // Existing ANSI text is retained byte-for-byte unless that exact field is edited.
    String::from_utf8(bytes.to_vec())
        .unwrap_or_else(|_| bytes.iter().map(|b| char::from(*b)).collect())
}
pub(super) fn read(path: &Path) -> Result<(Fields, Vec<String>), String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let layout = layout(&mut file)?;
    let mut fields = super::native_video::empty_fields();
    let mut available = vec![
        "extra:ICOP".into(),
        "extra:ISFT".into(),
        "extra:ILNG".into(),
        "extra:IPRO".into(),
    ];
    for info in layout.info {
        for row in chunks(&mut file, info.body + 4, info.end)? {
            if !row
                .id
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                continue;
            }
            let key = key(row.id);
            if key.starts_with("extra:") {
                available.push(key.clone());
            }
            fields.entry(key).or_default().push(text(&io::read(
                &mut file,
                row.body,
                row.end - row.body,
            )?));
        }
    }
    available.sort();
    available.dedup();
    Ok((fields, available))
}
fn encode(id: &[u8; 4], data: &[u8]) -> Result<Vec<u8>, String> {
    let size = u32::try_from(data.len()).map_err(|_| "AVI metadata size")?;
    let mut out = Vec::from(*id);
    out.extend(size.to_le_bytes());
    out.extend(data);
    if !data.len().is_multiple_of(2) {
        out.push(0);
    }
    Ok(out)
}
pub(super) fn save(path: &Path, fields: &Fields) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let layout = layout(&mut file)?;
    let mut body = Vec::from(*b"INFO");
    for info in &layout.info {
        for row in chunks(&mut file, info.body + 4, info.end)? {
            if !fields.contains_key(&key(row.id)) {
                body.extend(io::read(&mut file, row.start, row.next - row.start)?);
            }
        }
    }
    for (name, values) in fields {
        let code = code(name)?;
        for value in values {
            let mut text = value.as_bytes().to_vec();
            text.push(0);
            body.extend(encode(&code, &text)?);
        }
    }
    if body.len() as u64 > io::MAX_META {
        return Err("AVI metadata exceeds limits".into());
    }
    let data = encode(b"LIST", &body)?;
    // Prefer pre-media metadata/padding, so header-only readers also see the new INFO list.
    let first_media = layout
        .rows
        .iter()
        .find(|row| {
            row.id == *b"LIST" && io::read(&mut file, row.body, 4).is_ok_and(|k| k == b"movi")
        })
        .map(|c| c.start)
        .ok_or("AVI media unavailable")?;
    let slot = layout
        .rows
        .iter()
        .filter(|c| {
            c.start < first_media
                && (c.id == *b"JUNK" || layout.info.iter().any(|i| i.start == c.start))
        })
        .find(|c| {
            c.next - c.start >= data.len() as u64
                && (c.next - c.start == data.len() as u64
                    || c.next - c.start >= data.len() as u64 + 8)
        })
        .cloned();
    for info in &layout.info {
        io::write(&mut file, info.start, b"JUNK")?;
    }
    if let Some(slot) = slot {
        io::write(&mut file, slot.start, &data)?;
        let remaining = slot.next - slot.start - data.len() as u64;
        if remaining > 0 {
            let mut header = Vec::from(*b"JUNK");
            header.extend(
                u32::try_from(remaining - 8)
                    .map_err(|_| "AVI padding")?
                    .to_le_bytes(),
            );
            io::write(&mut file, slot.start + data.len() as u64, &header)?;
        }
    } else {
        let last = layout.roots.last().ok_or("AVI root unavailable")?;
        let size = u32::try_from(last.end - last.body + data.len() as u64)
            .map_err(|_| "AVI metadata would exceed RIFF size")?;
        io::write(&mut file, last.end, &data)?;
        io::write(&mut file, last.start + 4, &size.to_le_bytes())?;
    }
    Ok(())
}
pub(super) fn digest(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let layout = layout(&mut file)?;
    let mut hash = TransportDigest::new(0, 1)?;
    for root in &layout.roots {
        io::hash(&mut file, root.start, root.start + 4, &mut hash)?;
        io::hash(&mut file, root.body, root.body + 4, &mut hash)?;
    }
    for row in layout.rows {
        if row.id != *b"JUNK" && !layout.info.iter().any(|i| i.start == row.start) {
            io::hash(&mut file, row.start, row.next, &mut hash)?;
        }
    }
    Ok(hash.digest())
}
