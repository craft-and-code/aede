//! Explicit, preview-bound tag editing. Ordinary catalogue operations stay read-only.
use lofty::{
    config::WriteOptions,
    file::TaggedFileExt,
    tag::{ItemKey, ItemValue, Tag, TagExt, TagItem},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
mod avi;
mod ebml;
mod matroska;
mod matroska_tags;
mod mp4;
mod native_video;
mod transaction;
mod video_binary;
mod vorbis;
pub use transaction::Prepared;
#[cfg(test)]
#[path = "native_video_tests.rs"]
mod native_video_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

/// Text values retain their multiplicity; an empty list removes the field.
pub type Fields = BTreeMap<String, Vec<String>>;

/// A field can hold up to 32 values of 16 KiB each, without embedded NULs.
pub fn valid_text_values(values: &[String]) -> bool {
    values.len() <= 32
        && values
            .iter()
            .all(|text| text.len() <= 16_384 && !text.contains('\0'))
}

/// The exact original file and editable text, not catalogue-derived metadata.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    /// SHA-256 of all original bytes, checked again before publication.
    pub revision: String,
    /// Container-specific tag vocabulary.
    pub format: String,
    /// Standard fields and supported extended text fields.
    pub fields: Fields,
    /// Additional text keys supported by this file's native tag type.
    pub available: Vec<String>,
}
const BASIC: &[(&str, ItemKey)] = &[
    ("title", ItemKey::TrackTitle),
    ("artist", ItemKey::TrackArtist),
    ("album", ItemKey::AlbumTitle),
    ("album_artist", ItemKey::AlbumArtist),
    ("composer", ItemKey::Composer),
    ("year", ItemKey::RecordingDate),
    ("genre", ItemKey::Genre),
    ("comment", ItemKey::Comment),
];
fn regular(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file()
        || meta.len() > 4 * 1024 * 1024 * 1024
        || path.canonicalize().map_err(|e| e.to_string())? != path
    {
        return Err("tag editing requires a regular canonical file of at most 4 GiB".into());
    }
    Ok(())
}
fn revision(path: &Path) -> Result<String, String> {
    regular(path)?;
    Ok(aede_audio::integrity::audit_file(path, None, || Ok(()))?.sha256)
}
fn open(path: &Path) -> Result<(lofty::file::TaggedFile, Tag), String> {
    regular(path)?;
    // Adjacent movies and staged copies can use extensions outside Lofty's lookup table.
    let file = lofty::probe::Probe::open(path)
        .map_err(|e| e.to_string())?
        .guess_file_type()
        .map_err(|e| e.to_string())?
        .options(lofty::config::ParseOptions::new().read_properties(false))
        .read()
        .map_err(|e| e.to_string())?;
    let kind = file.file_type().primary_tag_type();
    let tag = file
        .primary_tag()
        .cloned()
        .unwrap_or_else(|| Tag::new(kind));
    Ok((file, tag))
}
fn values(tag: &Tag, key: ItemKey) -> Vec<String> {
    tag.items()
        .filter(|i| i.key() == key)
        .filter_map(|i| match i.value() {
            ItemValue::Text(v) | ItemValue::Locator(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}
fn number(tag: &Tag, key: ItemKey, total: ItemKey) -> Vec<String> {
    let n = values(tag, key).first().cloned().unwrap_or_default();
    let t = values(tag, total).first().cloned().unwrap_or_default();
    if n.is_empty() && t.is_empty() {
        vec![]
    } else if t.is_empty() {
        vec![n]
    } else {
        vec![format!("{n}/{t}")]
    }
}
fn standard(key: ItemKey) -> bool {
    BASIC.iter().any(|(_, k)| *k == key)
        || key == ItemKey::Year
        || [
            ItemKey::TrackNumber,
            ItemKey::TrackTotal,
            ItemKey::DiscNumber,
            ItemKey::DiscTotal,
        ]
        .contains(&key)
}
/// Read typed embedded images under the same file admission as text tags, without hashing audio.
pub fn read_pictures(path: &Path) -> Result<Vec<(u8, Vec<u8>)>, String> {
    regular(path)?;
    let stamp = crate::integrity_sources::stamp(path)?;
    let pictures = crate::artwork::typed_pictures(path).map_err(|error| error.to_string())?;
    if crate::integrity_sources::stamp(path)? != stamp {
        return Err("file changed while reading pictures".into());
    }
    Ok(pictures)
}

/// Read actual tags and a full-file optimistic revision without writing anything.
pub fn read(path: &Path) -> Result<Snapshot, String> {
    let stamp = crate::integrity_sources::stamp(path)?;
    let before = revision(path)?;
    if let Some(data) = native_video::read(path)? {
        if crate::integrity_sources::stamp(path)? != stamp {
            return Err("file changed while reading tags".into());
        }
        return Ok(Snapshot {
            revision: before,
            fields: data.fields,
            available: data.available,
            format: data.format,
        });
    }
    let (_, tag) = open(path)?;
    let kind = tag.tag_type();
    let mut fields: Fields = BASIC
        .iter()
        .map(|(name, key)| ((*name).into(), values(&tag, *key)))
        .collect();
    if fields.get("year").is_some_and(Vec::is_empty) {
        fields.insert("year".into(), values(&tag, ItemKey::Year));
    }
    fields.insert(
        "track".into(),
        number(&tag, ItemKey::TrackNumber, ItemKey::TrackTotal),
    );
    fields.insert(
        "disc".into(),
        number(&tag, ItemKey::DiscNumber, ItemKey::DiscTotal),
    );
    for item in tag.items() {
        if !standard(item.key())
            && let Some(name) = item.key().map_key(kind)
        {
            let v = values(&tag, item.key());
            if !v.is_empty() {
                fields.insert(format!("extra:{name}"), v);
            }
        }
    }
    let mut available: Vec<_> = [
        ItemKey::Isrc,
        ItemKey::Bpm,
        ItemKey::Mood,
        ItemKey::Conductor,
        ItemKey::Remixer,
        ItemKey::Producer,
        ItemKey::Publisher,
        ItemKey::Label,
        ItemKey::CatalogNumber,
        ItemKey::Barcode,
        ItemKey::Language,
        ItemKey::Lyrics,
        ItemKey::Work,
        ItemKey::OriginalArtist,
        ItemKey::OriginalAlbumTitle,
        ItemKey::EncodedBy,
        ItemKey::EncoderSoftware,
        ItemKey::CopyrightMessage,
        ItemKey::ReplayGainTrackGain,
        ItemKey::ReplayGainTrackPeak,
        ItemKey::ReplayGainAlbumGain,
        ItemKey::ReplayGainAlbumPeak,
        ItemKey::MusicBrainzRecordingId,
        ItemKey::MusicBrainzTrackId,
        ItemKey::MusicBrainzReleaseId,
        ItemKey::MusicBrainzReleaseArtistId,
        ItemKey::MusicBrainzArtistId,
    ]
    .iter()
    .filter(|key| !standard(**key))
    .filter_map(|key| key.map_key(kind).map(|name| format!("extra:{name}")))
    .collect();
    available.sort();
    available.dedup();
    if crate::integrity_sources::stamp(path)? != stamp {
        return Err("file changed while reading tags".into());
    }
    Ok(Snapshot {
        revision: before,
        format: format!("{kind:?}"),
        fields,
        available,
    })
}
fn replace(tag: &mut Tag, key: ItemKey, values: &[String]) -> Result<(), String> {
    if key.map_key(tag.tag_type()).is_none() {
        return Err("field is unsupported by this format".into());
    }
    tag.remove_key(key);
    for value in values {
        if !tag.push(TagItem::new(key, ItemValue::Text(value.clone()))) {
            return Err("tag value was refused".into());
        }
    }
    Ok(())
}
fn pair(tag: &mut Tag, value: &[String], key: ItemKey, total: ItemKey) -> Result<(), String> {
    if value.len() > 1 {
        return Err("number fields accept one number/total pair".into());
    }
    let pair = value.first().map(String::as_str).unwrap_or("");
    let parts: Vec<_> = pair.split('/').collect();
    if parts.len() > 2
        || parts
            .iter()
            .any(|v| !v.is_empty() && v.parse::<u16>().ok().filter(|n| *n > 0).is_none())
    {
        return Err("invalid number/total pair".into());
    }
    let n = parts[0];
    let t = parts.get(1).copied().unwrap_or("");
    if !n.is_empty() && !t.is_empty() && n.parse::<u16>().ok() > t.parse::<u16>().ok() {
        return Err("number exceeds total".into());
    }
    replace(
        tag,
        key,
        &if n.is_empty() { vec![] } else { vec![n.into()] },
    )?;
    replace(
        tag,
        total,
        &if t.is_empty() { vec![] } else { vec![t.into()] },
    )
}
fn edit(tag: &mut Tag, fields: &Fields) -> Result<(), String> {
    if fields.is_empty() || fields.len() > 128 {
        return Err("select from 1 to 128 changed fields".into());
    }
    for (name, v) in fields {
        if !valid_text_values(v) {
            return Err("tag text exceeds its limits".into());
        }
        if name == "track" {
            pair(tag, v, ItemKey::TrackNumber, ItemKey::TrackTotal)?;
        } else if name == "disc" {
            pair(tag, v, ItemKey::DiscNumber, ItemKey::DiscTotal)?;
        } else {
            let key = BASIC
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, k)| *k)
                .or_else(|| {
                    name.strip_prefix("extra:")
                        .and_then(|raw| ItemKey::from_key(tag.tag_type(), raw))
                        .filter(|key| !standard(*key))
                })
                .ok_or("unknown or non-text field")?;
            if name == "year" {
                tag.remove_key(ItemKey::Year);
            }
            replace(tag, key, v)?;
        }
    }
    Ok(())
}
fn save(path: &Path, fields: &Fields) -> Result<(), String> {
    if native_video::save(path, fields)? {
        return Ok(());
    }
    let (file, mut tag) = open(path)?;
    if vorbis::save(path, file.file_type(), fields)? {
        return Ok(());
    }
    edit(&mut tag, fields)?;
    tag.save_to_path(path, WriteOptions::default())
        .map_err(|e| e.to_string())
}

/// Inspect a discovered video without inventing original metadata for an unsupported container.
pub fn video_snapshot(path: &Path) -> Result<(Snapshot, Option<String>), String> {
    match read(path) {
        Ok(snapshot)
            if matches!(
                snapshot.format.as_str(),
                "Matroska" | "WebM" | "RiffInfo (AVI)"
            ) =>
        {
            Ok((snapshot, None))
        }
        Ok(snapshot) if snapshot.format == "Mp4Ilst" => {
            let refusal = mp4::validate(path).err().map(|_| {
                "Ce conteneur vidéo ne permet pas la modification sûre des tags.".to_owned()
            });
            Ok((snapshot, refusal))
        }
        other => {
            let snapshot = other.unwrap_or(Snapshot {
                revision: revision(path)?,
                format: "Video".into(),
                fields: Fields::new(),
                available: vec![],
            });
            Ok((
                snapshot,
                Some(
                    "L’écriture des tags de ce format vidéo n’est pas encore prise en charge."
                        .into(),
                ),
            ))
        }
    }
}
