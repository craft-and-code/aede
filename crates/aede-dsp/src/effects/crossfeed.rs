//! Bauer-style first-order crossfeed, based on the bs2b 700 Hz / 4.5 dB equations.
//! Reference: <https://bs2b.sourceforge.net/>. Strength blends the wet response with exact dry PCM.
use super::{CrossfeedConfig, Error};
/// Stereo-linked direct shelf, selectable head shadow and explicit opposite-ear delay.
pub struct Crossfeed {
    strength: f64,
    feed_filter: super::crossfeed_filter::FeedFilter,
    feed_gain: f64,
    delay: Vec<[f64; 2]>,
    cursor: usize,
    delay_frames: usize,
    fraction: f64,
    tail: usize,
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
        let delay = f64::from(config.delay_us) * f64::from(rate) / 1_000_000.;
        let tail = if strength == 0. || (config.delay_us == 0. && config.slope_db_oct == 6) {
            0
        } else {
            delay.ceil() as usize + (rate as usize / 25)
        };
        Ok(Self {
            feed_filter: super::crossfeed_filter::FeedFilter::new(
                rate,
                config.cutoff_hz,
                config.slope_db_oct,
            )?,
            feed_gain: low,
            delay: vec![[0.; 2]; delay.floor() as usize + 2],
            cursor: 0,
            delay_frames: delay.floor() as usize,
            fraction: delay.fract(),
            tail,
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
    fn delayed_feed(&mut self) -> [f64; 2] {
        if self.delay_frames == 0 && self.fraction == 0. {
            return self.low;
        }
        self.delay[self.cursor] = self.low;
        let at = (self.cursor + self.delay.len() - self.delay_frames) % self.delay.len();
        let previous = (at + self.delay.len() - 1) % self.delay.len();
        let feed = std::array::from_fn(|ch| {
            self.delay[at][ch] * (1. - self.fraction) + self.delay[previous][ch] * self.fraction
        });
        self.cursor = (self.cursor + 1) % self.delay.len();
        feed
    }
    /// Conservative sample-domain bound used by preventive gain preparation.
    pub fn peak_bound(strength: f32) -> f64 {
        CrossfeedConfig::default().bound(strength)
    }
    /// Bounded causal flush for explicitly delayed/steeper modes; legacy mode retains its tail policy.
    pub fn tail_frames(&self) -> usize {
        self.tail
    }
    pub(super) fn bypassed(&self) -> bool {
        self.strength == 0.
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
            if let Some(filtered) = self.feed_filter.process(input.map(f64::from)) {
                self.low = filtered.map(|v| v * self.feed_gain);
            }
            let feed = self.delayed_feed();
            for ch in 0..2 {
                let wet =
                    self.normalization * (f64::from(input[ch]) - self.high[ch] + feed[1 - ch]);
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
