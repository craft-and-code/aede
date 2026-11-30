//! Preserve raw unknown comments, aliases, vendor and pictures; generic Tag discards their remainder.
use super::*;
use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType},
    flac::FlacFile,
    ogg::{OggPictureStorage, OpusFile, SpeexFile, VorbisFile, tag::VorbisComments},
    tag::TagType,
};
fn update(comments: &mut VorbisComments, fields: &Fields) -> Result<(), String> {
    let mut patch = Tag::new(TagType::VorbisComments);
    edit(&mut patch, fields)?;
    let mut keys = Vec::new();
    for name in fields.keys() {
        match name.as_str() {
            "track" => keys.extend([ItemKey::TrackNumber, ItemKey::TrackTotal]),
            "disc" => keys.extend([ItemKey::DiscNumber, ItemKey::DiscTotal]),
            "year" => keys.extend([ItemKey::RecordingDate, ItemKey::Year]),
            _ => keys.push(
                BASIC
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, key)| *key)
                    .or_else(|| {
                        name.strip_prefix("extra:")
                            .and_then(|key| ItemKey::from_key(TagType::VorbisComments, key))
                    })
                    .ok_or("unknown comment key")?,
            ),
        }
    }
    // remove() swaps retained comments; rebuilding keeps every untouched multi-value order.
    let retained: Vec<_> = comments
        .items()
        .filter(|(name, _)| {
            ItemKey::from_key(TagType::VorbisComments, name).is_none_or(|key| !keys.contains(&key))
        })
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let pictures = comments.remove_pictures();
    comments.clear(); // The native vendor string is separate and remains untouched.
    for (picture, information) in pictures {
        if comments
            .insert_picture(picture, Some(information))
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Err("duplicate icon pictures are not editable".into());
        }
    }
    for (name, value) in retained {
        comments.push(name, value);
    }
    for item in patch.items() {
        let name = item
            .key()
            .map_key(TagType::VorbisComments)
            .ok_or("unsupported comment key")?;
        if let ItemValue::Text(value) = item.value() {
            comments.push(name.into(), value.clone());
        }
    }
    Ok(())
}
pub(super) fn save(path: &Path, kind: FileType, fields: &Fields) -> Result<bool, String> {
    macro_rules! ogg {
        ($ty:ty) => {{
            let mut file = <$ty>::read_from(
                &mut std::fs::File::open(path).map_err(|e| e.to_string())?,
                ParseOptions::default(),
            )
            .map_err(|e| e.to_string())?;
            update(file.vorbis_comments_mut(), fields)?;
            file.save_to_path(path, WriteOptions::default())
                .map_err(|e| e.to_string())?;
        }};
    }
    match kind {
        FileType::Flac => {
            let mut file = FlacFile::read_from(
                &mut std::fs::File::open(path).map_err(|e| e.to_string())?,
                ParseOptions::default(),
            )
            .map_err(|e| e.to_string())?;
            if file.id3v2().is_some() {
                return Err("FLAC with a read-only leading ID3 tag is not editable".into());
            }
            let mut comments = file.vorbis_comments().cloned().unwrap_or_default();
            update(&mut comments, fields)?;
            let _ = file.set_vorbis_comments(comments);
            file.save_to_path(path, WriteOptions::default())
                .map_err(|e| e.to_string())?;
        }
        FileType::Opus => ogg!(OpusFile),
        FileType::Vorbis => ogg!(VorbisFile),
        FileType::Speex => ogg!(SpeexFile),
        _ => return Ok(false),
    }
    Ok(true)
}
