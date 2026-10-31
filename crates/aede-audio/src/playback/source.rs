//! Continuous sample processing; source ownership and device ACKs stay with the player.
use crate::dsp::{
    PcmFormat, ToneControls,
    session::{PcmSession, SessionBlock},
};
/// Source-attributed output, independent of accounts, devices and transport ACKs.
pub struct Part {
    /// Caller-owned source occurrence identity.
    pub token: usize,
    /// Complete stereo frames after source gain, rate and tone.
    pub frames: Vec<[f32; 2]>,
    /// Final source frame has left the converter; device consumption is separate.
    pub complete: bool,
}
fn parts(block: SessionBlock<'_>) -> Vec<Part> {
    block
        .spans
        .iter()
        .map(|span| Part {
            token: span.token,
            frames: block.samples[span.samples.clone()]
                .as_chunks::<2>()
                .0
                .to_vec(),
            complete: span.complete,
        })
        .collect()
}
/// Stateful stereo source processor shared by sequential and overlapping playback.
pub struct SourceProcessor {
    rate: u32,
    quality: crate::dsp::ResamplingQuality,
    session: Option<PcmSession>,
    unclipped: bool,
}
impl SourceProcessor {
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
        gain: f32,
    ) -> Result<Vec<Part>, String> {
        self.begin_output(token, rate, tone, gain, false)
    }
    /// Begin a source visit; unclipped output is reserved for post-mix protection.
    pub fn begin_output(
        &mut self,
        token: usize,
        rate: u32,
        tone: ToneControls,
        gain: f32,
        unclipped: bool,
    ) -> Result<Vec<Part>, String> {
        let format = PcmFormat::new(rate, 2).map_err(|e| e.to_string())?;
        let mut output = Vec::new();
        if self
            .session
            .as_ref()
            .is_some_and(|s| !s.compatible(format, self.rate, tone) || self.unclipped != unclipped)
        {
            output.extend(self.finish()?);
        }
        if self.session.is_none() {
            self.session = Some(
                (if unclipped {
                    PcmSession::unclipped_with_quality
                } else {
                    PcmSession::with_quality
                })(format, self.rate, tone, self.quality)
                .map_err(|e| e.to_string())?,
            );
            self.unclipped = unclipped;
        }
        self.session
            .as_mut()
            .ok_or("PCM source processing unavailable.")?
            .begin_track(token, gain)
            .map_err(|e| e.to_string())?;
        Ok(output)
    }
    /// Convert complete stereo source frames with their active visit gain.
    pub fn push(&mut self, frames: &[[f32; 2]]) -> Result<Vec<Part>, String> {
        let samples: Vec<_> = frames.iter().flatten().copied().collect();
        self.session
            .as_mut()
            .ok_or("PCM source processing unavailable.")?
            .push_source(&samples)
            .map(parts)
            .map_err(|e| e.to_string())
    }
    /// Seal a source visit without inventing a natural-join fade.
    pub fn end(&mut self) -> Result<Vec<Part>, String> {
        self.session
            .as_mut()
            .ok_or("PCM source processing unavailable.")?
            .end_track()
            .map(parts)
            .map_err(|e| e.to_string())
    }
    /// Drain converter latency and unique visit completions once.
    pub fn finish(&mut self) -> Result<Vec<Part>, String> {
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
