//! Optional JSON interoperability for the shared typed profile.
//! One bounded, versioned profile codec shared by all application adapters.
use super::{Normalization, PROFILE_VERSION, PlaybackProfile, equalizer_json};
use crate::dsp::effects::Impulse;
use serde_json::{Value, json};
use std::{io::Read, path::Path, sync::Arc};
/// Maximum portable profile bytes, including optional inline IR coefficients.
pub const MAX_PROFILE_BYTES: usize = aede_presets::MAX_PROFILE_BYTES;
impl PlaybackProfile {
    /// Parse legacy settings or a version-one document; no paths or network requests are accepted.
    pub fn parse(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("Invalid DSP settings.")?;
        if object.keys().any(|key| {
            ![
                "version",
                "pre_downmix",
                "room_corrections",
                "render",
                "processing",
                "normalize",
                "bass",
                "treble",
                "preamp",
                "true_peak",
                "ceiling_db",
                "crossfeed",
                "crossfeed_config",
                "equalizer_compensation",
                "equalizer",
                "impulse",
                "corrections",
            ]
            .contains(&key.as_str())
        }) {
            return Err("Unknown DSP setting.".into());
        }
        if let Some(version) = value.get("version")
            && version.as_u64() != Some(PROFILE_VERSION)
        {
            return Err("Unsupported playback profile version.".into());
        }
        if value.get("render").is_some() && value.get("version").is_none() {
            return Err("Renderer settings require a versioned profile.".into());
        }
        if value.get("crossfeed_config").is_some() && value.get("version").is_none() {
            return Err("Advanced crossfeed requires a versioned profile.".into());
        }
        if value.get("equalizer_compensation").is_some() && value.get("version").is_none() {
            return Err("EQ level compensation requires a versioned profile.".into());
        }
        if value.get("pre_downmix").is_some() && value.get("version").is_none() {
            return Err("Source-channel settings require a versioned profile.".into());
        }
        let normalize = value["normalize"]
            .as_str()
            .ok_or("Invalid normalization mode.")?
            .parse::<Normalization>()?;
        let number = |key: &str, min: f64, max: f64| {
            value[key]
                .as_f64()
                .filter(|n| n.is_finite() && (min..=max).contains(n))
                .ok_or_else(|| format!("Invalid DSP value: {key}."))
        };
        let enabled = value
            .get("true_peak")
            .map(|v| v.as_bool().ok_or("Invalid true-peak activation."))
            .transpose()?
            .unwrap_or(false);
        let ceiling = if value.get("ceiling_db").is_some() {
            number("ceiling_db", -24., -0.1)?
        } else {
            -1.
        };
        let crossfeed = if value.get("crossfeed").is_some() {
            number("crossfeed", 0., 1.)?
        } else {
            0.
        };
        let impulse = if let Some(value) = value.get("impulse") {
            if object.get("version").is_none() {
                return Err("Inline IR requires a versioned playback profile.".into());
            }
            if value.is_null() {
                None
            } else {
                Some(read_impulse(value)?)
            }
        } else {
            None
        };
        let legacy = match value.get("processing").and_then(Value::as_str) {
            Some("legacy") => true,
            Some("shared") => false,
            None if value.get("processing").is_none() => value.get("version").is_none(),
            _ => return Err("Invalid playback processing policy.".into()),
        };
        if value.get("processing").is_some() && value.get("version").is_none() {
            return Err("Processing policy requires a versioned profile.".into());
        }
        if value.get("corrections").is_some() && object.get("version").is_none() {
            return Err("Correction provenance requires a versioned profile.".into());
        }
        if value.get("room_corrections").is_some() && value.get("version").is_none() {
            return Err("Room evidence requires a versioned profile.".into());
        }
        let profile = Self {
            room_corrections: super::room_json::parse(value.get("room_corrections"))?,
            pre_downmix: super::pre_json::parse(value.get("pre_downmix"))?,
            legacy,
            render: super::render_json::parse(value.get("render"))?,
            effects: crate::dsp::effects::Profile {
                equalizer_compensation: value
                    .get("equalizer_compensation")
                    .map(|v| v.as_bool().ok_or("Invalid EQ level compensation."))
                    .transpose()?
                    .unwrap_or(false),
                ceiling_db: enabled.then_some(ceiling),
                crossfeed,
                crossfeed_config: super::effects_json::config(value.get("crossfeed_config"))?,
                impulse,
                equalizer: equalizer_json::parse(value.get("equalizer"))?,
            },
            normalize,
            corrections: super::correction_json::parse(value.get("corrections"))?,
            bass: number("bass", -12., 12.)?,
            treble: number("treble", -12., 12.)?,
            preamp: number(
                "preamp",
                super::PREAMP_DB_LIMITS[0],
                super::PREAMP_DB_LIMITS[1],
            )?,
        };
        profile.validate()?;
        Ok(profile)
    }
    /// Apply changed fields while retaining unmentioned IR assets and profile processing policy.
    pub fn merge(&self, patch: &Value) -> Result<Self, String> {
        let patch = patch.as_object().ok_or("Invalid DSP settings.")?;
        let mut value = self.value();
        if self.legacy && patch.contains_key("version") && !patch.contains_key("processing") {
            // Versioned documents default to shared processing, but a patch
            // that only declares its schema must keep the captured policy.
            value["processing"] = json!("legacy");
        }
        value["equalizer"] = equalizer_json::value(&self.effects.equalizer);
        for (key, item) in patch {
            if key == "equalizer" {
                let changes = item.as_object().ok_or("Invalid equalizer patch.")?;
                for (field, entry) in changes {
                    value["equalizer"][field] = entry.clone();
                }
            } else {
                value[key] = item.clone();
            }
        }
        let mut parsed = Self::parse(&value)?;
        if !patch.contains_key("room_corrections") {
            parsed.room_corrections = self.room_corrections.clone();
        }
        if !patch.contains_key("pre_downmix") {
            parsed.pre_downmix = self.pre_downmix.clone();
        }
        if !patch.contains_key("render") {
            parsed.render = self.render;
        }
        if !patch.contains_key("crossfeed_config") {
            parsed.effects.crossfeed_config = self.effects.crossfeed_config;
        }
        if !patch.contains_key("equalizer_compensation") {
            parsed.effects.equalizer_compensation = self.effects.equalizer_compensation;
        }
        if !patch.contains_key("impulse") {
            parsed.effects.impulse = self.effects.impulse.clone();
        }
        if !patch.contains_key("corrections") {
            parsed.corrections = self.corrections.clone();
        }
        parsed.validate()?;
        Ok(parsed)
    }
    /// Read a bounded UTF-8 document, retaining serde's nesting limit.
    pub fn from_json(text: &str) -> Result<Self, String> {
        Self::parse(&json_value(text)?)
    }
    /// Merge one bounded JSON patch while retaining unmentioned policy and inline resources.
    pub fn merge_json(&self, text: &str) -> Result<Self, String> {
        self.merge(&json_value(text)?)
    }
    /// Read one explicitly selected regular file; never follow an IR path from profile content.
    pub fn load(path: &Path) -> Result<Self, String> {
        let before =
            std::fs::symlink_metadata(path).map_err(|_| "Playback profile is unavailable.")?;
        if !before.is_file()
            || before.file_type().is_symlink()
            || before.len() > MAX_PROFILE_BYTES as u64
        {
            return Err("Invalid or oversized playback profile file.".into());
        }
        let mut file = std::fs::File::open(path).map_err(|_| "Playback profile is unavailable.")?;
        let same = |meta: &std::fs::Metadata| {
            let ordinary = meta.is_file()
                && meta.len() == before.len()
                && meta.modified().ok() == before.modified().ok();
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                ordinary && meta.dev() == before.dev() && meta.ino() == before.ino()
            }
            #[cfg(not(unix))]
            {
                ordinary
            }
        };
        if !same(&file.metadata().map_err(|_| "Playback profile changed.")?) {
            return Err("Playback profile changed.".into());
        }
        let mut bytes = Vec::new();
        (&mut file)
            .take(MAX_PROFILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read playback profile.")?;
        if bytes.len() > MAX_PROFILE_BYTES
            || !same(&file.metadata().map_err(|_| "Playback profile changed.")?)
            || !same(&std::fs::symlink_metadata(path).map_err(|_| "Playback profile changed.")?)
        {
            return Err("Playback profile changed or exceeded its budget.".into());
        }
        Self::from_json(std::str::from_utf8(&bytes).map_err(|_| "Playback profile is not UTF-8.")?)
    }
    /// Legacy small settings projection; large IR coefficients are intentionally absent from telemetry.
    pub fn value(&self) -> Value {
        let mut value = json!({"normalize":self.normalize.as_str(),"bass":self.bass,"treble":self.treble,"preamp":self.preamp});
        if let Some(ceiling) = self.effects.ceiling_db {
            value["true_peak"] = json!(true);
            value["ceiling_db"] = json!(ceiling);
        }
        if self.effects.equalizer_compensation {
            value["equalizer_compensation"] = json!(true);
            value["version"] = json!(PROFILE_VERSION);
            value["processing"] = json!(if self.legacy { "legacy" } else { "shared" });
        }
        if self.effects.crossfeed != 0. {
            value["crossfeed"] = json!(self.effects.crossfeed);
        }
        if self.effects.equalizer != Default::default() {
            value["equalizer"] = equalizer_json::legacy_value(&self.effects.equalizer);
        }
        if !self.legacy {
            value["version"] = json!(PROFILE_VERSION);
            value["processing"] = json!("shared");
        }
        value
    }
    /// Portable complete document, including bounded IR data rather than a machine-local path.
    pub fn document(&self) -> Result<Value, String> {
        self.validate()?;
        let mut value = self.value();
        if self.effects.equalizer != Default::default() {
            value["equalizer"] = equalizer_json::value(&self.effects.equalizer);
        }
        if let Some(pre) = &self.pre_downmix {
            value["pre_downmix"] = super::pre_json::value(pre)?;
        }
        if self.render != Default::default() {
            value["render"] = super::render_json::value(self.render);
        }
        if self.effects.crossfeed_config != Default::default() {
            value["crossfeed_config"] = super::effects_json::value(self.effects.crossfeed_config);
        }
        if self.room_corrections.iter().any(Option::is_some) {
            value["room_corrections"] = super::room_json::value(&self.room_corrections);
        }
        if self.corrections.iter().any(Option::is_some) {
            value["corrections"] = super::correction_json::value(self);
        }
        value["version"] = json!(PROFILE_VERSION);
        value["processing"] = json!(if self.legacy { "legacy" } else { "shared" });
        if let Some(ir) = &self.effects.impulse {
            let samples: Vec<_> = ir
                .coefficients()
                .iter()
                .flat_map(|frame| frame[..ir.channels()].iter().copied())
                .collect();
            value["impulse"] =
                json!({"sample_rate":ir.sample_rate(),"channels":ir.channels(),"samples":samples});
        }
        Ok(value)
    }
}
pub(super) fn read_impulse(value: &Value) -> Result<Arc<Impulse>, String> {
    let object = value.as_object().ok_or("Invalid inline IR.")?;
    if object
        .keys()
        .any(|k| !["sample_rate", "channels", "samples"].contains(&k.as_str()))
    {
        return Err("Unknown inline IR field.".into());
    }
    let rate = value["sample_rate"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or("Invalid IR sample rate.")?;
    let channels = value["channels"]
        .as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .filter(|n| (1..=2).contains(n))
        .ok_or("Invalid IR channel count.")?;
    let array = value["samples"]
        .as_array()
        .filter(|v| {
            !v.is_empty() && v.len() <= 65536 * channels && v.len().is_multiple_of(channels)
        })
        .ok_or("Invalid or excessive IR coefficients.")?;
    let samples: Result<Vec<_>, _> = array
        .iter()
        .map(|v| {
            v.as_f64()
                .filter(|v| v.is_finite() && v.abs() <= 1e6)
                .ok_or("Invalid IR coefficient.")
        })
        .collect();
    Impulse::new(rate, channels, &samples?)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "profile_json_tests.rs"]
mod tests;

fn json_value(text: &str) -> Result<Value, String> {
    if text.len() > MAX_PROFILE_BYTES {
        return Err("Playback profile exceeds its size budget.".into());
    }
    super::UniqueProfileJson::parse(text).map_err(|e| format!("Invalid playback profile JSON: {e}"))
}
