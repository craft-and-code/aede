//! Captured parametric bands shared by native PCM consumers, before final protection.
use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type};
#[path = "equalizer_response.rs"]
mod response;
/// Bounded work per channel; stored bands beyond the selected count remain retained.
pub const MAX_BANDS: usize = 32;
/// Response shape for one parametric band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterKind {
    /// Adjustable centre gain and width.
    Bell,
    /// Adjustable low-frequency plateau.
    LowShelf,
    /// Adjustable high-frequency plateau.
    HighShelf,
    /// Remove frequencies below the corner.
    HighPass,
    /// Remove frequencies above the corner.
    LowPass,
    /// Reject a narrow band without a gain control.
    Notch,
}
impl FilterKind {
    /// Stable setting name, independent of any application's serialization library.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bell => "bell",
            Self::LowShelf => "low_shelf",
            Self::HighShelf => "high_shelf",
            Self::HighPass => "high_pass",
            Self::LowPass => "low_pass",
            Self::Notch => "notch",
        }
    }
    /// Whether this shape has a gain control.
    pub fn has_gain(self) -> bool {
        matches!(self, Self::Bell | Self::LowShelf | Self::HighShelf)
    }
}
impl std::str::FromStr for FilterKind {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self, Error> {
        [
            Self::Bell,
            Self::LowShelf,
            Self::HighShelf,
            Self::HighPass,
            Self::LowPass,
            Self::Notch,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == value)
        .ok_or(Error::InvalidProfile)
    }
}
/// One explicitly bounded filter. Each output channel has independent state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Explicit per-band bypass.
    pub enabled: bool,
    /// Filter response shape.
    pub kind: FilterKind,
    /// Centre/corner frequency in Hz; active filters must also be below Nyquist.
    pub frequency_hz: f32,
    /// Gain in dB, zero for shapes without a gain control.
    pub gain_db: f32,
    /// Quality factor; larger values narrow a bell or notch.
    pub q: f32,
}
impl Default for Band {
    fn default() -> Self {
        Self {
            enabled: true,
            kind: FilterKind::Bell,
            frequency_hz: 1000.,
            gain_db: 0.,
            q: 1.,
        }
    }
}
impl Band {
    fn identity(self) -> bool {
        !self.enabled || (self.kind.has_gain() && self.gain_db == 0.)
    }
    /// Validate unrounded controls before storing the finite f32 settings.
    /// The returned band is enabled; an owner may explicitly bypass it afterwards.
    pub fn new(kind: FilterKind, frequency_hz: f64, gain_db: f64, q: f64) -> Result<Self, Error> {
        if !frequency_hz.is_finite()
            || !(10. ..=96000.).contains(&frequency_hz)
            || !gain_db.is_finite()
            || !(-24. ..=24.).contains(&gain_db)
            || !q.is_finite()
            || !(0.1..=20.).contains(&q)
            || (!kind.has_gain() && gain_db != 0.)
        {
            return Err(Error::InvalidProfile);
        }
        Ok(Self {
            enabled: true,
            kind,
            frequency_hz: frequency_hz as f32,
            gain_db: gain_db as f32,
            q: q as f32,
        })
    }
    fn validate(self) -> Result<(), Error> {
        Self::new(
            self.kind,
            f64::from(self.frequency_hz),
            f64::from(self.gain_db),
            f64::from(self.q),
        )
        .map(|_| ())
    }
    fn coefficients(self, rate: u32) -> Result<Coefficients<f64>, Error> {
        if f64::from(self.frequency_hz) >= f64::from(rate) / 2. {
            return Err(Error::InvalidProfile);
        }
        let kind = match self.kind {
            FilterKind::Bell => Type::PeakingEQ(f64::from(self.gain_db)),
            FilterKind::LowShelf => Type::LowShelf(f64::from(self.gain_db)),
            FilterKind::HighShelf => Type::HighShelf(f64::from(self.gain_db)),
            FilterKind::HighPass => Type::HighPass,
            FilterKind::LowPass => Type::LowPass,
            FilterKind::Notch => Type::Notch,
        };
        Coefficients::from_params(
            kind,
            f64::from(rate).hz(),
            f64::from(self.frequency_hz).hz(),
            f64::from(self.q),
        )
        .map_err(|_| Error::InvalidProfile)
    }
}
/// Machine-local captured settings. Reducing the count never deletes hidden bands.
#[derive(Clone, Debug, PartialEq)]
pub struct EqualizerProfile {
    /// Master bypass, disabled by default.
    pub enabled: bool,
    /// Only this many retained bands can contribute.
    pub band_count: usize,
    /// Retained settings, at least band_count and at most MAX_BANDS.
    pub bands: Vec<Band>,
}
impl Default for EqualizerProfile {
    fn default() -> Self {
        Self {
            enabled: false,
            band_count: 8,
            bands: [31.25, 62.5, 125., 250., 500., 1000., 4000., 12000.]
                .into_iter()
                .map(|frequency_hz| Band {
                    frequency_hz,
                    ..Default::default()
                })
                .collect(),
        }
    }
}
impl EqualizerProfile {
    /// Refuse malformed retained settings, even when their band is bypassed.
    pub fn validate(&self) -> Result<(), Error> {
        if !(1..=MAX_BANDS).contains(&self.band_count)
            || self.bands.len() < self.band_count
            || self.bands.len() > MAX_BANDS
        {
            return Err(Error::InvalidProfile);
        }
        for band in &self.bands {
            band.validate()?;
        }
        Ok(())
    }
    /// Flat or bypassed bands are exact identities and consume no filter work.
    pub fn active(&self) -> bool {
        self.enabled
            && self
                .bands
                .iter()
                .take(self.band_count)
                .any(|b| !b.identity())
    }
    fn active_bands(&self) -> impl Iterator<Item = Band> + '_ {
        self.bands
            .iter()
            .take(self.band_count)
            .copied()
            .filter(|b| self.enabled && !b.identity())
    }
    /// Conservative sample-peak amplification bound for this actual output clock.
    pub fn peak_bound(&self, rate: u32) -> Result<f64, Error> {
        self.validate()?;
        if !(8000..=384000).contains(&rate) {
            return Err(Error::InvalidProfile);
        }
        let mut bound = 1.;
        for band in self.active_bands() {
            bound *= response::l1_bound(band.coefficients(rate)?)?;
            if !bound.is_finite() {
                return Err(Error::InvalidProfile);
            }
        }
        Ok(bound.max(1.))
    }
}
/// Invalid settings or PCM; failed processors must be discarded by their owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Unbounded settings, unsupported clock, or an active frequency above Nyquist.
    InvalidProfile,
    /// Non-finite, oversized or incomplete PCM frames.
    InvalidPcm,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidProfile => "invalid parametric equalizer profile or output frequency",
            Self::InvalidPcm => "invalid equalizer PCM",
        })
    }
}
impl std::error::Error for Error {}
/// Persistent biquad histories, allocated before streaming and independent per channel.
pub struct ParametricEqualizer {
    channels: usize,
    filters: Vec<Vec<DirectForm2Transposed<f64>>>,
}
impl ParametricEqualizer {
    /// Capture and validate a profile for a fixed PCM layout.
    pub fn new(rate: u32, channels: usize, profile: &EqualizerProfile) -> Result<Self, Error> {
        profile.peak_bound(rate)?;
        if !(1..=32).contains(&channels) {
            return Err(Error::InvalidProfile);
        }
        let mut filters = Vec::new();
        for band in profile.active_bands() {
            let coefficients = band.coefficients(rate)?;
            filters.push(
                (0..channels)
                    .map(|_| DirectForm2Transposed::new(coefficients))
                    .collect(),
            );
        }
        Ok(Self { channels, filters })
    }
    /// Whether any nonidentity filter is present.
    pub fn active(&self) -> bool {
        !self.filters.is_empty()
    }
    /// Process complete packets in place without allocations or track-boundary resets.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) -> Result<(), Error> {
        if !samples.len().is_multiple_of(self.channels)
            || samples.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
        {
            return Err(Error::InvalidPcm);
        }
        if !self.active() {
            return Ok(());
        }
        for frame in samples.chunks_exact_mut(self.channels) {
            for (channel, value) in frame.iter_mut().enumerate() {
                let mut output = f64::from(*value);
                for band in &mut self.filters {
                    output = band[channel].run(output);
                }
                if !output.is_finite() || output.abs() > 1e12 {
                    return Err(Error::InvalidPcm);
                }
                *value = output as f32;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "equalizer_tests.rs"]
mod tests;
