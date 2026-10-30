//! One captured post-mix profile; its buffers and histories persist across natural joins.
use super::{Convolver, Crossfeed, Error, Impulse, Limiter, LimiterStats};
use crate::equalizer::{EqualizerProfile, ParametricEqualizer};
use std::sync::Arc;
/// Machine-local optional PCM effects, disabled by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub ceiling_db: Option<f32>,
    pub crossfeed: f32,
    pub impulse: Option<Arc<Impulse>>,
    pub equalizer: EqualizerProfile,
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
    pub fn filter_bound(&self, rate: u32) -> Result<f64, Error> {
        let equalizer = self
            .equalizer
            .peak_bound(rate)
            .map_err(|_| Error::InvalidProfile)?;
        Ok(self.impulse.as_ref().map_or(1., |p| p.peak_bound())
            * Crossfeed::peak_bound(self.crossfeed)
            * equalizer)
    }
}
/// Captured stereo processor outside device callbacks; finish drains all FIR and lookahead once.
pub struct Pipeline {
    convolver: Option<Convolver>,
    equalizer: ParametricEqualizer,
    equalized: Vec<[f32; 2]>,
    crossfeed: Crossfeed,
    limiter: Option<Limiter>,
    output: Vec<[f32; 2]>,
    finished: bool,
    tail: usize,
    guarded: u64,
}
impl Pipeline {
    pub fn new(rate: u32, profile: &Profile) -> Result<Self, Error> {
        let impulse = profile
            .impulse
            .as_ref()
            .map(|p| p.at_rate(rate))
            .transpose()?;
        let tail = impulse.as_ref().map_or(0, |p| p.frames() - 1);
        Ok(Self {
            equalizer: ParametricEqualizer::new(rate, 2, &profile.equalizer)
                .map_err(|_| Error::InvalidProfile)?,
            equalized: Vec::new(),
            convolver: impulse.map(Convolver::new),
            crossfeed: Crossfeed::new(rate, profile.crossfeed)?,
            limiter: profile
                .ceiling_db
                .map(|v| Limiter::new(rate, v))
                .transpose()?,
            output: Vec::new(),
            finished: false,
            tail,
            guarded: 0,
        })
    }
    pub fn tail_frames(&self) -> usize {
        self.tail
    }
    pub fn guarded_samples(&self) -> u64 {
        self.guarded
    }
    pub fn stats(&self) -> Option<LimiterStats> {
        self.limiter.as_ref().map(|l| l.stats())
    }
    pub fn push(&mut self, samples: &[[f32; 2]]) -> Result<&[[f32; 2]], Error> {
        if self.finished {
            return Err(Error::Finished);
        }
        super::validate(samples)?;
        self.output.clear();
        let samples = if self.equalizer.active() {
            self.equalized.clear();
            self.equalized.extend_from_slice(samples);
            self.equalizer
                .process_interleaved(self.equalized.as_flattened_mut())
                .map_err(|_| Error::InvalidPcm)?;
            &self.equalized
        } else {
            samples
        };
        if let Some(c) = &mut self.convolver {
            self.output.extend_from_slice(c.push(samples)?);
        } else {
            self.output.extend_from_slice(samples);
        }
        self.post()?;
        Ok(&self.output)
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
        self.post()?;
        if let Some(l) = &mut self.limiter {
            self.output.extend_from_slice(l.finish()?);
        }
        Ok(&self.output)
    }
    fn post(&mut self) -> Result<(), Error> {
        self.crossfeed.process(&mut self.output)?;
        if let Some(l) = &mut self.limiter {
            let processed = l.push(&self.output)?;
            self.output.clear();
            self.output.extend_from_slice(processed);
        } else {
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
