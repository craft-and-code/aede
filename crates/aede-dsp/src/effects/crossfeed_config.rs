//! Portable crossfeed controls, independent of UI, profile JSON and device ownership.
use super::Error;
pub const DELAY_US_LIMITS: [f64; 2] = [0., 2000.];
pub const SLOPES_DB_OCT: [u8; 3] = [6, 12, 24];
pub const CUTOFF_HZ_LIMITS: [f64; 2] = [300., 2000.];
pub const FEED_DB_LIMITS: [f64; 2] = [3., 15.];
pub const DIRECT_DB_LIMITS: [f64; 2] = [0.5, 3.];
/// Positive attenuation of the opposite channel relative to the direct channel at DC.
/// `None` links the direct shelf to feed attenuation; DC mono compensation is always applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossfeedConfig {
    /// Additional opposite-ear delay in microseconds (0..=2000), with fractional-sample interpolation.
    pub delay_us: f32,
    /// Head-shadow low-pass slope: legacy 6 dB, Butterworth 12 or 24 dB/octave.
    pub slope_db_oct: u8,
    pub cutoff_hz: f32,
    pub feed_db: f32,
    pub direct_db: Option<f32>,
}
impl Default for CrossfeedConfig {
    fn default() -> Self {
        Self {
            delay_us: 0.,
            slope_db_oct: 6,
            cutoff_hz: 700.,
            feed_db: 4.5,
            direct_db: None,
        }
    }
}
impl CrossfeedConfig {
    pub fn validate(&self) -> Result<(), Error> {
        for (value, bounds) in [
            (self.cutoff_hz, CUTOFF_HZ_LIMITS),
            (self.delay_us, DELAY_US_LIMITS),
            (self.feed_db, FEED_DB_LIMITS),
        ] {
            if !value.is_finite() || !(bounds[0]..=bounds[1]).contains(&f64::from(value)) {
                return Err(Error::InvalidProfile);
            }
        }
        if !SLOPES_DB_OCT.contains(&self.slope_db_oct) {
            return Err(Error::InvalidProfile);
        }
        if self.direct_db.is_some_and(|v| {
            !v.is_finite() || !(DIRECT_DB_LIMITS[0]..=DIRECT_DB_LIMITS[1]).contains(&f64::from(v))
        }) {
            return Err(Error::InvalidProfile);
        }
        Ok(())
    }
    /// Linked compensation varies smoothly between the published reference settings.
    pub fn direct_attenuation_db(&self) -> f64 {
        self.direct_db
            .map_or(3. - f64::from(self.feed_db) / 6., f64::from)
    }
    pub(super) fn parameters(&self) -> (f64, f64, f64) {
        let direct = self.direct_attenuation_db();
        let low = 10_f64.powf((-f64::from(self.feed_db) - direct) / 20.);
        let high = 1. - 10_f64.powf(-direct / 20.);
        (low, high, 1. / (1. - high + low))
    }
    pub fn high_cutoff_hz(&self) -> f64 {
        let (_, high, _) = self.parameters();
        f64::from(self.cutoff_hz)
            * 2_f64.powf(
                (-f64::from(self.feed_db) - self.direct_attenuation_db() - 20. * high.log10())
                    / 12.,
            )
    }
    pub fn validate_rate(&self, rate: u32, strength: f32) -> Result<(), Error> {
        self.validate()?;
        if !(8000..=384000).contains(&rate)
            || !strength.is_finite()
            || !(0. ..=1.).contains(&strength)
            || (strength != 0.
                && self.high_cutoff_hz().max(f64::from(self.cutoff_hz)) >= f64::from(rate) * 0.499)
        {
            return Err(Error::InvalidProfile);
        }
        Ok(())
    }
    /// Conservative L-infinity bound of the actual dry/wet model.
    pub fn peak_bound(&self, rate: u32, strength: f32) -> Result<f64, Error> {
        self.validate_rate(rate, strength)?;
        let feed_bound = super::crossfeed_filter::bound(rate, self.cutoff_hz, self.slope_db_oct)?;
        let (low, high, n) = self.parameters();
        Ok(
            (1. - f64::from(strength) + f64::from(strength) * n * (1. + high + low * feed_bound))
                .max(1.),
        )
    }
    pub(super) fn bound(&self, strength: f32) -> f64 {
        let (low, high, n) = self.parameters();
        (1. - f64::from(strength) + f64::from(strength) * n * (1. + high + low)).max(1.)
    }
    /// Stable product presets; larger opposite-channel attenuation means lighter crossfeed.
    pub const PRESETS: [(&'static str, Self); 3] = [
        (
            "light",
            Self {
                delay_us: 0.,
                slope_db_oct: 6,
                cutoff_hz: 650.,
                feed_db: 9.5,
                direct_db: None,
            },
        ),
        (
            "reference",
            Self {
                delay_us: 0.,
                slope_db_oct: 6,
                cutoff_hz: 700.,
                feed_db: 4.5,
                direct_db: None,
            },
        ),
        (
            "strong",
            Self {
                delay_us: 0.,
                slope_db_oct: 6,
                cutoff_hz: 700.,
                feed_db: 3.,
                direct_db: None,
            },
        ),
    ];
}
