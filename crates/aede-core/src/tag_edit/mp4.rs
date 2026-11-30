//! Conservatively verify every MP4 media byte, track description and timing table without decoding.
use aede_audio::integrity::TransportDigest;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
#[derive(Clone)]
struct Atom {
    kind: [u8; 4],
    body: u64,
    end: u64,
}
fn atoms(file: &mut File, start: u64, end: u64) -> Result<Vec<Atom>, String> {
    let mut at = start;
    let mut rows = Vec::new();
    while at < end {
        if rows.len() >= 65536 || end - at < 8 {
            return Err("invalid or excessive MP4 boxes".into());
        }
        file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        let mut header = [0; 8];
        file.read_exact(&mut header).map_err(|e| e.to_string())?;
        let mut size = u64::from(u32::from_be_bytes(
            header[..4].try_into().map_err(|_| "invalid box")?,
        ));
        let mut body = at + 8;
        if size == 1 {
            let mut large = [0; 8];
            file.read_exact(&mut large).map_err(|e| e.to_string())?;
            size = u64::from_be_bytes(large);
            body += 8;
        } else if size == 0 {
            size = end - at;
        }
        let limit = at
            .checked_add(size)
            .filter(|limit| *limit >= body && *limit <= end)
            .ok_or("invalid MP4 box length")?;
        rows.push(Atom {
            kind: header[4..].try_into().map_err(|_| "invalid box")?,
            body,
            end: limit,
        });
        at = limit;
    }
    Ok(rows)
}
fn bytes(file: &mut File, start: u64, end: u64, hash: &mut TransportDigest) -> Result<(), String> {
    hash.push(0, &(end - start).to_le_bytes())?;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut left = end - start;
    let mut buffer = [0; 65536];
    while left > 0 {
        let count = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..count])
            .map_err(|e| e.to_string())?;
        hash.push(0, &buffer[..count])?;
        left -= count as u64;
    }
    Ok(())
}
fn walk(
    file: &mut File,
    rows: &[Atom],
    media: &[Atom],
    hash: &mut TransportDigest,
    depth: u8,
    hash_media: bool,
) -> Result<(), String> {
    if depth > 12 {
        return Err("excessive MP4 nesting".into());
    }
    for atom in rows {
        match &atom.kind {
            b"free" | b"skip" | b"udta" | b"meta" => continue,
            b"mdat" if !hash_media => continue,
            b"moof" | b"mvex" => return Err("fragmented MP4 tags are not editable".into()),
            b"stco" | b"co64" => {
                hash.push(0, b"offsets")?;
                file.seek(SeekFrom::Start(atom.body))
                    .map_err(|e| e.to_string())?;
                let mut prefix = [0; 8];
                file.read_exact(&mut prefix).map_err(|e| e.to_string())?;
                let count =
                    u32::from_be_bytes(prefix[4..].try_into().map_err(|_| "invalid offsets")?);
                let width = if &atom.kind == b"stco" { 4 } else { 8 };
                if count > 1_000_000 || atom.end - atom.body != 8 + u64::from(count) * width {
                    return Err("invalid MP4 chunk offsets".into());
                }
                hash.push(0, &prefix)?;
                for _ in 0..count {
                    let mut word = [0; 8];
                    file.read_exact(&mut word[8 - width as usize..])
                        .map_err(|e| e.to_string())?;
                    let offset = u64::from_be_bytes(word);
                    let (index, chunk) = media
                        .iter()
                        .enumerate()
                        .find(|(_, m)| offset >= m.body && offset < m.end)
                        .ok_or("MP4 chunk is outside its media")?;
                    hash.push(0, &(index as u64).to_le_bytes())?;
                    hash.push(0, &(offset - chunk.body).to_le_bytes())?;
                }
            }
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"dinf" => {
                hash.push(0, &atom.kind)?;
                let children = atoms(file, atom.body, atom.end)?;
                walk(file, &children, media, hash, depth + 1, hash_media)?;
                hash.push(0, b"end")?;
            }
            _ => {
                hash.push(0, &atom.kind)?;
                bytes(file, atom.body, atom.end, hash)?;
            }
        }
    }
    Ok(())
}
fn inspect(path: &Path, hash_media: bool) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let rows = atoms(&mut file, 0, size)?;
    let media: Vec<_> = rows
        .iter()
        .filter(|a| &a.kind == b"mdat")
        .cloned()
        .collect();
    if media.is_empty() || !rows.iter().any(|a| &a.kind == b"moov") {
        return Err("MP4 media or movie description missing".into());
    }
    let mut hash = TransportDigest::new(0, 1)?;
    walk(&mut file, &rows, &media, &mut hash, 0, hash_media)?;
    Ok(hash.digest())
}

/// Import needs bounded index admission; publication separately hashes every encoded byte.
pub(super) fn validate(path: &Path) -> Result<(), String> {
    inspect(path, false).map(|_| ())
}
pub(super) fn digest(path: &Path) -> Result<String, String> {
    inspect(path, true)
}
