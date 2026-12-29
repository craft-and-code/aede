//! Retained channel controls; every mode produces the same bounded biquad bands.
use super::{Band, Error, FilterKind, GAIN_DB_LIMITS, MAX_BANDS, response};

/// Editing layout; switching never discards another layout's controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Independently positioned filters.
    #[default]
    Parametric,
    /// Octave graphic filters.
    Graphic10,
    /// Two-thirds-octave graphic filters.
    Graphic15,
    /// Third-octave graphic filters.
    Graphic31,
}
impl Mode {
    /// Available editing modes, in presentation order.
    pub const ALL: [Self; 4] = [
        Self::Parametric,
        Self::Graphic10,
        Self::Graphic15,
        Self::Graphic31,
    ];
    /// Stable portable profile spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Parametric => "parametric",
            Self::Graphic10 => "graphic_10",
            Self::Graphic15 => "graphic_15",
            Self::Graphic31 => "graphic_31",
        }
    }
}
/// Independent retained graphic gains, in ascending centre-frequency order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphicGains {
    /// Ten octave filters.
    pub octave: [f64; 10],
    /// Fifteen two-thirds-octave filters.
    pub two_thirds: [f64; 15],
    /// Thirty-one third-octave filters.
    pub third: [f64; 31],
}
const OCTAVE: [f64; 10] = [
    31.25, 62.5, 125., 250., 500., 1000., 2000., 4000., 8000., 16000.,
];
const TWO_THIRDS: [f64; 15] = [
    25., 40., 63., 100., 160., 250., 400., 630., 1000., 1600., 2500., 4000., 6300., 10000., 16000.,
];
const THIRD: [f64; 31] = [
    20., 25., 31.5, 40., 50., 63., 80., 100., 125., 160., 200., 250., 315., 400., 500., 630., 800.,
    1000., 1250., 1600., 2000., 2500., 3150., 4000., 5000., 6300., 8000., 10000., 12500., 16000.,
    20000.,
];

/// Complete retained equalization intent. The root enable is the global bypass.
#[derive(Clone, Debug, PartialEq)]
pub struct EqualizerProfile {
    /// Global bypass (a retained right channel must have this set to true).
    pub enabled: bool,
    /// Bypass the selected channel while keeping its authored curve.
    pub bypassed: bool,
    /// Number of active parametric slots, one through thirty-two.
    pub band_count: usize,
    /// Retained parametric slots, including hidden slots.
    pub bands: Vec<Band>,
    /// Selected layout for this channel.
    pub mode: Mode,
    /// Retained settings for each graphic density.
    pub graphic: GraphicGains,
    /// Apply the left settings to both channels, retaining the independent right settings.
    pub channels_linked: bool,
    /// Optional independent right settings. Nested right channels are invalid.
    pub right: Option<Box<EqualizerProfile>>,
}
impl Default for EqualizerProfile {
    fn default() -> Self {
        Self {
            enabled: false,
            bypassed: false,
            band_count: 6,
            bands: [31.25, 125., 500., 2000., 6000., 12000.]
                .into_iter()
                .map(|frequency_hz| Band {
                    frequency_hz,
                    ..Default::default()
                })
                .collect(),
            mode: Mode::Parametric,
            graphic: Default::default(),
            channels_linked: true,
            right: None,
        }
    }
}
impl EqualizerProfile {
    /// Validate all retained controls, including inactive modes and the hidden right channel.
    pub fn validate(&self) -> Result<(), Error> {
        if !(1..=MAX_BANDS).contains(&self.band_count)
            || self.bands.len() < self.band_count
            || self.bands.len() > MAX_BANDS
            || (!self.channels_linked && self.right.is_none())
        {
            return Err(Error::InvalidProfile);
        }
        for band in &self.bands {
            band.validate()?;
        }
        if self
            .graphic
            .octave
            .iter()
            .chain(&self.graphic.two_thirds)
            .chain(&self.graphic.third)
            .any(|v| !v.is_finite() || !(GAIN_DB_LIMITS[0]..=GAIN_DB_LIMITS[1]).contains(v))
        {
            return Err(Error::InvalidProfile);
        }
        if let Some(right) = &self.right {
            if right.right.is_some() || !right.enabled || !right.channels_linked {
                return Err(Error::InvalidProfile);
            }
            right.validate()?;
        }
        Ok(())
    }
    /// Selected channel intent, respecting the root link control.
    pub fn channel_settings(&self, channel: usize) -> &Self {
        if channel == 1 && !self.channels_linked {
            self.right.as_deref().unwrap_or(self)
        } else {
            self
        }
    }
    /// Effective activation combines the master control with the selected channel.
    pub fn channel_enabled(&self, channel: usize) -> bool {
        self.enabled && !self.channel_settings(channel).bypassed
    }
    /// Selected controls, without bypassing disabled bands. Channel zero and channels above
    /// stereo use the left settings; channel one uses the right settings when unlinked.
    pub fn bands_for_channel(&self, channel: usize) -> Vec<Band> {
        let profile = self.channel_settings(channel);
        let (centres, gains, octaves): (&[f64], &[f64], f64) = match profile.mode {
            Mode::Parametric => {
                return profile
                    .bands
                    .iter()
                    .take(profile.band_count)
                    .copied()
                    .collect();
            }
            Mode::Graphic10 => (&OCTAVE, &profile.graphic.octave, 1.),
            Mode::Graphic15 => (&TWO_THIRDS, &profile.graphic.two_thirds, 2. / 3.),
            Mode::Graphic31 => (&THIRD, &profile.graphic.third, 1. / 3.),
        };
        let ratio = 2_f64.powf(octaves);
        centres
            .iter()
            .zip(gains)
            .map(|(&frequency_hz, &gain_db)| Band {
                enabled: true,
                kind: FilterKind::Bell,
                frequency_hz,
                gain_db,
                q: (ratio.sqrt() / (ratio - 1.)),
            })
            .collect()
    }
    /// Whether the selected left or right chain changes PCM.
    fn local_active(&self) -> bool {
        if self.bypassed {
            return false;
        }
        match self.mode {
            Mode::Parametric => self
                .bands
                .iter()
                .take(self.band_count)
                .any(|b| !b.identity()),
            Mode::Graphic10 => self.graphic.octave.iter().any(|v| *v != 0.),
            Mode::Graphic15 => self.graphic.two_thirds.iter().any(|v| *v != 0.),
            Mode::Graphic31 => self.graphic.third.iter().any(|v| *v != 0.),
        }
    }
    /// Inspect active controls without allocating on realtime routes.
    pub fn active(&self) -> bool {
        self.enabled
            && (self.local_active()
                || (!self.channels_linked && self.right.as_deref().is_some_and(Self::local_active)))
    }
    /// Conservative impulse-sum bound for the worst channel, at the actual output clock.
    pub fn peak_bound(&self, rate: u32) -> Result<f64, Error> {
        self.validate()?;
        if !(8000..=384000).contains(&rate) {
            return Err(Error::InvalidProfile);
        }
        let mut maximum = 1_f64;
        for channel in (0..2).filter(|&channel| self.channel_enabled(channel)) {
            let mut bound = 1_f64;
            for band in self
                .bands_for_channel(channel)
                .into_iter()
                .filter(|b| !b.identity())
            {
                bound *= response::l1_bound(band.coefficients(rate)?)?;
                if !bound.is_finite() {
                    return Err(Error::InvalidProfile);
                }
            }
            maximum = maximum.max(bound);
        }
        Ok(maximum)
    }
}
