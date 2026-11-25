//! Native decoder adapter for the same listening PCM admitted by the minimal player.
use super::ProgrammeReader;
use crate::{
    decode::{DecodeError, PcmStreamDecoder},
    dsp::{ChannelLayout, PcmFormat, StereoDownmixer},
};
use std::path::Path;
pub(super) struct NativeReader {
    decoder: PcmStreamDecoder,
    format: PcmFormat,
    downmix: Option<StereoDownmixer>,
    samples: Vec<f64>,
}
impl NativeReader {
    pub fn open(path: &Path) -> Result<Option<Self>, String> {
        let decoder =
            PcmStreamDecoder::open_for_playback(path).map_err(|error| error.to_string())?;
        let downmix = if decoder.channels > 2 {
            Some(
                StereoDownmixer::new(
                    ChannelLayout::from_mask(
                        decoder
                            .channel_mask
                            .ok_or("Missing measurement speaker positions.")?,
                    )
                    .map_err(|error| error.to_string())?,
                )
                .map_err(|error| error.to_string())?,
            )
        } else {
            None
        };
        let format = PcmFormat::new(
            decoder.sample_rate,
            if downmix.is_some() {
                2
            } else {
                decoder.channels as u16
            },
        )
        .map_err(|error| error.to_string())?;
        Ok(Some(Self {
            decoder,
            format,
            downmix,
            samples: Vec::new(),
        }))
    }
}
impl ProgrammeReader for NativeReader {
    fn format(&self) -> PcmFormat {
        self.format
    }
    fn next_pcm(
        &mut self,
        current: &dyn Fn() -> Result<(), String>,
    ) -> Result<Option<&[f64]>, String> {
        let Some(samples) = self
            .decoder
            .next_chunk_f64_admitted(|| current().map_err(DecodeError))
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        if let Some(downmix) = &self.downmix {
            let frames = samples.len() / self.decoder.channels;
            self.samples.resize(frames * 2, 0.);
            downmix
                .process(&samples, &mut self.samples)
                .map_err(|error| error.to_string())?;
        } else {
            self.samples = samples;
        }
        Ok(Some(&self.samples))
    }
}
