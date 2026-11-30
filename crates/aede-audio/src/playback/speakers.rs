//! Speaker association before mixing: one canonical bus, explicit stereo fallback.
use crate::dsp::{ChannelLayout, StereoDownmixer};
/// Decode bounded f64le source frames to an eight-slot bus, preserving their original order.
pub fn decode_bus_frames(
    bytes: &[u8],
    channels: usize,
    unclipped: bool,
) -> Result<Vec<[f64; 8]>, String> {
    if !(1..=8).contains(&channels)
        || bytes.is_empty()
        || bytes.len() > 32768
        || !bytes.len().is_multiple_of(8 * channels)
    {
        return Err("Invalid PCM frame.".into());
    }
    let limit = if unclipped { 1e6 } else { 1.000001 };
    bytes
        .chunks_exact(8 * channels)
        .map(|bytes| {
            let mut frame = [0.; 8];
            for (sample, bytes) in frame.iter_mut().zip(bytes.as_chunks::<8>().0) {
                let value = f64::from_le_bytes(*bytes);
                if !value.is_finite() || value.abs() > limit {
                    return Err("Invalid PCM sample.".into());
                }
                *sample = if unclipped {
                    value
                } else {
                    value.clamp(-1., 1.)
                };
            }
            Ok(frame)
        })
        .collect()
}
/// Validate original speaker order, then map it to an admitted device layout.
pub struct SpeakerMapper {
    source: usize,
    map: [Option<usize>; 8],
    downmix: Option<StereoDownmixer>,
    mono: bool,
}
impl SpeakerMapper {
    /// Unknown positions are refused; a stereo destination uses the existing peak-safe downmix.
    pub fn new(source: ChannelLayout, output: ChannelLayout) -> Result<Self, String> {
        let source_mask = source.mask().ok_or("Missing source speaker positions.")?;
        let output_mask = output.mask().ok_or("Missing output speaker positions.")?;
        if !(1..=8).contains(&source.channels())
            || !(2..=8).contains(&output.channels())
            || source.ffmpeg_name().is_none()
            || output.ffmpeg_name().is_none()
        {
            return Err("Unsupported speaker layout.".into());
        }
        // Canonical mono expands to the front pair. An explicit center mono
        // keeps its speaker on wider sinks; only an explicit stereo sink expands it.
        let mono = source == ChannelLayout::MONO
            || (source == ChannelLayout::Mask(0x4) && output == ChannelLayout::STEREO);
        let source_mask = if mono { 0x1 } else { source_mask };
        let downmix = (source.channels() > 2 && output == ChannelLayout::STEREO)
            .then(|| StereoDownmixer::new(source).map_err(|e| e.to_string()))
            .transpose()?;
        let mut map = [None; 8];
        if downmix.is_none() {
            if source_mask & !output_mask != 0 {
                return Err("Output speaker layout cannot preserve the source positions.".into());
            }
            for (out, bit) in (0..32).filter(|b| output_mask & (1 << b) != 0).enumerate() {
                if source_mask & (1 << bit) != 0 {
                    map[out] = Some((source_mask & ((1 << bit) - 1)).count_ones() as usize);
                }
            }
        }
        Ok(Self {
            source: usize::from(source.channels()),
            map,
            downmix,
            mono,
        })
    }
    /// Input uses original mask order in its first slots; output's unused slots are zero.
    pub fn frame(&self, frame: [f64; 8]) -> Result<[f64; 8], String> {
        if frame.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
            || frame[self.source..].iter().any(|v| *v != 0.)
        {
            return Err("Invalid source speaker frame.".into());
        }
        let mut output = [0.; 8];
        if let Some(downmix) = &self.downmix {
            downmix
                .process(&frame[..self.source], &mut output[..2])
                .map_err(|e| e.to_string())?;
        } else {
            for (slot, source) in output.iter_mut().zip(self.map) {
                if let Some(source) = source {
                    *slot = frame[source];
                }
            }
            if self.mono {
                output[1] = output[0];
            }
        }
        Ok(output)
    }
}
#[cfg(test)]
#[path = "speakers_tests.rs"]
mod tests;
