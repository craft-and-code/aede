//! Strict bounded interchange of prepared parametric text; no optimizer or network.
use super::{AutoEqOrigin, CorrectionMetadata, PlaybackProfile};
use crate::dsp::equalizer::{Band, FilterKind, MAX_BANDS, Mode};
use std::sync::Arc;
/// Maximum UTF-8 parametric text, independently of the complete profile/IR budget.
pub const MAX_AUTOEQ_BYTES: usize = 65536;
/// Prepared AutoEq-style controls, not source audio measurements.
pub struct AutoEqSettings {
    /// Explicit global preamp in dB, never silently clipped.
    pub preamp: f64,
    /// Ordered slots including bypassed filters.
    pub bands: Vec<Band>,
    /// Source comments retained for attribution.
    pub notes: Vec<String>,
}
impl AutoEqSettings {
    /// Accept exactly `Preamp: n dB` and sequential `Filter n: ON|OFF PK|LSC|HSC
    /// Fc n Hz Gain n dB Q n`, blank lines and informational `#` comments.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_AUTOEQ_BYTES {
            return Err("AutoEq text exceeds 64 KiB.".into());
        }
        let mut preamp = None;
        let mut bands = Vec::new();
        let mut notes = Vec::new();
        for (index, line) in text
            .strip_prefix('\u{feff}')
            .unwrap_or(text)
            .lines()
            .enumerate()
        {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(note) = line.strip_prefix('#') {
                notes.push(note.trim().to_string());
                continue;
            }
            let fail = || format!("Unsupported or invalid AutoEq line {}.", index + 1);
            let words = line.split_whitespace().collect::<Vec<_>>();
            match words.as_slice() {
                ["Preamp:", n, "dB"] if preamp.is_none() => {
                    let n = number(n).ok_or_else(fail)?;
                    if !(super::PREAMP_DB_LIMITS[0]..=super::PREAMP_DB_LIMITS[1]).contains(&n) {
                        return Err("AutoEq preamp must be between -12 and +12 dB.".into());
                    }
                    preamp = Some(n);
                }
                [
                    "Filter",
                    id,
                    state,
                    shape,
                    "Fc",
                    frequency,
                    "Hz",
                    "Gain",
                    gain,
                    "dB",
                    "Q",
                    q,
                ] => {
                    if bands.len() >= MAX_BANDS {
                        return Err("AutoEq exceeds 32 filters; no slots were truncated.".into());
                    }
                    let id = id
                        .strip_suffix(':')
                        .and_then(|v| v.parse::<usize>().ok())
                        .ok_or_else(fail)?;
                    if id != bands.len() + 1 {
                        return Err(
                            "AutoEq filter numbers must be unique and sequential from 1.".into(),
                        );
                    }
                    let enabled = match *state {
                        "ON" => true,
                        "OFF" => false,
                        _ => return Err(fail()),
                    };
                    let kind = match *shape {
                        "PK" => FilterKind::Bell,
                        "LSC" => FilterKind::LowShelf,
                        "HSC" => FilterKind::HighShelf,
                        _ => return Err(fail()),
                    };
                    let mut band = Band::new(
                        kind,
                        number(frequency).ok_or_else(fail)?,
                        number(gain).ok_or_else(fail)?,
                        number(q).ok_or_else(fail)?,
                    )
                    .map_err(|_| fail())?;
                    band.enabled = enabled;
                    bands.push(band);
                }
                _ => return Err(fail()),
            }
        }
        let preamp = preamp.ok_or("AutoEq requires one explicit Preamp line.")?;
        if bands.is_empty() {
            return Err("AutoEq requires at least one filter.".into());
        }
        let metadata = CorrectionMetadata {
            notes: notes.clone(),
            ..Default::default()
        };
        metadata.validate()?;
        Ok(Self {
            preamp,
            bands,
            notes,
        })
    }
}
fn number(text: &str) -> Option<f64> {
    if text.is_empty()
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
    {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}
impl PlaybackProfile {
    /// Admit the selected channel and explicit IR combination before fetching external data.
    pub fn validate_autoeq_target(
        &self,
        channel: usize,
        combine_impulse: bool,
    ) -> Result<(), String> {
        self.validate()?;
        if channel > 1 || (channel == 1 && self.effects.equalizer.channels_linked) {
            return Err("Select an independent equalizer channel.".into());
        }
        if self.effects.impulse.is_some() && !combine_impulse {
            return Err(
                "Explicit confirmation is required to combine AutoEq with convolution.".into(),
            );
        }
        Ok(())
    }
    /// Replace only the selected parametric controls and global preamp. Other channel,
    /// graphic layouts and inline IR survive. Combining an IR requires explicit consent.
    pub fn import_autoeq(
        &self,
        text: &str,
        channel: usize,
        mut metadata: CorrectionMetadata,
        combine_impulse: bool,
    ) -> Result<Self, String> {
        self.validate_autoeq_target(channel, combine_impulse)?;
        let settings = AutoEqSettings::parse(text)?;
        metadata.notes.extend(settings.notes);
        metadata.validate()?;
        let mut next = self.clone();
        let root = &mut next.effects.equalizer;
        root.enabled = true;
        let selected = if channel == 0 {
            root
        } else {
            root.right
                .as_deref_mut()
                .ok_or("Missing right equalizer.")?
        };
        selected.bypassed = false;
        selected.mode = Mode::Parametric;
        selected.band_count = settings.bands.len();
        selected.bands = settings.bands.clone();
        next.preamp = settings.preamp;
        next.room_corrections[channel] = None;
        next.corrections[channel] = Some(Arc::new(AutoEqOrigin {
            metadata,
            preamp: settings.preamp,
            bands: settings.bands,
            linked: next.effects.equalizer.channels_linked,
        }));
        next.validate()?;
        Ok(next)
    }
}
#[cfg(test)]
#[path = "autoeq_tests.rs"]
mod tests;
