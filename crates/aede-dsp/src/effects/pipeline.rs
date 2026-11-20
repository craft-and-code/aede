//! One captured post-mix profile; its buffers and histories persist across natural joins.
use super::{Convolver, Crossfeed, CrossfeedConfig, Error, Impulse, Limiter, LimiterStats};
use crate::equalizer::{EqualizerProfile, ParametricEqualizer};
use std::sync::Arc;
/// Machine-local optional PCM effects, disabled by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub ceiling_db: Option<f32>,
    pub crossfeed: f32,
    pub crossfeed_config: CrossfeedConfig,
    pub impulse: Option<Arc<Impulse>>,
    pub equalizer: EqualizerProfile,
    /// Fixed response-based stereo level matching; retained separately from source normalization.
    pub equalizer_compensation: bool,
}
impl Profile {
    /// Include the final protector’s explicit verification reserve in the fixed gain.
    pub fn preventive_ceiling_db(&self) -> f32 {
        self.ceiling_db.map_or(0., |db| db - super::RESERVE_DB)
    }
    pub fn active(&self) -> bool {
        self.ceiling_db.is_some()
            || self.crossfeed != 0.
            || self.impulse.is_some()
            || self.equalizer.active()
    }
    /// Stereo-linked fixed pink-response estimate, bounded to +/-12 dB; not programme loudness.
    pub fn equalizer_compensation_db(&self, rate: u32) -> Result<f32, Error> {
        super::eq_level::gain_db(&self.equalizer, rate, self.equalizer_compensation)
    }
    pub fn filter_bound(&self, rate: u32) -> Result<f64, Error> {
        let equalizer = self.equalizer_peak_bound(rate)?;
        Ok((self.resource_bound(rate)?
            * equalizer
            * 10_f64.powf(f64::from(self.equalizer_compensation_db(rate)?) / 20.))
        .max(1.))
    }
    /// Fixed reserve for a playback stage with a final limiter or sample guard.
    ///
    /// Use conservative FIR/crossfeed bounds. Ordinary EQ uses the available signal
    /// headroom; the final protector sees actual filtered peaks. Stacked extreme
    /// filters still reserve numeric range before the biquad output reaches f32 PCM.
    pub fn playback_filter_bound(&self, rate: u32) -> Result<f64, Error> {
        const MAX_UNSCALED_EQ_GAIN: f64 = 1e6;
        let equalizer = self.equalizer_peak_bound(rate)?;
        let compensation = 10_f64.powf(f64::from(self.equalizer_compensation_db(rate)?) / 20.);
        // Also bound the intermediate EQ output before level compensation is applied.
        let numeric_reserve = (equalizer * compensation.max(1.) / MAX_UNSCALED_EQ_GAIN).max(1.);
        Ok(self.resource_bound(rate)?.max(1.) * numeric_reserve)
    }
    fn equalizer_peak_bound(&self, rate: u32) -> Result<f64, Error> {
        self.equalizer
            .peak_bound(rate)
            .map_err(|_| Error::InvalidProfile)
    }
    fn resource_bound(&self, rate: u32) -> Result<f64, Error> {
        Ok(self
            .impulse
            .as_ref()
            .map(|p| p.peak_bound_at_rate(rate))
            .transpose()?
            .unwrap_or(1.)
            * self.crossfeed_config.peak_bound(rate, self.crossfeed)?)
    }
}
/// Captured stereo processor outside device callbacks; finish drains all FIR and lookahead once.
pub struct Pipeline {
    convolver: Option<Convolver>,
    equalizer: ParametricEqualizer,
    eq_gain: f32,
    crossfeed_tail: usize,
    equalized: Vec<[f32; 2]>,
    crossfeed: Crossfeed,
    limiter: Option<Limiter>,
    output: Vec<[f32; 2]>,
    finished: bool,
    raw_filters: bool,
    tail: usize,
    guarded: u64,
    rate: u32,
    input_meter: super::diagnostics::Meter,
    output_meter: super::diagnostics::Meter,
}
impl Pipeline {
    pub fn new(rate: u32, profile: &Profile) -> Result<Self, Error> {
        let impulse = profile
            .impulse
            .as_ref()
            .map(|p| p.at_rate(rate))
            .transpose()?;
        let tail = impulse.as_ref().map_or(0, |p| p.frames() - 1);
        let crossfeed = Crossfeed::with_config(rate, profile.crossfeed, profile.crossfeed_config)?;
        let crossfeed_tail = crossfeed.tail_frames();
        Ok(Self {
            equalizer: ParametricEqualizer::new(rate, 2, &profile.equalizer)
                .map_err(|_| Error::InvalidProfile)?,
            eq_gain: 10_f32.powf(profile.equalizer_compensation_db(rate)? / 20.),
            crossfeed_tail,
            equalized: Vec::new(),
            convolver: impulse.map(Convolver::new),
            crossfeed,
            limiter: profile
                .ceiling_db
                .map(|v| Limiter::new(rate, v))
                .transpose()?,
            output: Vec::new(),
            finished: false,
            raw_filters: false,
            tail,
            guarded: 0,
            rate,
            input_meter: super::diagnostics::Meter::new(rate),
            output_meter: super::diagnostics::Meter::new(rate),
        })
    }
    pub(crate) fn filters(rate: u32, profile: &Profile) -> Result<Self, Error> {
        let mut filters = profile.clone();
        filters.ceiling_db = None;
        let mut pipeline = Self::new(rate, &filters)?;
        pipeline.raw_filters = true;
        Ok(pipeline)
    }
    /// Observations of generated PCM; these can lead device consumption by the queue depth.
    pub fn diagnostics(&self) -> super::DspDiagnostics {
        let (input_frames, input_rms, input_peak) = self.input_meter.snapshot();
        let (output_frames, output_rms, output_peak) = self.output_meter.snapshot();
        super::DspDiagnostics {
            sample_rate: self.rate,
            output_channels: 2,
            input_frames,
            output_frames,
            input_rms,
            input_peak,
            output_rms,
            output_peak,
            limiter: self.stats(),
            guarded_samples: self.guarded,
            limiter_latency_frames: self.limiter.as_ref().map_or(0, |l| l.latency_frames()),
            convolution_quantum_frames: if self.convolver.is_some() {
                super::convolution::BLOCK
            } else {
                1
            },
            convolution_tail_frames: self.tail,
            crossfeed_tail_frames: self.crossfeed_tail,
            equalizer_compensation_db: 20. * self.eq_gain.log10(),
            ..Default::default()
        }
    }
    pub fn tail_frames(&self) -> usize {
        self.tail + self.crossfeed_tail
    }
    pub fn guarded_samples(&self) -> u64 {
        self.guarded
    }
    pub fn stats(&self) -> Option<LimiterStats> {
        self.limiter.as_ref().map(|l| l.stats())
    }
    pub fn push(&mut self, samples: &[[f32; 2]]) -> Result<&[[f32; 2]], Error> {
        self.push_skipping(samples, 0).map(|(_, frames)| frames)
    }
    /// Warm a replacement branch. A stateful stage after the FIR needs its historical output.
    pub(super) fn push_skipping(
        &mut self,
        samples: &[[f32; 2]],
        discard: u64,
    ) -> Result<(usize, &[[f32; 2]]), Error> {
        if self.finished {
            return Err(Error::Finished);
        }
        super::validate(samples)?;
        self.input_meter.push(samples);
        self.output.clear();
        let samples = if self.equalizer.active() {
            self.equalized.clear();
            self.equalized.extend_from_slice(samples);
            self.equalizer
                .process_interleaved(self.equalized.as_flattened_mut())
                .map_err(|_| Error::InvalidPcm)?;
            for value in self.equalized.iter_mut().flatten() {
                *value *= self.eq_gain;
            }
            &self.equalized
        } else {
            samples
        };
        let mut skipped = 0;
        if let Some(c) = &mut self.convolver {
            if discard > 0 && self.raw_filters && self.crossfeed.bypassed() {
                skipped = c.prime_discarded(samples, discard)?;
            }
            self.output.extend_from_slice(c.push(&samples[skipped..])?);
        } else {
            self.output.extend_from_slice(samples);
        }
        self.post()?;
        self.output_meter.push(&self.output);
        Ok((skipped, &self.output))
    }
    pub fn finish(&mut self) -> Result<&[[f32; 2]], Error> {
        self.output.clear();
        if self.finished {
            return Ok(&self.output);
        }
        self.finished = true;
        if let Some(c) = &mut self.convolver {
            self.output.extend_from_slice(c.finish()?);
        }
        if self.input_meter.snapshot().0 > 0 {
            self.output
                .resize(self.output.len() + self.crossfeed_tail, [0.; 2]);
        }
        self.post()?;
        if let Some(l) = &mut self.limiter {
            self.output.extend_from_slice(l.finish()?);
        }
        self.output_meter.push(&self.output);
        Ok(&self.output)
    }
    fn post(&mut self) -> Result<(), Error> {
        self.crossfeed.process(&mut self.output)?;
        if let Some(l) = &mut self.limiter {
            let processed = l.push(&self.output)?;
            self.output.clear();
            self.output.extend_from_slice(processed);
        } else if !self.raw_filters {
            for value in self.output.iter_mut().flatten() {
                if value.abs() > 1. {
                    self.guarded = self.guarded.saturating_add(1);
                    *value = value.clamp(-1., 1.);
                }
            }
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod tests;
