//! Keep encoded streams and cue offsets stationary; append tags and update the front index.
use super::{
    Fields,
    ebml::{self, Element},
    matroska_tags as tags, video_binary as io,
};
use aede_audio::integrity::TransportDigest;
use std::{
    fs::{File, OpenOptions},
    path::Path,
};
const TAGS: u64 = 0x1254c367;
const SEEK: u64 = 0x114d9b74;
const INFO: u64 = 0x1549a966;
const CLUSTER: u64 = 0x1f43b675;
struct Layout {
    header: Element,
    segment: Element,
    rows: Vec<Element>,
    tags: Vec<Element>,
    doctype: String,
}
fn layout(file: &mut File) -> Result<Layout, String> {
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let header = ebml::element(file, 0, size)?;
    if header.id != 0x1a45dfa3 || header.end > 65536 {
        return Err("invalid Matroska header".into());
    }
    let mut doctype = String::new();
    for child in ebml::children(file, header.body, header.end)? {
        if child.id == 0x4282 {
            doctype = ebml::text(file, &child)?;
        }
    }
    if !matches!(doctype.as_str(), "matroska" | "webm") {
        return Err("unsupported EBML document type".into());
    }
    let mut at = header.end;
    let segment = loop {
        let e = ebml::element(file, at, size)?;
        if e.id == 0x18538067 {
            break e;
        }
        if e.id != 0xec {
            return Err("unsupported Matroska root".into());
        }
        at = e.end;
    };
    if segment.end != size {
        return Err("multiple or trailing Matroska segments are not editable".into());
    }
    let rows = ebml::children(file, segment.body, segment.end)?;
    if !rows.iter().any(|e| e.id == CLUSTER) || !rows.iter().any(|e| e.id == 0x1654ae6b) {
        return Err("Matroska streams unavailable".into());
    }
    if rows
        .iter()
        .filter(|e| matches!(e.id, TAGS | SEEK | INFO))
        .map(|e| e.end - e.start)
        .sum::<u64>()
        > io::MAX_META
    {
        return Err("Matroska metadata exceeds limits".into());
    }
    let tags = rows.iter().filter(|e| e.id == TAGS).cloned().collect();
    Ok(Layout {
        header,
        segment,
        rows,
        tags,
        doctype,
    })
}
pub(super) fn read(path: &Path) -> Result<(Fields, Vec<String>, String), String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let layout = layout(&mut file)?;
    let (mut fields, available) = tags::read(&mut file, &layout.tags)?;
    if fields["title"].is_empty() {
        for info in layout.rows.iter().filter(|e| e.id == INFO) {
            for child in ebml::children(&mut file, info.body, info.end)? {
                if child.id == 0x7ba9 {
                    fields
                        .entry("title".into())
                        .or_default()
                        .push(ebml::text(&mut file, &child)?);
                }
            }
        }
    }
    Ok((
        fields,
        available,
        if layout.doctype == "webm" {
            "WebM"
        } else {
            "Matroska"
        }
        .into(),
    ))
}
fn seek(id: u64, offset: u64) -> Result<Vec<u8>, String> {
    let bytes = id.to_be_bytes();
    let start = bytes
        .iter()
        .position(|b| *b != 0)
        .ok_or("invalid seek ID")?;
    let mut body = ebml::encode(0x53ab, &bytes[start..])?;
    let bytes = offset.to_be_bytes();
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(7);
    body.extend(ebml::encode(0x53ac, &bytes[start..])?);
    ebml::encode(0x4dbb, &body)
}
pub(super) fn save(path: &Path, fields: &Fields) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let layout = layout(&mut file)?;
    let body = tags::rewrite(&mut file, &layout.tags, fields)?;
    let encoded = if body.is_empty() {
        Vec::new()
    } else {
        ebml::encode(TAGS, &body)?
    };
    let mut index = Vec::new();
    for row in layout
        .rows
        .iter()
        .filter(|e| !matches!(e.id, SEEK | TAGS | 0xec | 0xbf | CLUSTER))
    {
        index.extend(seek(row.id, row.start - layout.segment.body)?);
    }
    if !encoded.is_empty() {
        index.extend(seek(TAGS, layout.segment.end - layout.segment.body)?);
    }
    let required = ebml::encode(SEEK, &index)?.len() as u64;
    let first_cluster = layout
        .rows
        .iter()
        .find(|e| e.id == CLUSTER)
        .ok_or("Matroska cluster unavailable")?
        .start;
    let mut slot: Option<Element> = None;
    let mut anchor = None;
    for row in layout.rows.iter().take_while(|e| e.start < first_cluster) {
        if matches!(row.id, SEEK | TAGS | 0xec) {
            if let Some(run) = &mut slot {
                run.end = row.end;
            } else {
                slot = Some(row.clone());
            }
            if slot
                .as_ref()
                .is_some_and(|run| run.end - run.start >= required)
            {
                anchor = slot;
                break;
            }
        } else {
            slot = None;
        }
    }
    let anchor = anchor.ok_or("no front metadata index slot without moving Matroska media")?;
    let end = layout.segment.end + encoded.len() as u64;
    let length = if layout.segment.unknown {
        None
    } else {
        Some(ebml::size(end - layout.segment.body, layout.segment.width)?)
    };
    for row in layout.rows.iter().filter(|e| matches!(e.id, SEEK | TAGS)) {
        ebml::void(&mut file, row)?;
    }
    ebml::replace(&mut file, &anchor, SEEK, &index)?;
    // Container title is a competing metadata alias, not an encoded stream property.
    if fields.contains_key("title") {
        for info in layout.rows.iter().filter(|e| e.id == INFO) {
            for child in ebml::children(&mut file, info.body, info.end)? {
                if child.id == 0x7ba9 {
                    ebml::void(&mut file, &child)?;
                }
            }
            ebml::crc(&mut file, info)?;
        }
    }
    io::write(&mut file, layout.segment.end, &encoded)?;
    if let Some(length) = length {
        io::write(
            &mut file,
            layout.segment.body - layout.segment.width as u64,
            &length,
        )?;
    }
    let mut segment = layout.segment;
    segment.end = end;
    ebml::crc(&mut file, &segment)?;
    Ok(())
}
pub(super) fn digest(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let layout = layout(&mut file)?;
    let mut hash = TransportDigest::new(0, 1)?;
    io::hash(&mut file, layout.header.start, layout.header.end, &mut hash)?;
    for row in layout.rows {
        match row.id {
            TAGS | SEEK | 0xec | 0xbf => {}
            INFO => {
                for child in ebml::children(&mut file, row.body, row.end)?
                    .into_iter()
                    .filter(|e| !matches!(e.id, 0x7ba9 | 0xec | 0xbf))
                {
                    io::hash(&mut file, child.start, child.end, &mut hash)?;
                }
            }
            _ => io::hash(&mut file, row.start, row.end, &mut hash)?,
        }
    }
    Ok(hash.digest())
}
