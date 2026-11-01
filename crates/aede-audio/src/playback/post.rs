//! One post-mix processor owns volume, FIR history and protection outside the callback.
use crate::dsp::effects::{LimiterStats, LivePipeline, Profile};
use std::collections::VecDeque;
/// One shared volume/effects output stage; source attribution stays outside its lookahead.
pub struct PostProcessor {
    rate: u32,
    /// Captured filter configuration, immutable until the output is reopened.
    profile: Profile,
    pipeline: LivePipeline,
    ready: VecDeque<[f32; 2]>,
    volume: f64,
    step: f64,
    target: f64,
    remaining: usize,
    /// Whether the final causal tail was submitted.
    finished: bool,
    input: u64,
    produced: u64,
    controls: Option<super::PreparedControls>,
}
impl PostProcessor {
    /// Prepare off the callback and validate the initial volume.
    pub fn new(rate: u32, profile: Profile, volume: f32) -> Result<Self, String> {
        if !volume.is_finite() || !(0. ..=1.).contains(&volume) {
            return Err("Invalid playback volume.".into());
        }
        let pipeline = LivePipeline::new(rate, &profile).map_err(|e| e.to_string())?;
        Ok(Self {
            rate,
            profile,
            pipeline,
            ready: VecDeque::new(),
            volume: f64::from(volume),
            step: 0.,
            target: f64::from(volume),
            remaining: 0,
            finished: false,
            input: 0,
            produced: 0,
            controls: None,
        })
    }
    pub(super) fn filters(rate: u32, profile: Profile, volume: f32) -> Result<Self, String> {
        let mut post = Self::new(rate, profile.clone(), volume)?;
        post.pipeline = LivePipeline::filters(rate, &profile).map_err(|e| e.to_string())?;
        Ok(post)
    }
    /// Select the complete shared final stage, including a modern neutral profile.
    pub fn for_profile(
        rate: u32,
        profile: &super::PlaybackProfile,
        volume: f32,
    ) -> Result<Option<Self>, String> {
        profile.validate()?;
        if profile.requires_post() {
            Self::new(rate, profile.effects.clone(), volume).map(Some)
        } else {
            Ok(None)
        }
    }
    /// Captured output configuration, without permitting mutation of a running pipeline.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }
    /// Admitted filter target; source headroom still uses the captured reference profile.
    pub fn active_profile(&self) -> &Profile {
        self.pipeline.requested_profile()
    }
    /// Prepare and crossfade filters on the worker, retaining one common final limiter.
    pub fn transition_to(&mut self, profile: Profile) -> Result<(), String> {
        self.pipeline
            .transition_to(profile)
            .map_err(|e| e.to_string())
    }
    /// Whether finalization has already drained the one causal tail.
    pub fn is_finished(&self) -> bool {
        self.finished
    }
    /// Apply a smoothed local volume once before the final filters/protection.
    pub fn push(&mut self, frame: [f32; 2], volume: f32) -> Result<(), String> {
        if self.finished {
            return Err("Playback output is already finalized.".into());
        }
        validate_input(&frame, volume)?;
        let target = f64::from(volume);
        if target != self.target {
            self.target = target;
            self.remaining = (self.rate as usize / 200).max(1);
            self.step = (target - self.volume) / self.remaining as f64;
        }
        if self.remaining > 0 {
            self.volume += self.step;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.volume = self.target;
            }
        }
        let frame = frame.map(|v| (f64::from(v) * self.volume) as f32);
        self.input = self
            .input
            .checked_add(1)
            .ok_or("Invalid DSP frame count.")?;
        let produced = self.pipeline.push(&[frame]).map_err(|e| e.to_string())?;
        self.produced = self
            .produced
            .checked_add(produced.len() as u64)
            .ok_or("Invalid DSP frame count.")?;
        self.ready.extend(produced);
        Ok(())
    }
    /// Take one produced device frame, retaining detector latency internally.
    pub fn pop(&mut self) -> Option<[f32; 2]> {
        self.ready.pop_front()
    }
    /// Number of ready frames waiting for the device queue.
    pub fn buffered(&self) -> usize {
        self.ready.len()
    }
    /// Count explicit final sample-guard interventions.
    pub fn guarded_samples(&self) -> u64 {
        self.pipeline.guarded_samples()
    }
    /// Snapshot the linked final protector, when enabled.
    pub fn stats(&self) -> Option<LimiterStats> {
        self.pipeline.stats()
    }
    /// Attribute controls already applied upstream; `None` marks an unattributable source mix.
    /// This changes diagnostics only and never applies gain a second time.
    pub fn observe_source_controls(
        &mut self,
        controls: Option<super::PreparedControls>,
    ) -> Result<(), String> {
        if controls.is_some_and(|c| {
            !c.gain_db.is_finite() || c.headroom.is_some_and(|h| !h.gain_db.is_finite())
        }) {
            return Err("Invalid observed source controls.".into());
        }
        self.controls = controls;
        Ok(())
    }
    /// Observed levels are post-source/post-volume input and protected output, before the device.
    pub fn diagnostics(&self) -> crate::dsp::effects::DspDiagnostics {
        let mut snapshot = self.pipeline.diagnostics();
        snapshot.volume = self.volume as f32;
        if let Some(controls) = self.controls {
            snapshot.source_gain_db = Some(controls.gain_db);
            snapshot.preventive_headroom_db = controls.headroom.map(|h| h.gain_db);
            snapshot.measured_peak = controls.headroom.is_some_and(|h| h.measured);
        }
        snapshot
    }
    /// Extend only the final visit with the causal FIR tail; latency itself adds no frames.
    pub fn finish(&mut self) -> Result<usize, String> {
        if self.finished {
            return Ok(0);
        }
        self.finished = true;
        let output = self.pipeline.finish().map_err(|e| e.to_string())?;
        self.produced = self
            .produced
            .checked_add(output.len() as u64)
            .ok_or("Invalid DSP frame count.")?;
        self.ready.extend(output);
        let tail = self
            .produced
            .checked_sub(self.input)
            .ok_or("Invalid DSP frame count.")?;
        usize::try_from(tail).map_err(|_| "Invalid DSP frame count.".into())
    }
}
// Validate the entire active frame before any pair can advance its gain or filter state.
pub(super) fn validate_input(frame: &[f32], volume: f32) -> Result<(), String> {
    if frame.iter().any(|v| !v.is_finite() || v.abs() > 1e12) {
        return Err("Invalid playback samples.".into());
    }
    if !volume.is_finite() || !(0. ..=1.).contains(&volume) {
        return Err("Invalid playback volume.".into());
    }
    Ok(())
}
#[cfg(test)]
#[path = "post_tests.rs"]
mod tests;
