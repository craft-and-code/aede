//! Preserve scoped/binary/unknown Matroska tags; edit only unqualified file-level text.
use super::{
    Fields,
    ebml::{self, Element},
    video_binary as io,
};
use std::fs::File;
const KEYS: &[(&str, &str)] = &[
    ("title", "TITLE"),
    ("artist", "ARTIST"),
    ("album", "ALBUM"),
    ("album_artist", "ALBUM_ARTIST"),
    ("composer", "COMPOSER"),
    ("year", "DATE_RELEASED"),
    ("genre", "GENRE"),
    ("track", "TRACKNUMBER"),
    ("disc", "DISCNUMBER"),
    ("comment", "COMMENT"),
];
pub(super) fn name(field: &str) -> Result<&str, String> {
    if let Some((_, name)) = KEYS.iter().find(|(key, _)| *key == field) {
        return Ok(name);
    }
    field
        .strip_prefix("extra:")
        .filter(|key| {
            !key.is_empty()
                && key.len() <= 128
                && key
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
        .ok_or_else(|| "unsupported Matroska text key".into())
}
fn field(name: &str, level: Option<u64>) -> String {
    match (name, level) {
        ("TITLE", Some(50)) => "album".into(),
        ("ARTIST", Some(50)) => "album_artist".into(),
        ("PART_NUMBER", Some(40)) => "disc".into(),
        ("PART_NUMBER", Some(30)) => "track".into(),
        ("TOTAL_PARTS", Some(30)) => "track_total".into(),
        ("TOTAL_PARTS", Some(40)) => "disc_total".into(),
        ("DATE_RELEASE", _) => "year".into(),
        ("TRACK", _) => "track".into(),
        ("DISC", _) => "disc".into(),
        _ => KEYS
            .iter()
            .find(|(_, key)| *key == name)
            .map(|(key, _)| (*key).into())
            .unwrap_or_else(|| format!("extra:{name}")),
    }
}
fn target(file: &mut File, rows: &[Element]) -> Result<(bool, Option<u64>), String> {
    let mut global = true;
    let mut level = None;
    for targets in rows.iter().filter(|e| e.id == 0x63c0) {
        for e in ebml::children(file, targets.body, targets.end)? {
            if matches!(e.id, 0x63c5 | 0x63c9 | 0x63c4 | 0x63c6) && ebml::uint(file, &e)? != 0 {
                global = false;
            }
            if e.id == 0x68ca {
                level = Some(ebml::uint(file, &e)?);
            }
        }
    }
    Ok((global, level))
}
struct Simple {
    field: String,
    value: Option<String>,
    editable: bool,
}
fn simple(file: &mut File, e: &Element, level: Option<u64>) -> Result<Option<Simple>, String> {
    let rows = ebml::children(file, e.body, e.end)?;
    let names: Vec<_> = rows.iter().filter(|e| e.id == 0x45a3).collect();
    if names.len() != 1 {
        return Err("ambiguous Matroska tag name".into());
    }
    let name = ebml::text(file, names[0])?.to_ascii_uppercase();
    if name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return Ok(None);
    }
    let mut neutral = true;
    for child in &rows {
        if matches!(child.id, 0x447a | 0x447b)
            && !matches!(ebml::text(file, child)?.as_str(), "" | "und")
        {
            neutral = false;
        }
        if child.id == 0x4484 && ebml::uint(file, child)? != 1 {
            neutral = false;
        }
    }
    if !neutral {
        return Ok(None);
    }
    let values: Vec<_> = rows.iter().filter(|e| e.id == 0x4487).collect();
    if values.len() > 1 {
        return Err("ambiguous Matroska tag string".into());
    }
    let value = values.first().map(|e| ebml::text(file, e)).transpose()?;
    let editable = value.is_some() && !rows.iter().any(|e| matches!(e.id, 0x67c8 | 0x4485));
    Ok(Some(Simple {
        field: field(&name, level),
        value,
        editable,
    }))
}
pub(super) fn read(file: &mut File, tags: &[Element]) -> Result<(Fields, Vec<String>), String> {
    let mut fields = super::native_video::empty_fields();
    let mut available = vec![
        "extra:ISRC".into(),
        "extra:ENCODER".into(),
        "extra:COPYRIGHT".into(),
        "extra:LYRICS".into(),
        "extra:MUSICBRAINZ_ARTISTID".into(),
        "extra:MUSICBRAINZ_ALBUMID".into(),
    ];
    for root in tags {
        for tag in ebml::children(file, root.body, root.end)?
            .iter()
            .filter(|e| e.id == 0x7373)
        {
            let rows = ebml::children(file, tag.body, tag.end)?;
            let (global, level) = target(file, &rows)?;
            if !global {
                continue;
            }
            for row in rows.iter().filter(|e| e.id == 0x67c8) {
                if let Some(simple) = simple(file, row, level)? {
                    if simple.editable && simple.field.starts_with("extra:") {
                        available.push(simple.field.clone());
                    }
                    if let Some(value) = simple.value {
                        fields.entry(simple.field).or_default().push(value);
                    }
                }
            }
        }
    }
    for (field, total) in [("track", "track_total"), ("disc", "disc_total")] {
        if let Some(totals) = fields.remove(total) {
            let numbers = fields.entry(field.into()).or_default();
            if totals.len() != 1 || numbers.len() > 1 {
                return Err("ambiguous Matroska numbering scope".into());
            }
            let number = numbers.first().cloned().unwrap_or_default();
            *numbers = vec![format!("{number}/{}", totals[0])];
        }
    }
    available.sort();
    available.dedup();
    Ok((fields, available))
}
pub(super) fn rewrite(
    file: &mut File,
    tags: &[Element],
    fields: &Fields,
) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    for root in tags {
        for tag in ebml::children(file, root.body, root.end)? {
            if tag.id == 0xbf || tag.id == 0xec {
                continue;
            }
            if tag.id != 0x7373 {
                body.extend(ebml::raw(file, &tag)?);
                continue;
            }
            let rows = ebml::children(file, tag.body, tag.end)?;
            let (global, level) = target(file, &rows)?;
            if !global {
                body.extend(ebml::raw(file, &tag)?);
                continue;
            }
            let mut kept = Vec::new();
            let mut any = false;
            for child in rows {
                if child.id == 0xbf {
                    continue;
                }
                if child.id == 0x67c8 {
                    if let Some(simple) = simple(file, &child, level)?
                        && fields.contains_key(match simple.field.as_str() {
                            "track_total" => "track",
                            "disc_total" => "disc",
                            other => other,
                        })
                    {
                        if !simple.editable {
                            return Err("nested or binary Matroska tag cannot be flattened".into());
                        }
                        continue;
                    }
                    any = true;
                }
                kept.extend(ebml::raw(file, &child)?);
            }
            if any {
                body.extend(ebml::encode(0x7373, &kept)?);
            }
        }
    }
    let mut values = ebml::encode(0x63c0, &[])?;
    let mut any = false;
    for (field, contents) in fields {
        let name = name(field)?;
        for value in contents {
            let mut simple = ebml::encode(0x45a3, name.as_bytes())?;
            simple.extend(ebml::encode(0x4487, value.as_bytes())?);
            values.extend(ebml::encode(0x67c8, &simple)?);
            any = true;
        }
    }
    if any {
        body.extend(ebml::encode(0x7373, &values)?);
    }
    if body.len() as u64 > io::MAX_META {
        return Err("Matroska tags exceed limits".into());
    }
    Ok(body)
}
