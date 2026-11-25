//! Fixed eight-slot bus for mixers, with one admitted physical channel count.
use super::{PlaybackProfile, PreparedControls, channel_post::ChannelPost};
use crate::dsp::effects::{DspDiagnostics, LimiterStats, Profile};
/// Shared post-mix filters, volume and linked protection; unused bus slots remain silent.
pub struct FramePostProcessor(ChannelPost);
impl FramePostProcessor {
    /// Construct a stereo processor on the wider bus, preserving legacy filter semantics.
    pub fn new(rate: u32, profile: Profile, volume: f64) -> Result<Self, String> {
        Self::with_channels(rate, 2, profile, volume)
    }
    /// Admit the physical speaker count before processing any source.
    pub fn with_channels(
        rate: u32,
        channels: usize,
        profile: Profile,
        volume: f64,
    ) -> Result<Self, String> {
        ChannelPost::new(rate, channels, profile, volume).map(Self)
    }
    /// Compatibility selection for a stereo sink.
    pub fn for_profile(
        rate: u32,
        profile: &PlaybackProfile,
        volume: f64,
    ) -> Result<Option<Self>, String> {
        Self::for_channels(rate, 2, profile, volume)
    }
    /// Prepare an interactive DSP output even when its initial legacy filters are neutral.
    ///
    /// Construct this before the first device frame. Final volume/quantization ownership
    /// must stay fixed while older PCM remains queued; enabling the first EQ later then
    /// only transitions filters. Without-effects/integer/DoP routes must not opt in.
    pub fn for_live_profile(
        rate: u32,
        channels: usize,
        profile: &PlaybackProfile,
        volume: f64,
    ) -> Result<Self, String> {
        profile.validate()?;
        Self::with_channels(rate, channels, profile.effects.clone(), volume)
    }
    /// Select one shared protector for the admitted physical speaker bus.
    pub fn for_channels(
        rate: u32,
        channels: usize,
        profile: &PlaybackProfile,
        volume: f64,
    ) -> Result<Option<Self>, String> {
        profile.validate()?;
        if profile.requires_post() {
            Self::with_channels(rate, channels, profile.effects.clone(), volume).map(Some)
        } else {
            Ok(None)
        }
    }
    /// Apply volume once before final protection, outside the callback.
    /// Invalid active-channel PCM/volume leaves state unchanged. Discard after a DSP processing failure.
    pub fn push(&mut self, frame: [f64; 8], volume: f64) -> Result<(), String> {
        self.0.push(&frame[..self.0.channels()], volume)
    }
    /// Retrieve one complete bus frame; unused channels are zero.
    pub fn pop(&mut self) -> Option<[f64; 8]> {
        self.0.pop()
    }
    /// Ready output frames.
    pub fn buffered(&self) -> usize {
        self.0.buffered()
    }
    /// Drain one causal tail; not source/listening time.
    pub fn finish(&mut self) -> Result<usize, String> {
        self.0.finish()
    }
    /// Captured filter reference.
    pub fn profile(&self) -> &Profile {
        self.0.profile()
    }
    /// Current admitted filter target.
    pub fn active_profile(&self) -> &Profile {
        self.0.active_profile()
    }
    /// Prepare the shared filter transition.
    pub fn transition_to(&mut self, profile: Profile) -> Result<(), String> {
        self.0.transition_to(profile)
    }
    /// Whether finalization has started.
    pub fn is_finished(&self) -> bool {
        self.0.finished()
    }
    /// Upstream gain evidence, never applied a second time.
    pub fn observe_source_controls(
        &mut self,
        controls: Option<PreparedControls>,
    ) -> Result<(), String> {
        self.0.observe_source_controls(controls)
    }
    /// Shared generated-PCM observations; RMS/peak arrays describe the front pair.
    pub fn diagnostics(&self) -> DspDiagnostics {
        self.0.diagnostics()
    }
    /// One common true-peak envelope across the complete output bus.
    pub fn stats(&self) -> Option<LimiterStats> {
        self.0.stats()
    }
    /// Sample guard interventions on the whole bus.
    pub fn guarded_samples(&self) -> u64 {
        self.0.guarded_samples()
    }
}
#[cfg(test)]
#[path = "frame_post_tests.rs"]
mod tests;
