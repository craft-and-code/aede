//! Portable per-album EQ/gain, independent of device/headphone/output settings.
use super::{PlaybackProfile, equalizer_json};
use crate::dsp::{ChannelLayout, equalizer::EqualizerProfile, multichannel};
use serde_json::json;
/// Bound excludes IRs and device resources; personal APIs keep a bounded document.
pub const MAX_ALBUM_PROFILE_BYTES: usize = 8192;
/// Immutable correction intent; only the source adapter selects its album/owner.
#[derive(Clone, Debug, PartialEq)]
pub struct AlbumProfile {
    equalizer: EqualizerProfile,
    preamp: f64,
}
impl AlbumProfile {
    /// Parse a strict, portable EQ/gain document without touching files or devices.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_ALBUM_PROFILE_BYTES {
            return Err("Album DSP profile is too large.".into());
        }
        let value = super::UniqueProfileJson::parse(text).map_err(|e| e.to_string())?;
        let obj = value.as_object().ok_or("Invalid album DSP profile.")?;
        if obj
            .keys()
            .any(|key| !["version", "equalizer", "preamp"].contains(&key.as_str()))
            || value["version"].as_u64() != Some(1)
            || !value["equalizer"].is_object()
        {
            return Err("Invalid album DSP profile fields/version.".into());
        }
        let preamp = value["preamp"]
            .as_f64()
            .filter(|v| {
                v.is_finite()
                    && super::PREAMP_DB_LIMITS[0] <= *v
                    && *v <= super::PREAMP_DB_LIMITS[1]
            })
            .ok_or("Invalid album preamp.")?;
        let equalizer = equalizer_json::parse(value.get("equalizer"))?;
        let result = Self { equalizer, preamp };
        result.profile().validate()?;
        Ok(result)
    }
    /// Explicit extraction retains EQ/gain only, never a headphone IR, output clock or crossfeed.
    pub fn from_profile(profile: &PlaybackProfile) -> Result<Self, String> {
        let value = json!({"version":1,"preamp":profile.preamp,"equalizer":equalizer_json::value(&profile.effects.equalizer)});
        Self::parse(&value.to_string())
    }
    /// Canonical private document; typed construction has already validated every finite control.
    pub fn document(&self) -> String {
        json!({"version":1,"preamp":self.preamp,"equalizer":equalizer_json::value(&self.equalizer)})
            .to_string()
    }
    /// A neutral editor host contains no output settings from another context.
    pub fn profile(&self) -> PlaybackProfile {
        let mut profile = PlaybackProfile::neutral();
        profile.effects.equalizer = self.equalizer.clone();
        profile.preamp = self.preamp;
        profile
    }
    /// Whether the correction requests any signal change.
    pub fn active(&self) -> bool {
        self.preamp != 0. || self.equalizer.active()
    }
    /// Intentional fixed offset, before the existing output headroom rules.
    pub fn preamp_db(&self) -> f64 {
        self.preamp
    }
    /// Refuse incompatible source roles/rates before retiring an existing playback visit.
    pub fn validate_source(&self, format: crate::dsp::PcmFormat) -> Result<(), String> {
        if let Some(profile) = self.source_profile(format.layout())? {
            profile
                .validate(format.sample_rate())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    /// Prepare the canonical padded mixer bus without copying speaker-slot policy into an App.
    pub fn fixed_bus(
        &self,
        source: ChannelLayout,
        channels: usize,
    ) -> Result<Option<multichannel::Profile>, String> {
        let layout = match channels {
            1 => ChannelLayout::MONO,
            2 => ChannelLayout::STEREO,
            8 => ChannelLayout::from_mask(0x63f).map_err(|e| e.to_string())?,
            _ => return Err("Unsupported album mixer bus.".into()),
        };
        let mut profile = self.for_bus(source, layout)?;
        if source == ChannelLayout::Mask(0x4)
            && channels == 8
            && let Some(profile) = &mut profile
        {
            // A padded eight-slot mixer carries either native centre or its stereo fallback.
            let equalizer = profile.channels[2].equalizer.clone();
            profile.channels[0].equalizer = equalizer.clone();
            profile.channels[1].equalizer = equalizer;
        }
        Ok(profile)
    }
    /// Adapt an album's channel intent to the renderer's already-mapped fixed-width bus.
    pub fn for_bus(
        &self,
        source: ChannelLayout,
        bus: ChannelLayout,
    ) -> Result<Option<multichannel::Profile>, String> {
        if !self.equalizer.active() {
            return Ok(None);
        }
        if !self.equalizer.channels_linked && source.channels() != 2 {
            return Err("Independent album EQ requires a stereo source.".into());
        }
        let mut profile = multichannel::Profile::identity(bus).map_err(|e| e.to_string())?;
        let centre_slot = if source == ChannelLayout::Mask(0x4) && bus.channels() > 2 {
            let mask = bus
                .mask()
                .filter(|&mask| mask & 0x4 != 0)
                .ok_or("Album EQ requires the centre speaker on the selected bus.")?;
            Some((mask & 0x3).count_ones() as usize)
        } else {
            None
        };
        profile.enabled = true;
        for (index, channel) in profile.channels.iter_mut().enumerate() {
            let applies = centre_slot.map_or_else(
                || index < 2 || (source.channels() > 2 && self.equalizer.channels_linked),
                |slot| index == slot,
            );
            if !applies {
                continue;
            }
            channel.equalizer = self.equalizer.channel_settings(index.min(1)).clone();
            channel.equalizer.channels_linked = true;
            channel.equalizer.right = None;
        }
        profile.validate_controls().map_err(|e| e.to_string())?;
        Ok(Some(profile))
    }
    /// Reuse the source-channel engine and its preventive reserve, before ordinary source mapping.
    /// Independent left/right corrections require an actual stereo source.
    pub fn source_profile(
        &self,
        layout: ChannelLayout,
    ) -> Result<Option<multichannel::Profile>, String> {
        self.for_bus(layout, layout)
    }
}
#[cfg(test)]
#[path = "album_tests.rs"]
mod tests;

impl PlaybackProfile {
    /// Resolve an album offset once, preserving the already-applied normalization contract.
    pub fn prepare_album(
        &self,
        rate: u32,
        gain: super::SourceGain,
        album: Option<&AlbumProfile>,
    ) -> Result<super::PreparedControls, String> {
        let gain = if let Some(album) = album {
            match gain {
                super::SourceGain::AlreadyApplied { peak } => super::SourceGain::Unprocessed {
                    gain_db: album.preamp_db(),
                    peak,
                },
                super::SourceGain::Unprocessed { gain_db, peak } => {
                    super::SourceGain::Unprocessed {
                        gain_db: gain_db + album.preamp_db(),
                        peak,
                    }
                }
            }
        } else {
            gain
        };
        self.prepare(rate, gain)
    }
}
