//! Attributed imported controls, independent of playback and optional JSON transport.
use super::PlaybackProfile;
use crate::dsp::equalizer::{Band, MAX_BANDS, Mode};
/// Optional user-supplied attribution. Strings are displayed as text, never fetched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CorrectionMetadata {
    /// Display name or original file leaf name.
    pub name: Option<String>,
    /// Headphone/model description.
    pub headphone: Option<String>,
    /// Measurement provider description.
    pub measurement_source: Option<String>,
    /// Intended target curve.
    pub target: Option<String>,
    /// Attributed HTTP(S) URL, never an automatic download instruction.
    pub source_url: Option<String>,
    /// Data revision supplied by its author.
    pub data_version: Option<String>,
    /// Preserved informational comments from the imported text.
    pub notes: Vec<String>,
}
impl CorrectionMetadata {
    pub(super) fn validate(&self) -> Result<(), String> {
        for value in [
            &self.name,
            &self.headphone,
            &self.measurement_source,
            &self.target,
            &self.data_version,
        ]
        .into_iter()
        .flatten()
        {
            if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
                return Err("Invalid correction attribution.".into());
            }
        }
        if let Some(url) = &self.source_url {
            let rest = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .ok_or("Correction URL must use HTTP(S).")?;
            if url.len() > 2048
                || rest.is_empty()
                || rest.starts_with('/')
                || url.chars().any(|c| c.is_whitespace() || c.is_control())
                || rest.split('/').next().is_some_and(|s| s.contains('@'))
            {
                return Err("Invalid correction URL.".into());
            }
        }
        if self.notes.len() > 128
            || self.notes.iter().map(String::len).sum::<usize>() > 8192
            || self.notes.iter().any(|v| v.chars().any(char::is_control))
        {
            return Err("Correction comments exceed their bounds.".into());
        }
        Ok(())
    }
}
/// Original imported values retained separately from subsequent user edits.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoEqOrigin {
    /// Source attribution, not a claim about this user's physical headphone.
    pub metadata: CorrectionMetadata,
    /// Original global preamp in dB.
    pub preamp: f32,
    /// Original ordered filter slots, including explicitly OFF slots.
    pub bands: Vec<Band>,
    /// Channel-link policy at the time of import.
    pub linked: bool,
}
impl AutoEqOrigin {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.metadata.validate()?;
        if !self.preamp.is_finite()
            || !(super::PREAMP_DB_LIMITS[0]..=super::PREAMP_DB_LIMITS[1])
                .contains(&f64::from(self.preamp))
            || self.bands.is_empty()
            || self.bands.len() > MAX_BANDS
        {
            return Err("Invalid imported correction baseline.".into());
        }
        for b in &self.bands {
            Band::new(
                b.kind,
                f64::from(b.frequency_hz),
                f64::from(b.gain_db),
                f64::from(b.q),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    /// Derived from actual controls, so a stale/forged stored flag cannot hide edits.
    pub fn user_edited(&self, profile: &PlaybackProfile, channel: usize) -> bool {
        let root = &profile.effects.equalizer;
        let selected = if channel == 0 {
            Some(root)
        } else {
            root.right.as_deref()
        };
        selected.is_none_or(|p| {
            !root.enabled
                || p.mode != Mode::Parametric
                || p.band_count != self.bands.len()
                || p.bands.get(..p.band_count) != Some(self.bands.as_slice())
                || root.channels_linked != self.linked
                || profile.preamp != self.preamp
        })
    }
}
