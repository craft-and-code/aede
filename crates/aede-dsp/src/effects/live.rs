//! Frame-aligned prepared filter crossfades, with one final protector after the blend.
use super::{DspDiagnostics, Error, Limiter, LimiterStats, Pipeline, Profile, diagnostics::Meter};
use std::collections::VecDeque;
const HISTORY: usize = 131_072;
struct Branch {
    filters: Pipeline,
    gain: f64,
    skip: u64,
    ready: VecDeque<[f64; 2]>,
    scratch: Vec<[f64; 2]>,
}
impl Branch {
    fn new(rate: u32, profile: &Profile, gain: f64) -> Result<Self, Error> {
        Ok(Self {
            filters: Pipeline::filters(rate, profile)?,
            gain,
            skip: 0,
            ready: VecDeque::new(),
            scratch: Vec::new(),
        })
    }
    fn retain(skip: &mut u64, ready: &mut VecDeque<[f64; 2]>, frames: &[[f64; 2]]) {
        let count = (*skip).min(frames.len() as u64) as usize;
        *skip -= count as u64;
        ready.extend(&frames[count..]);
    }
    fn push(&mut self, frames: &[[f64; 2]]) -> Result<(), Error> {
        self.scratch.clear();
        self.scratch
            .extend(frames.iter().map(|f| f.map(|v| v * self.gain)));
        let (skipped, output) = self.filters.push_skipping(&self.scratch, self.skip)?;
        self.skip -= skipped as u64;
        Self::retain(&mut self.skip, &mut self.ready, output);
        Ok(())
    }
    fn finish(&mut self) -> Result<(), Error> {
        let output = self.filters.finish()?;
        Self::retain(&mut self.skip, &mut self.ready, output);
        Ok(())
    }
}
struct Fade {
    next: Branch,
    position: usize,
    length: usize,
}
/// Continuous source-frame-preserving EQ/FIR/crossfeed transitions outside callbacks.
/// The source-preparation reference and limiter configuration remain fixed until reopen.
pub struct LivePipeline {
    rate: u32,
    reference_bound: f64,
    ceiling: Option<f64>,
    requested: Profile,
    current: Branch,
    fade: Option<Fade>,
    queued: Option<Profile>,
    limiter: Option<Limiter>,
    history: VecDeque<[f64; 2]>,
    input: Meter,
    output_meter: Meter,
    inputs: u64,
    emitted: u64,
    guarded: u64,
    raw: bool,
    output: Vec<[f64; 2]>,
    mixed: Vec<[f64; 2]>,
    finished: bool,
}
impl LivePipeline {
    /// Prepare once; no device or original-bit route is involved.
    pub fn new(rate: u32, profile: &Profile) -> Result<Self, Error> {
        Ok(Self {
            rate,
            reference_bound: profile.playback_filter_bound(rate)?,
            ceiling: profile.ceiling_db,
            requested: profile.clone(),
            current: Branch::new(rate, profile, 1.)?,
            fade: None,
            queued: None,
            limiter: profile
                .ceiling_db
                .map(|db| Limiter::new(rate, db))
                .transpose()?,
            history: VecDeque::new(),
            input: Meter::new(rate),
            output_meter: Meter::new(rate),
            inputs: 0,
            emitted: 0,
            guarded: 0,
            raw: false,
            output: Vec::new(),
            mixed: Vec::new(),
            finished: false,
        })
    }
    /// Filters/transitions without protection, exclusively for a shared downstream protector.
    pub fn filters(rate: u32, profile: &Profile) -> Result<Self, Error> {
        let mut pipeline = Self::new(rate, profile)?;
        pipeline.limiter = None;
        pipeline.raw = true;
        Ok(pipeline)
    }
    /// Latest admitted target, including a coalesced request behind an active fade.
    pub fn requested_profile(&self) -> &Profile {
        &self.requested
    }
    /// Validate a filter-only update without allocating or mutating a running branch.
    pub fn validate_update(&self, profile: &Profile) -> Result<(), Error> {
        if self.finished || profile.ceiling_db != self.ceiling {
            return Err(Error::InvalidProfile);
        }
        profile.playback_filter_bound(self.rate)?;
        Ok(())
    }
    /// Prepare a replacement and warm bounded past input; never interpolate IIR coefficients.
    /// Requests arriving during a fade coalesce to the latest validated target.
    pub fn transition_to(&mut self, profile: Profile) -> Result<(), Error> {
        self.validate_update(&profile)?;
        if profile == self.requested {
            return Ok(());
        }
        if self.fade.is_some() {
            self.requested = profile.clone();
            self.queued = Some(profile);
            return Ok(());
        }
        self.begin(profile)?;
        // A request made at the exact end of a fade supersedes an unstarted target.
        self.queued = None;
        Ok(())
    }
    fn begin(&mut self, profile: Profile) -> Result<(), Error> {
        let gain = (self.reference_bound / profile.playback_filter_bound(self.rate)?).min(1.);
        let mut next = Branch::new(self.rate, &profile, gain)?;
        let base = self.inputs.saturating_sub(self.history.len() as u64);
        next.skip = self.emitted.checked_sub(base).ok_or(Error::InvalidPcm)?;
        next.push(self.history.make_contiguous())?;
        self.fade = Some(Fade {
            next,
            position: 0,
            length: (self.rate as usize / 50).max(2),
        });
        self.requested = profile;
        Ok(())
    }
    fn collect(&mut self, ending: bool) {
        loop {
            if let Some(fade) = &mut self.fade {
                if (!ending && (self.current.ready.is_empty() || fade.next.ready.is_empty()))
                    || (self.current.ready.is_empty() && fade.next.ready.is_empty())
                {
                    break;
                }
                let old = self.current.ready.pop_front().unwrap_or([0.; 2]);
                let new = fade.next.ready.pop_front().unwrap_or([0.; 2]);
                let t = fade.position as f64 / (fade.length - 1) as f64;
                self.mixed
                    .push(std::array::from_fn(|i| old[i] * (1. - t) + new[i] * t));
                self.emitted += 1;
                fade.position += 1;
                if fade.position == fade.length
                    && let Some(fade) = self.fade.take()
                {
                    self.current = fade.next;
                }
            } else {
                self.emitted += self.current.ready.len() as u64;
                self.mixed.extend(self.current.ready.drain(..));
                break;
            }
        }
    }
    fn protect(&mut self) -> Result<&[[f64; 2]], Error> {
        self.output.clear();
        if let Some(limiter) = &mut self.limiter {
            self.output.extend_from_slice(limiter.push(&self.mixed)?);
        } else {
            self.output.extend_from_slice(&self.mixed);
            for value in self.output.iter_mut().flatten() {
                if !self.raw && value.abs() > 1. {
                    self.guarded = self.guarded.saturating_add(1);
                    *value = value.clamp(-1., 1.);
                }
            }
        }
        self.output_meter.push(&self.output);
        Ok(&self.output)
    }
    /// Feed complete source-aligned stereo frames. Output may wait for a filter quantum.
    pub fn push(&mut self, frames: &[[f64; 2]]) -> Result<&[[f64; 2]], Error> {
        if self.finished {
            return Err(Error::Finished);
        }
        if frames.is_empty() {
            self.output.clear();
            return Ok(&self.output);
        }
        super::validate(frames)?;
        // A coalesced target must start at the same input frame regardless of
        // caller batching. Use the existing single-frame path only until it is
        // admitted; steady processing and the next fade can remain batched.
        if frames.len() > 1 && self.queued.is_some() {
            let mut output = std::mem::take(&mut self.output);
            output.clear();
            let mut remaining = frames;
            while self.queued.is_some() && !remaining.is_empty() {
                let (frame, rest) = remaining.split_at(1);
                output.extend_from_slice(self.push(frame)?);
                remaining = rest;
            }
            if !remaining.is_empty() {
                output.extend_from_slice(self.push(remaining)?);
            }
            self.output = output;
            return Ok(&self.output);
        }
        if self.fade.is_none()
            && let Some(profile) = self.queued.take()
        {
            self.begin(profile)?;
        }
        self.input.push(frames);
        self.inputs = self
            .inputs
            .checked_add(frames.len() as u64)
            .ok_or(Error::InvalidPcm)?;
        self.current.push(frames)?;
        if let Some(fade) = &mut self.fade {
            fade.next.push(frames)?;
        }
        // Callers use bounded blocks; retain only the latest admitted FIR history.
        for frame in frames {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(*frame);
        }
        self.mixed.clear();
        self.collect(false);
        self.protect()
    }
    /// Drain programme and causal filter tails once, without inserting programme silence.
    pub fn finish(&mut self) -> Result<&[[f64; 2]], Error> {
        self.output.clear();
        if self.finished {
            return Ok(&self.output);
        }
        self.finished = true;
        self.current.finish()?;
        if let Some(fade) = &mut self.fade {
            fade.next.finish()?;
        }
        self.mixed.clear();
        self.collect(true);
        // An update accepted during the fade still owns any future causal tail.
        // Warm it against original input and skip already emitted frames, including
        // the retired branch's tail; do not replay programme or invent source input.
        if let Some(profile) = self.queued.take() {
            self.begin(profile)?;
            if let Some(fade) = &mut self.fade {
                fade.next.finish()?;
            }
            self.collect(true);
        }
        self.protect()?;
        if let Some(limiter) = &mut self.limiter {
            let tail = limiter.finish()?;
            self.output_meter.push(tail);
            self.output.extend_from_slice(tail);
        }
        Ok(&self.output)
    }
    /// Shared protector statistics from the actual blended output only.
    pub fn stats(&self) -> Option<LimiterStats> {
        self.limiter.as_ref().map(|l| l.stats())
    }
    pub fn guarded_samples(&self) -> u64 {
        self.guarded
    }
    pub fn diagnostics(&self) -> DspDiagnostics {
        let mut d = self.current.filters.diagnostics();
        (d.input_frames, d.input_rms, d.input_peak) = self.input.snapshot();
        (d.output_frames, d.output_rms, d.output_peak) = self.output_meter.snapshot();
        d.filter_transition_frames = self.fade.as_ref().map_or(0, |f| f.length - f.position);
        d.live_filter_headroom_db = 20.
            * self
                .fade
                .as_ref()
                .map_or(self.current.gain, |f| f.next.gain)
                .log10();
        d.limiter = self.stats();
        d.guarded_samples = self.guarded;
        d.limiter_latency_frames = self.limiter.as_ref().map_or(0, |l| l.latency_frames());
        if let Some(fade) = &self.fade {
            d.convolution_quantum_frames = d
                .convolution_quantum_frames
                .max(fade.next.filters.diagnostics().convolution_quantum_frames);
            d.convolution_tail_frames = d
                .convolution_tail_frames
                .max(fade.next.filters.diagnostics().convolution_tail_frames);
            d.crossfeed_tail_frames = d
                .crossfeed_tail_frames
                .max(fade.next.filters.diagnostics().crossfeed_tail_frames);
        }
        d
    }
}
#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
