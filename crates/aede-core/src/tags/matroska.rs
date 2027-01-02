//! Matroska/WebM metadata from the same protected reader used for playback.
use super::{RawTags, TagError};
use std::{
    fs::File,
    panic::{AssertUnwindSafe, catch_unwind},
};
use symphonia::core::{
    codecs::*,
    formats::FormatOptions,
    meta::{StandardTagKey, Value},
    probe::Hint,
};

pub(super) fn read(file: &mut File) -> Result<RawTags, TagError> {
    catch_unwind(AssertUnwindSafe(|| read_inner(file)))
        .map_err(|_| TagError::Malformed("Matroska metadata reader failed"))?
}
fn read_inner(file: &mut File) -> Result<RawTags, TagError> {
    let mut probed =
        aede_audio::decode::probe_file(file.try_clone()?, &Hint::new(), &FormatOptions::default())
            .map_err(|_| TagError::Malformed("unsupported or invalid Matroska audio"))?;
    let params = aede_audio::decode::codec_parameters(&probed.params)
        .map_err(|_| TagError::Malformed("unsupported Matroska codec configuration"))?;
    let (codec, lossless) = match params.codec {
        CODEC_TYPE_FLAC => ("flac", true),
        CODEC_TYPE_ALAC => ("alac", true),
        CODEC_TYPE_AAC => ("aac", false),
        CODEC_TYPE_EAC3 if aede_audio::decode::is_enhanced_ac3(&params) => ("eac3", false),
        CODEC_TYPE_EAC3 => ("ac3", false),
        CODEC_TYPE_MP1 => ("mp1", false),
        CODEC_TYPE_MP2 => ("mp2", false),
        CODEC_TYPE_MP3 => ("mp3", false),
        CODEC_TYPE_VORBIS => ("vorbis", false),
        CODEC_TYPE_OPUS => ("opus", false),
        CODEC_TYPE_PCM_S8 | CODEC_TYPE_PCM_U8 | CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S16BE
        | CODEC_TYPE_PCM_S24LE | CODEC_TYPE_PCM_S24BE | CODEC_TYPE_PCM_S32LE
        | CODEC_TYPE_PCM_S32BE => ("pcm", true),
        CODEC_TYPE_PCM_F32LE | CODEC_TYPE_PCM_F32BE | CODEC_TYPE_PCM_F64LE
        | CODEC_TYPE_PCM_F64BE => ("pcm_float", true),
        _ => return Err(TagError::Malformed("Matroska audio codec is not supported")),
    };
    let mut tags = RawTags::default();
    tags.properties.container = "matroska".into();
    tags.properties.codec = codec.into();
    tags.properties.lossless = lossless;
    tags.properties.sample_rate = params.sample_rate.filter(|rate| *rate > 0);
    tags.properties.channels = params
        .channels
        .and_then(|mask| u16::try_from(mask.count()).ok());
    tags.properties.bit_depth = lossless
        .then_some(params.bits_per_sample)
        .flatten()
        .and_then(|bits| u16::try_from(bits).ok());
    let timing = params.time_base.zip(params.n_frames).or_else(|| {
        let original = &probed
            .format
            .tracks()
            .iter()
            .find(|track| track.id == probed.track_id)?
            .codec_params;
        original.time_base.zip(original.n_frames)
    });
    tags.properties.duration_ms = timing.and_then(|(base, mut frames)| {
        if params.codec == CODEC_TYPE_OPUS {
            let head = params.extra_data.as_deref()?;
            let bytes = head.get(10..12)?;
            frames = frames.checked_sub(u64::from(u16::from_le_bytes([bytes[0], bytes[1]])))?;
        }
        let time = base.calc_time(frames);
        time.seconds
            .checked_mul(1000)?
            .checked_add((time.frac * 1000.0).round() as u64)
    });
    if let Some(revision) = probed.format.metadata().current() {
        for tag in revision.tags() {
            let Value::String(value) = &tag.value else {
                continue;
            };
            let key = match tag.std_key {
                Some(StandardTagKey::TrackTitle) => "title",
                Some(StandardTagKey::Artist) => "artist",
                Some(StandardTagKey::Album) => "album",
                Some(StandardTagKey::AlbumArtist) => "albumartist",
                Some(StandardTagKey::TrackNumber) => "tracknumber",
                Some(StandardTagKey::DiscNumber) => "discnumber",
                Some(StandardTagKey::Genre) => "genre",
                Some(StandardTagKey::Date) => "date",
                _ => tag.key.as_str(),
            };
            tags.insert(key, value.as_str());
        }
    }
    if tags.first("title").is_none()
        && let Some(title) = &probed.container_title
    {
        tags.insert("title", title);
    }
    Ok(tags)
}
