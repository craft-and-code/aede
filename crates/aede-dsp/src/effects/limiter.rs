//! Channel-linked lookahead with precomputed attack patches and continuous release.
//! An independent output detector verifies the requested measured ceiling.
use super::peak::{HISTORY, peak_db};
use super::{Error, LinkedTruePeak, validate};
use std::collections::VecDeque;
/// Additional detection/verification reserve below the requested ceiling.
pub const RESERVE_DB: f64 = 0.5;
/// Per-stream observed output diagnostics, before integer quantization.
#[derive(Clone, Copy, Debug)]
pub struct LimiterStats {
    pub reduction_db: f64,
    pub maximum_reduction_db: f64,
    pub input_peak_dbtp: f64,
    pub output_peak_dbtp: f64,
}
impl Default for LimiterStats {
    fn default() -> Self {
        Self {
            reduction_db: 0.,
            maximum_reduction_db: 0.,
            input_peak_dbtp: f64::NEG_INFINITY,
            output_peak_dbtp: f64::NEG_INFINITY,
        }
    }
}
/// Bounded lookahead; no programme-length storage or allocations per frame.
pub type Limiter = LinkedLimiter<2>;
/// One gain envelope linked across all channels; unused padded channels remain silent.
pub struct LinkedLimiter<const N: usize> {
    detector: LinkedTruePeak<N>,
    verification: LinkedTruePeak<N>,
    delay: VecDeque<[f64; N]>,
    // Attack patches revisit gains many times. Keep them contiguous rather
    // than traversing a full multichannel PCM frame for each scalar update.
    gains: VecDeque<f64>,
    attack_phases: Vec<f64>,
    latency: usize,
    ceiling: f64,
    working: f64,
    release: f64,
    gain: f64,
    previous_target: f64,
    output: Vec<[f64; N]>,
    finished: bool,
    last_output_gain: Option<f64>,
    minimum_output_gain: f64,
    input_peak: f64,
    output_peak: f64,
}
impl<const N: usize> LinkedLimiter<N> {
    /// Five milliseconds of attack preview, 100 ms release and 0.5 dB internal verification reserve.
    pub fn new(rate: u32, ceiling_db: f64) -> Result<Self, Error> {
        if !(1..=8).contains(&N)
            || !(8000..=384000).contains(&rate)
            || !ceiling_db.is_finite()
            || !(-24. ..=-0.1).contains(&ceiling_db)
        {
            return Err(Error::InvalidProfile);
        }
        let lookahead = (rate as usize / 200).max(1);
        let latency = lookahead + HISTORY;
        Ok(Self {
            detector: LinkedTruePeak::<N>::new(),
            verification: LinkedTruePeak::<N>::new(),
            delay: VecDeque::with_capacity(latency + 1),
            gains: VecDeque::with_capacity(latency + 1),
            // These divisions depend only on the captured clock, not the
            // current target. Retain their exact f64 results across attacks.
            attack_phases: (0..lookahead)
                .map(|age| age as f64 / lookahead as f64)
                .collect(),
            latency,
            ceiling: 10_f64.powf(ceiling_db / 20.),
            working: 10_f64.powf((ceiling_db - RESERVE_DB) / 20.),
            release: (-1. / (0.1 * f64::from(rate))).exp(),
            gain: 1.,
            previous_target: 1.,
            output: Vec::new(),
            finished: false,
            last_output_gain: None,
            minimum_output_gain: 1.,
            input_peak: 0.,
            output_peak: 0.,
        })
    }
    pub fn latency_frames(&self) -> usize {
        self.latency
    }
    pub fn stats(&self) -> LimiterStats {
        // Gain and its minimum suffice for dB readings. Device paths may push one frame at a time.
        let reduction = |gain: f64| -peak_db(gain);
        LimiterStats {
            reduction_db: self.last_output_gain.map_or(0., reduction),
            maximum_reduction_db: 0_f64.max(reduction(self.minimum_output_gain)),
            input_peak_dbtp: peak_db(self.input_peak),
            output_peak_dbtp: peak_db(self.output_peak),
        }
    }
    pub fn push(&mut self, samples: &[[f64; N]]) -> Result<&[[f64; N]], Error> {
        if self.finished {
            return Err(Error::Finished);
        }
        validate(samples)?;
        self.output.clear();
        for frame in samples {
            self.frame(*frame)?;
        }
        self.update_stats();
        Ok(&self.output)
    }
    pub fn finish(&mut self) -> Result<&[[f64; N]], Error> {
        self.output.clear();
        if self.finished {
            return Ok(&self.output);
        }
        self.finished = true;
        for _ in 0..self.latency {
            self.frame([0.; N])?;
        }
        self.delay.clear();
        self.gains.clear();
        self.verification.finish()?;
        self.check()?;
        self.update_stats();
        Ok(&self.output)
    }
    fn frame(&mut self, frame: [f64; N]) -> Result<(), Error> {
        let peak = self.detector.push_validated(frame);
        let target = if peak > self.working {
            self.working / peak
        } else {
            1.
        };
        self.gain = (1. - (1. - self.gain) * self.release).min(target);
        self.delay.push_back(frame);
        self.gains.push_back(self.gain);
        // A resolved interpolant spans HISTORY source frames. Hold its gain
        // over that support, and ramp older yet-unemitted frames toward it.
        if target < 1. {
            self.patch_gains(target);
        }
        self.previous_target = target;
        if self.delay.len() > self.latency {
            let frame = self.delay.pop_front().ok_or(Error::InvalidPcm)?;
            let gain = self.gains.pop_front().ok_or(Error::InvalidPcm)?;
            let processed = frame.map(|v| v * gain);
            // The input was admitted above and a limiter gain is finite and at most one.
            self.verification.push_validated(processed);
            self.check()?;
            self.last_output_gain = Some(gain);
            self.minimum_output_gain = self.minimum_output_gain.min(gain);
            self.output.push(processed);
        }
        Ok(())
    }
    fn patch_gains(&mut self, target: f64) {
        let mut held = HISTORY;
        let mut phases = if target < self.previous_target {
            self.attack_phases.as_slice()
        } else {
            &[]
        };
        // Visit the wrapped queue in age order while giving the compiler contiguous loops.
        let (older, newer) = self.gains.as_mut_slices();
        for slice in [newer, older] {
            let count = held.min(slice.len());
            let (ramp, recent) = slice.split_at_mut(slice.len() - count);
            held -= count;
            for value in recent {
                *value = value.min(target);
            }
            let count = ramp.len().min(phases.len());
            let (applicable, pending) = phases.split_at(count);
            for (value, &phase) in ramp.iter_mut().rev().take(count).zip(applicable) {
                *value = value.min(target + (1. - target) * phase);
            }
            phases = pending;
        }
    }
    fn check(&self) -> Result<(), Error> {
        if self.verification.peak() > self.ceiling * (1. + 1e-6) {
            Err(Error::CeilingExceeded)
        } else {
            Ok(())
        }
    }
    fn update_stats(&mut self) {
        // Publish the linear peaks at the same successful block boundary.
        self.input_peak = self.detector.peak();
        self.output_peak = self.verification.peak();
    }
}
#[cfg(test)]
#[path = "limiter_equivalence_tests.rs"]
mod equivalence_tests;
#[cfg(test)]
#[path = "limiter_tests.rs"]
mod tests;
