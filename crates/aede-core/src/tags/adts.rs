//! AAC transport properties share the decoder's exact access-unit inventory.
use super::{AudioProperties, RawTags, TagError};
use aede_audio::decode::AdtsProperties;
use std::fs::File;

pub(super) fn read(
    file: &mut File,
    size: u64,
    properties: &AdtsProperties,
) -> Result<RawTags, TagError> {
    let mut tags = RawTags::default();
    super::id3::read_id3v2(file, &mut tags)?;
    super::id3::read_id3v1(file, size, &mut tags)?;
    let params = &properties.parameters;
    let rate = params
        .sample_rate
        .filter(|n| *n > 0)
        .ok_or(TagError::Malformed("missing ADTS clock"))?;
    let frames = params
        .n_frames
        .ok_or(TagError::Malformed("missing ADTS count"))?;
    let duration_ms = u64::try_from(u128::from(frames) * 1000 / u128::from(rate))
        .map_err(|_| TagError::Malformed("ADTS duration overflow"))?;
    tags.properties = AudioProperties {
        codec: "aac".into(),
        container: "adts".into(),
        sample_rate: Some(rate),
        channels: params.channels.and_then(|c| u16::try_from(c.count()).ok()),
        duration_ms: Some(duration_ms),
        bitrate_kbps: (frames != 0)
            .then(|| {
                u128::from(properties.encoded_bytes) * 8 * u128::from(rate)
                    / (u128::from(frames) * 1000)
            })
            .and_then(|n| u32::try_from(n).ok()),
        ..Default::default()
    };
    Ok(tags)
}

#[cfg(test)]
#[path = "adts_tests.rs"]
mod tests;
