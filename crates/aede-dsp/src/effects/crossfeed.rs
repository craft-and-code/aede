//! Bauer-style first-order crossfeed, based on the bs2b 700 Hz / 4.5 dB equations.
//! Reference: <https://bs2b.sourceforge.net/>. Strength blends the wet response with exact dry PCM.
use super::{CrossfeedConfig, Error};
/// Stereo-linked first-order low/high shelves; phase supplies the opposite-ear delay.
pub struct Crossfeed {
    strength: f64,
    lo_pole: f64,
    hi_pole: f64,
    lo_gain: f64,
    hi_gain: f64,
    normalization: f64,
    low: [f64; 2],
    high: [f64; 2],
}
impl Crossfeed {
    /// 0 is an exact bypass; 1 uses the documented moderate reference profile.
    pub fn new(rate: u32, strength: f32) -> Result<Self, Error> {
        Self::with_config(rate, strength, CrossfeedConfig::default())
    }
    /// Prepare the captured advanced model; subsequent changes require a new processor.
    pub fn with_config(rate: u32, strength: f32, config: CrossfeedConfig) -> Result<Self, Error> {
        config.validate_rate(rate, strength)?;
        let (low, high, normalization) = config.parameters();
        let lo_pole =
            (-std::f64::consts::TAU * f64::from(config.cutoff_hz) / f64::from(rate)).exp();
        let hi_pole = (-std::f64::consts::TAU * config.high_cutoff_hz() / f64::from(rate)).exp();
        Ok(Self {
            strength: f64::from(strength),
            lo_pole,
            hi_pole,
            lo_gain: low * (1. - lo_pole),
            hi_gain: high * (1. - hi_pole),
            normalization,
            low: [0.; 2],
            high: [0.; 2],
        })
    }
    /// Conservative sample-domain bound used by preventive gain preparation.
    pub fn peak_bound(strength: f32) -> f64 {
        CrossfeedConfig::default().bound(strength)
    }
    pub fn process(&mut self, samples: &mut [[f32; 2]]) -> Result<(), Error> {
        super::validate(samples)?;
        if self.strength == 0. {
            return Ok(());
        }
        for frame in samples {
            let input = *frame;
            for (ch, &value) in input.iter().enumerate() {
                self.low[ch] = self.lo_gain * f64::from(value) + self.lo_pole * self.low[ch];
                self.high[ch] = self.hi_gain * f64::from(value) + self.hi_pole * self.high[ch];
            }
            for ch in 0..2 {
                let wet =
                    self.normalization * (f64::from(input[ch]) - self.high[ch] + self.low[1 - ch]);
                frame[ch] =
                    ((1. - self.strength) * f64::from(input[ch]) + self.strength * wet) as f32;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "crossfeed_tests.rs"]
mod tests;
