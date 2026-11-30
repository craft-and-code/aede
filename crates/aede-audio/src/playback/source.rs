//! Continuous sample processing; source ownership and device ACKs stay with the player.
use crate::dsp::{
    PcmFormat, ToneControls,
    session::{PcmSession, SessionBlock},
};
/// Source-attributed output, independent of accounts, devices and transport ACKs.
pub type Part = ChannelPart<2>;
/// Attribution and complete PCM frames on a fixed-width bus.
pub struct ChannelPart<const N: usize> {
    /// Caller-owned source occurrence identity.
    pub token: usize,
    /// Complete bus frames after source gain, rate and tone.
    pub frames: Vec<[f64; N]>,
    /// Final source frame has left the converter; device consumption is separate.
    pub complete: bool,
}
fn parts<const N: usize>(block: SessionBlock<'_>) -> Vec<ChannelPart<N>> {
    block
        .spans
        .iter()
        .map(|span| ChannelPart {
            token: span.token,
            frames: block.samples[span.samples.clone()]
                .as_chunks::<N>()
                .0
                .to_vec(),
            complete: span.complete,
        })
        .collect()
}
/// Stateful stereo source processor shared by sequential and overlapping playback.
pub type SourceProcessor = ChannelSourceProcessor<2>;
/// One converter/gain/tone implementation for stereo and multichannel mixers.
pub struct ChannelSourceProcessor<const N: usize> {
    rate: u32,
    quality: crate::dsp::ResamplingQuality,
    session: Option<PcmSession>,
    unclipped: bool,
}
impl<const N: usize> ChannelSourceProcessor<N> {
    /// Select a fixed device clock without opening any device.
    pub fn new(rate: u32) -> Self {
        Self::with_quality(rate, crate::dsp::ResamplingQuality::Standard)
    }
    pub fn with_quality(rate: u32, quality: crate::dsp::ResamplingQuality) -> Self {
        Self {
            quality,
            rate,
            session: None,
            unclipped: false,
        }
    }
    /// Begin a guarded source visit, retaining compatible converter histories.
    pub fn begin(
        &mut self,
        token: usize,
        rate: u32,
        tone: ToneControls,
        gain: f64,
    ) -> Result<Vec<ChannelPart<N>>, String> {
        self.begin_output(token, rate, tone, gain, false)
    }
    /// Begin a source visit; unclipped output is reserved for post-mix protection.
    pub fn begin_output(
        &mut self,
        token: usize,
        rate: u32,
        tone: ToneControls,
        gain: f64,
        unclipped: bool,
    ) -> Result<Vec<ChannelPart<N>>, String> {
        self.begin_output_filtered(token, rate, tone, gain, unclipped, None)
    }
    /// Capture a visit-specific EQ filter while retaining unchanged filter history.
    pub fn begin_output_filtered(
        &mut self,
        token: usize,
        rate: u32,
        tone: ToneControls,
        gain: f64,
        unclipped: bool,
        filter: Option<crate::dsp::multichannel::Profile>,
    ) -> Result<Vec<ChannelPart<N>>, String> {
        let format = PcmFormat::new(rate, N as u16).map_err(|e| e.to_string())?;
        PcmSession::validate_source_filter(format, filter.as_ref()).map_err(|e| e.to_string())?;
        // A refused gain must not replace a compatible visit's filter history.
        let mut validation =
            crate::dsp::Dsp::new(PcmFormat::new(self.rate, N as u16).map_err(|e| e.to_string())?);
        validation.set_gain_db(gain, 0).map_err(|e| e.to_string())?;
        if self
            .session
            .as_ref()
            .is_none_or(|s| !s.compatible(format, self.rate, tone) || self.unclipped != unclipped)
        {
            let mut next = (if unclipped {
                PcmSession::unclipped_with_quality
            } else {
                PcmSession::with_quality
            })(format, self.rate, tone, self.quality)
            .map_err(|e| e.to_string())?;
            next.set_source_filter(filter).map_err(|e| e.to_string())?;
            next.begin_track(token, gain).map_err(|e| e.to_string())?;
            // Preparing a successor can fail. Retire the old converter only
            // after its complete replacement is ready to receive source PCM.
            let output = self.finish()?;
            self.session = Some(next);
            self.unclipped = unclipped;
            return Ok(output);
        }
        let session = self
            .session
            .as_mut()
            .ok_or("PCM source processing unavailable.")?;
        session
            .set_source_filter(filter)
            .map_err(|e| e.to_string())?;
        session
            .begin_track(token, gain)
            .map_err(|e| e.to_string())?;
        Ok(Vec::new())
    }
    /// Convert complete stereo source frames with their active visit gain.
    pub fn push(&mut self, frames: &[[f64; N]]) -> Result<Vec<ChannelPart<N>>, String> {
        let samples: Vec<_> = frames.iter().flatten().copied().collect();
        self.session
            .as_mut()
            .ok_or("PCM source processing unavailable.")?
            .push_source(&samples)
            .map(parts)
            .map_err(|e| e.to_string())
    }
    /// Apply shared, smoothed source controls on the worker; no decoder/device is reopened.
    pub fn update_controls(
        &mut self,
        token: usize,
        tone: ToneControls,
        gain_db: f64,
    ) -> Result<bool, String> {
        self.session.as_mut().map_or(Ok(false), |session| {
            session
                .update_controls(token, tone, gain_db)
                .map_err(|error| error.to_string())
        })
    }
    /// Seal a source visit without inventing a natural-join fade.
    pub fn end(&mut self) -> Result<Vec<ChannelPart<N>>, String> {
        self.session
            .as_mut()
            .ok_or("PCM source processing unavailable.")?
            .end_track()
            .map(parts)
            .map_err(|e| e.to_string())
    }
    /// Drain converter latency and unique visit completions once.
    pub fn finish(&mut self) -> Result<Vec<ChannelPart<N>>, String> {
        let output = self
            .session
            .as_mut()
            .map(|s| s.finish().map(parts).map_err(|e| e.to_string()))
            .transpose()?
            .unwrap_or_default();
        self.session = None;
        Ok(output)
    }
}
#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
