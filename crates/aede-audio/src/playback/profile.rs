//! One validated rendering intent; applications supply evidence, not filter/gain formulas.
use crate::dsp::{
    ToneControls,
    effects::{self, Headroom},
};
/// Version of the portable playback profile document.
pub const PROFILE_VERSION: u64 = 1;
/// Shared programme loudness target for source adapters supplying measured levels.
pub const TARGET_LUFS: f32 = -18.;
/// Intentional global preamp range; importers must refuse rather than clip.
pub const PREAMP_DB_LIMITS: [f64; 2] = [-12., 12.];
/// Loudness/peak evidence from the admitted, unprocessed source; album evidence is explicit.
#[derive(Clone, Copy, Debug, Default)]
pub struct SourceLevels {
    /// Integrated track loudness in LUFS.
    pub track_lufs: Option<f32>,
    /// Integrated album loudness in LUFS, never an average of track LUFS values.
    pub album_lufs: Option<f32>,
    /// Linear peak before normalization.
    pub peak: Option<f32>,
}

/// Normalization is resolved by a source owner, independently of the output device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Normalization {
    /// Preserve the unnormalized source level.
    Off,
    /// Resolve one gain from the current track's source evidence.
    Track,
    /// Resolve one consistent album gain when complete evidence exists.
    Album,
}
impl Normalization {
    /// Stable source/protocol spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Album => "album",
        }
    }
}
impl std::str::FromStr for Normalization {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "off" => Ok(Self::Off),
            "track" => Ok(Self::Track),
            "album" => Ok(Self::Album),
            _ => Err("Invalid normalization mode.".into()),
        }
    }
}
/// Validated DSP intent; source/output lifecycles capture settings and admit compatible live edits.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackProfile {
    /// Retain pre-profile clipping/volume order when reading legacy unversioned settings.
    pub legacy: bool,
    pub render: super::RenderSettings,
    /// Optional post-mix filters and protection.
    pub effects: effects::Profile,
    /// Explicit source-channel operations, applied once before speaker mapping or stereo fold-down.
    pub pre_downmix: Option<std::sync::Arc<crate::dsp::multichannel::Profile>>,
    /// Source normalization scope; gain resolution stays with the source owner.
    pub normalize: Normalization,
    /// Low-shelf gain in dB.
    pub bass: f32,
    /// High-shelf gain in dB.
    pub treble: f32,
    /// Intentional fixed preamp in dB, distinct from preventive headroom.
    pub preamp: f32,
    /// Immutable imported baselines for left/right controls; not audio processing stages.
    #[cfg(feature = "profiles-json")]
    pub room_corrections: [Option<std::sync::Arc<super::RoomOrigin>>; 2],
    pub corrections: [Option<std::sync::Arc<super::AutoEqOrigin>>; 2],
}
impl Default for PlaybackProfile {
    fn default() -> Self {
        Self {
            legacy: true,
            render: Default::default(),
            effects: effects::Profile::default(),
            pre_downmix: None,
            normalize: Normalization::Album,
            bass: 0.,
            treble: 0.,
            preamp: 0.,
            #[cfg(feature = "profiles-json")]
            room_corrections: Default::default(),
            corrections: Default::default(),
        }
    }
}
/// Explicitly identify whether normalization has already reached the incoming samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceGain {
    /// Local raw source; peak is before this source gain.
    Unprocessed {
        /// Resolved normalization gain in dB; zero means no normalization.
        gain_db: f32,
        /// Current original source peak, if available.
        peak: Option<f32>,
    },
    /// Remote PCM already contains source normalization; peak includes that gain.
    AlreadyApplied {
        /// Current post-normalization peak reported by the source owner.
        peak: Option<f32>,
    },
}
/// Admission result shared by local sessions and separate voices of a post-mix renderer.
#[derive(Clone, Copy, Debug)]
pub struct PreparedControls {
    /// Captured shared tone profile.
    pub tone: ToneControls,
    /// Gain to apply exactly once before the final post-mix stage.
    pub gain_db: f32,
    /// Fixed additional attenuation and whether its peak was measured.
    pub headroom: Option<Headroom>,
}
impl PlaybackProfile {
    /// Explicitly neutral default for preview/without-effects compatibility.
    pub fn neutral() -> Self {
        Self {
            normalize: Normalization::Off,
            legacy: false,
            ..Self::default()
        }
    }
    /// Validate finite controls before preparing any decoder, worker or device.
    pub fn validate(&self) -> Result<(), String> {
        self.render.validate()?;
        if let Some(pre) = &self.pre_downmix {
            pre.validate_controls().map_err(|e| e.to_string())?;
        }
        for value in [self.bass, self.treble] {
            if !value.is_finite() || !(-12. ..=12.).contains(&value) {
                return Err("Invalid DSP gain.".into());
            }
        }
        if !self.preamp.is_finite()
            || !(PREAMP_DB_LIMITS[0]..=PREAMP_DB_LIMITS[1]).contains(&f64::from(self.preamp))
        {
            return Err("Invalid DSP preamp.".into());
        }
        if self
            .effects
            .ceiling_db
            .is_some_and(|v| !v.is_finite() || !(-24. ..=-0.1).contains(&v))
            || !self.effects.crossfeed.is_finite()
            || !(0. ..=1.).contains(&self.effects.crossfeed)
        {
            return Err("Invalid playback protection or crossfeed.".into());
        }
        self.effects
            .crossfeed_config
            .validate()
            .map_err(|e| e.to_string())?;
        #[cfg(feature = "profiles-json")]
        for origin in self.room_corrections.iter().flatten() {
            origin.validate()?;
        }
        for origin in self.corrections.iter().flatten() {
            origin.validate()?;
        }
        self.effects
            .equalizer
            .validate()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// Modern profiles use the final stage; legacy I/O scheduling never changes gain ownership.
    pub fn requires_post(&self) -> bool {
        !self.legacy
            || self.pre_downmix.as_ref().is_some_and(|p| p.enabled)
            || self.effects.active()
            || (self.normalize != Normalization::Off && self.render.target_lufs != TARGET_LUFS)
    }
    /// Admit live filter changes only when source controls, I/O and protection stay fixed.
    /// None means an explicit reopen is needed; applications must retain that distinction.
    pub fn live_filters(&self, next: &Self, rate: u32) -> Result<Option<effects::Profile>, String> {
        next.validate()?;
        if self.pre_downmix != next.pre_downmix
            || self.legacy != next.legacy
            || self.normalize != next.normalize
            || self.preamp != next.preamp
            || self.bass != next.bass
            || self.treble != next.treble
            || self.render != next.render
            || self.effects.ceiling_db != next.effects.ceiling_db
        {
            return Ok(None);
        }
        next.effects.filter_bound(rate).map_err(|e| e.to_string())?;
        Ok(Some(next.effects.clone()))
    }
    /// Prepare filters against the running lifecycle, leaving pending source/I/O/protection choices for reopen.
    /// A filter valid only at an explicitly requested future clock is deferred instead of stopping audio.
    pub fn live_filter_profile(&self, next: &Self, rate: u32) -> Result<Option<Self>, String> {
        next.validate()?;
        let mut effective = self.clone();
        effective.effects = next.effects.clone();
        effective.effects.ceiling_db = self.effects.ceiling_db;
        effective.validate()?;
        if let Err(error) = effective.effects.filter_bound(rate) {
            if let Some(future) = next.render.output_rate.filter(|r| *r != rate) {
                next.effects
                    .filter_bound(future)
                    .map_err(|e| e.to_string())?;
                return Ok(None);
            }
            return Err(error.to_string());
        }
        Ok(Some(effective))
    }
    /// Prepare live tone/preamp edits against the captured source and filter headroom.
    /// Pending clock, normalization, routing and protection edits remain captured until reopen;
    /// they must neither affect this preparation nor prevent subsequent live controls.
    #[cfg(feature = "profiles-json")]
    pub fn live_source_controls(
        &self,
        next: &Self,
        rate: u32,
        gain: SourceGain,
        album: Option<&super::AlbumProfile>,
    ) -> Result<Option<super::PreparedControls>, String> {
        next.validate()?;
        let mut profile = self.clone();
        profile.bass = next.bass;
        profile.treble = next.treble;
        profile.preamp = next.preamp;
        profile.prepare_album(rate, gain, album).map(Some)
    }
    /// Original-bit routes reject every requested PCM operation before opening a device.
    pub fn require_original_bits(&self) -> Result<(), String> {
        self.validate()?;
        if self.normalize != Normalization::Off
            || self.bass != 0.
            || self.treble != 0.
            || self.preamp != 0.
            || self.effects.active()
            || self.pre_downmix.as_ref().is_some_and(|p| p.enabled)
            || self.render != Default::default()
        {
            return Err("PCM DSP profiles are unavailable with original-bit output.".into());
        }
        Ok(())
    }
    /// Shared broad-shelf admission.
    pub fn tone(&self) -> Result<ToneControls, String> {
        self.validate()?;
        ToneControls::new(self.bass, self.treble).map_err(|e| e.to_string())
    }
    /// Conservative legacy gain for sinks that do not own a complete output protector.
    pub fn gain(&self) -> Result<f32, String> {
        Ok(self.preamp + self.tone()?.safe_preamp_db())
    }
    /// Fixed reserve for normalized source peaks and prepared output resources.
    /// Tone and preamp act on the signal before the final output protector.
    pub fn headroom(&self, rate: u32, peak: Option<f32>) -> Result<Headroom, String> {
        self.validate()?;
        effects::preventive_headroom(
            peak,
            self.effects.preventive_ceiling_db(),
            0.,
            self.effects
                .playback_filter_bound(rate)
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }
    /// Resolve measured source levels without silently substituting a different normalization scope.
    pub fn source_gain(&self, levels: SourceLevels) -> Result<SourceGain, String> {
        self.validate()?;
        if [levels.track_lufs, levels.album_lufs]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || !(-120. ..=20.).contains(&v))
            || levels.peak.is_some_and(|v| !v.is_finite() || v < 0.)
        {
            return Err("Invalid source level evidence.".into());
        }
        let lufs = match self.normalize {
            Normalization::Off => None,
            Normalization::Track => Some(
                levels
                    .track_lufs
                    .ok_or("Track normalization requires current track loudness evidence.")?,
            ),
            Normalization::Album => Some(
                levels
                    .album_lufs
                    .ok_or("Album normalization requires current album loudness evidence.")?,
            ),
        };
        Ok(SourceGain::Unprocessed {
            gain_db: lufs.map_or(0., |v| self.render.target_lufs - v),
            peak: levels.peak,
        })
    }
    /// Adjust a gain resolved at an explicitly known reference, before any source processing.
    pub fn reference_gain(
        &self,
        gain_db: Option<f32>,
        peak: Option<f32>,
        reference_lufs: f64,
    ) -> Result<SourceGain, String> {
        self.validate()?;
        let Some(gain_db) = gain_db else {
            return Ok(SourceGain::Unprocessed { gain_db: 0., peak });
        };
        if !reference_lufs.is_finite()
            || !(-100. ..=0.).contains(&reference_lufs)
            || !gain_db.is_finite()
        {
            return Err("Invalid normalization reference.".into());
        }
        Ok(SourceGain::Unprocessed {
            gain_db: gain_db
                + if self.normalize == Normalization::Off {
                    0.
                } else {
                    (f64::from(self.render.target_lufs) - reference_lufs) as f32
                },
            peak,
        })
    }
    /// Confirm the requested source reference; never undo unknown headroom caps.
    pub fn received_gain(
        &self,
        peak: Option<f32>,
        reference_lufs: Option<f64>,
    ) -> Result<SourceGain, String> {
        self.validate()?;
        if reference_lufs.is_some_and(|v| !v.is_finite() || !(-100. ..=0.).contains(&v)) {
            return Err("Invalid normalization reference.".into());
        }
        if self.normalize == Normalization::Off
            || self.render.target_lufs == TARGET_LUFS && reference_lufs.is_none()
            || reference_lufs.is_some_and(|v| v as f32 == self.render.target_lufs)
        {
            return Ok(SourceGain::AlreadyApplied { peak });
        }
        Err("The source engine does not confirm the requested normalization reference.".into())
    }
    /// Resolve one source stage without applying server normalization twice.
    pub fn prepare(&self, rate: u32, source: SourceGain) -> Result<PreparedControls, String> {
        let tone = self.tone()?;
        let (normalization, peak, measured) = match source {
            SourceGain::AlreadyApplied { peak } => (0., peak, peak.is_some()),
            SourceGain::Unprocessed { gain_db, peak } => {
                if !gain_db.is_finite() || !(-120. ..=120.).contains(&gain_db) {
                    return Err("Invalid resolved source gain.".into());
                }
                let gain_db = if self.legacy {
                    crate::dsp::gain_with_headroom_db(gain_db, peak).map_err(|e| e.to_string())?
                } else {
                    gain_db
                };
                let factor = 10_f32.powf(gain_db / 20.);
                (gain_db, Some(peak.unwrap_or(1.) * factor), peak.is_some())
            }
        };
        if peak.is_some_and(|p| !p.is_finite() || p < 0.) {
            return Err("Invalid source peak evidence.".into());
        }
        let mut headroom = (self.requires_post() || !tone.is_flat())
            .then(|| self.headroom(rate, peak))
            .transpose()?;
        if let Some(headroom) = &mut headroom {
            headroom.measured = measured;
        }
        Ok(PreparedControls {
            tone,
            gain_db: normalization + self.preamp + headroom.map_or(0., |h| h.gain_db),
            headroom,
        })
    }
}
#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
