//! Shared explicit drawing preferences; the renderer remains in FlacCompagnon.
use flaccompagnon_core::spectrogram::{MAX_PIXELS, Palette};
use serde::{Deserialize, Serialize};

/// Plot geometry and a renderer-owned palette; dimensions exclude caption margins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Plot width in pixels.
    pub width: u32,
    /// Plot height in pixels.
    pub height: u32,
    /// Green, blue, amber, violet or custom.
    pub palette: String,
    /// One to three custom accents; retained while a built-in palette is selected.
    pub colors: Vec<[u8; 3]>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            width: 1200,
            height: 627,
            palette: "green".into(),
            colors: vec![[106, 130, 52], [216, 243, 106]],
        }
    }
}
impl Settings {
    /// Decode one bounded portable configuration, shared by CLI and native task adapters.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 4096 {
            return Err("Spectrogram settings exceed 4 KiB.".into());
        }
        let value: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        value.validate()?;
        Ok(value)
    }
    /// Encode the same integer/string-only configuration without host paths.
    pub fn document(&self) -> String {
        serde_json::json!(self).to_string()
    }
    /// Validate resource bounds before any decoder or image allocation is opened.
    pub fn validate(&self) -> Result<(), String> {
        if !(64..=8192).contains(&self.width)
            || !(64..=8192).contains(&self.height)
            || u64::from(self.width) * u64::from(self.height) > MAX_PIXELS as u64
            || !(1..=3).contains(&self.colors.len())
            || !["green", "blue", "amber", "violet", "custom"].contains(&self.palette.as_str())
        {
            return Err("Invalid spectrogram geometry or palette.".into());
        }
        Ok(())
    }
    /// Reuse the exact shared palette implementation, including custom color interpolation.
    pub fn renderer_palette(&self) -> Result<Palette, String> {
        self.validate()?;
        Ok(match self.palette.as_str() {
            "green" => Palette::green(),
            "blue" => Palette::blue(),
            "amber" => Palette::amber(),
            "violet" => Palette::violet(),
            _ => match self.colors.as_slice() {
                [one] => Palette::monochrome(*one),
                [low, high] => Palette::two_tone(*low, *high),
                [low, middle, high] => Palette::three_tone(*low, *middle, *high),
                _ => return Err("Invalid custom palette.".into()),
            },
        })
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
