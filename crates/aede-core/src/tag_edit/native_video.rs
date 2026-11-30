//! Native metadata writers for containers not covered by Lofty, without media decoding or remuxing.
use super::{Fields, avi, matroska, video_binary as io};
use std::{fs::File, path::Path};
#[derive(Clone, Copy)]
enum Kind {
    Avi,
    Matroska,
}
fn kind(path: &Path) -> Result<Option<Kind>, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if size < 12 {
        return Ok(None);
    }
    let header = io::read(&mut file, 0, 12)?;
    Ok(if header.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some(Kind::Matroska)
    } else if &header[..4] == b"RIFF" && &header[8..12] == b"AVI " {
        Some(Kind::Avi)
    } else {
        None
    })
}
pub(super) fn empty_fields() -> Fields {
    super::BASIC
        .iter()
        .map(|(key, _)| ((*key).into(), vec![]))
        .chain([("track".into(), vec![]), ("disc".into(), vec![])])
        .collect()
}
pub(super) struct Data {
    pub fields: Fields,
    pub available: Vec<String>,
    pub format: String,
}
pub(super) fn read(path: &Path) -> Result<Option<Data>, String> {
    Ok(match kind(path)? {
        Some(Kind::Matroska) => {
            let (fields, available, format) = matroska::read(path)?;
            Some(Data {
                fields,
                available,
                format,
            })
        }
        Some(Kind::Avi) => {
            let (fields, available) = avi::read(path)?;
            Some(Data {
                fields,
                available,
                format: "RiffInfo (AVI)".into(),
            })
        }
        None => None,
    })
}
pub(super) fn save(path: &Path, fields: &Fields) -> Result<bool, String> {
    let Some(kind) = kind(path)? else {
        return Ok(false);
    };
    // Reuse the same number/text constraints, and validate native extra names separately.
    let basic = fields
        .iter()
        .filter(|(key, _)| !key.starts_with("extra:"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect::<Fields>();
    if !basic.is_empty() {
        super::edit(
            &mut lofty::tag::Tag::new(lofty::tag::TagType::Id3v2),
            &basic,
        )?;
    }
    if fields.is_empty()
        || fields.len() > 128
        || fields
            .values()
            .any(|v| v.len() > 32 || v.iter().any(|s| s.len() > 16384 || s.contains('\0')))
    {
        return Err("tag text exceeds its limits".into());
    }
    match kind {
        Kind::Matroska => matroska::save(path, fields)?,
        Kind::Avi => avi::save(path, fields)?,
    }
    Ok(true)
}
pub(super) fn digest(path: &Path) -> Result<Option<String>, String> {
    match kind(path)? {
        Some(Kind::Matroska) => matroska::digest(path).map(Some),
        Some(Kind::Avi) => avi::digest(path).map(Some),
        None => Ok(None),
    }
}
