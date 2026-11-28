//! Native-clock, known-speaker PCM from optical or other in-process decoders.
use super::{PlaybackProfile, PlaybackSession, SourceGain};
use crate::dsp::{ChannelLayout, PcmFormat};
/// The shared whole-session DSP for one bounded native-clock media voice.
/// Decoding and device conversion remain with the host; no stereo fold-down is inferred.
pub struct NativeMediaProcessor {
    session: PlaybackSession,
    scratch: Vec<f64>,
}
impl NativeMediaProcessor {
    /// Preserve input clock and all source speakers on an admitted output layout.
    pub fn new(
        input: PcmFormat,
        layout: ChannelLayout,
        profile: PlaybackProfile,
        volume: f64,
    ) -> Result<Self, String> {
        if input.channels() <= 2 && !matches!(input.layout().mask(), Some(0x1 | 0x3 | 0x4)) {
            return Err("Native media requires conventional mono/stereo speaker positions.".into());
        }
        if input.channels() > 8
            || (input.channels() > 2
                && (layout == ChannelLayout::STEREO || layout.channels() < input.channels()))
        {
            return Err("Native media requires all source speakers.".into());
        }
        let mut profile = profile;
        profile.normalize = super::Normalization::Off;
        profile.legacy = false;
        let mut session = PlaybackSession::with_output_layout(
            input,
            input.sample_rate(),
            layout,
            profile,
            volume,
        )?;
        session.begin_track(
            0,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )?;
        Ok(Self {
            session,
            scratch: Vec::new(),
        })
    }
    /// Refuse invalid buses before consuming any samples; inactive slots must be silent.
    pub fn push(&mut self, frames: &[[f64; 8]], volume: f64) -> Result<Vec<[f64; 8]>, String> {
        let channels = usize::from(self.session.input_format().channels());
        if frames.len() > 8192
            || frames.iter().any(|f| {
                f[..channels]
                    .iter()
                    .any(|v| !v.is_finite() || v.abs() > 1e12)
                    || f[channels..].iter().any(|v| *v != 0.)
            })
        {
            return Err("Invalid native media PCM bus.".into());
        }
        self.scratch.clear();
        self.scratch
            .extend(frames.iter().flat_map(|f| f[..channels].iter().copied()));
        let width = usize::from(self.session.output_format().channels());
        let block = self.session.push_source(&self.scratch, volume)?;
        Ok(block
            .samples
            .chunks_exact(width)
            .map(|f| {
                let mut bus = [0.; 8];
                bus[..width].copy_from_slice(f);
                bus
            })
            .collect())
    }
    /// Apply live controls with the same shared transitions as catalogue PCM.
    /// Pending clock, source routing and protection changes wait for an explicit reopen.
    pub fn update(&mut self, profile: PlaybackProfile) -> Result<(), String> {
        self.session.update_unmeasured(profile)
    }
    /// Drain this voice's causal filter tail once at actual source EOF, never on Pause.
    pub fn finish(&mut self, volume: f64) -> Result<Vec<[f64; 8]>, String> {
        let width = usize::from(self.session.output_format().channels());
        let mut samples = self.session.end_track(volume)?.samples.to_vec();
        samples.extend_from_slice(self.session.finish(volume)?.samples);
        Ok(samples
            .chunks_exact(width)
            .map(|f| {
                let mut bus = [0.; 8];
                bus[..width].copy_from_slice(f);
                bus
            })
            .collect())
    }
    /// Processing evidence does not establish original-word or hardware bit-perfect output.
    pub fn diagnostics(&self) -> crate::dsp::effects::DspDiagnostics {
        self.session.diagnostics()
    }
}
#[cfg(test)]
#[path = "native_media_tests.rs"]
mod tests;
