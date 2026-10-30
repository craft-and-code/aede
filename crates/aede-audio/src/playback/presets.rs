//! Whole-profile library adapter: storage cannot define or copy DSP semantics.
use super::PlaybackProfile;
use aede_presets::{Codec, Template};
use serde_json::{Value, json};
use std::path::PathBuf;
/// Largest portable named preset or operation.
pub const MAX_PRESET_DOCUMENT_BYTES: usize = aede_presets::MAX_DOCUMENT_BYTES;
const CODEC: Codec = Codec {
    canonical,
    templates,
};
fn canonical(value: &Value) -> Result<Value, String> {
    PlaybackProfile::parse(value)?.document()
}
fn templates() -> Result<Vec<Template>, String> {
    let neutral = PlaybackProfile::neutral();
    let mut protected = neutral.clone();
    protected.effects.ceiling_db = Some(-1.);
    Ok(vec![
        Template {
            id: "builtin-neutral",
            name: "Neutral",
            profile: neutral.document()?,
        },
        Template {
            id: "builtin-protected",
            name: "Peak protection",
            profile: protected.document()?,
        },
    ])
}
/// Shared local-user library, independent of renderer transport and remote accounts.
pub struct PresetStore(aede_presets::Store);
impl PresetStore {
    /// Construct without accessing disk; useful for explicitly isolated application/test scopes.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self(aede_presets::Store::at(root, CODEC))
    }
    /// The same private local-user directory in all applications.
    pub fn shared() -> Result<Self, String> {
        Ok(Self(aede_presets::Store::shared(CODEC)?))
    }
    /// One bounded operation; mutations require the listed revision and never open audio.
    pub fn execute(&self, request: &str) -> Result<String, String> {
        self.0.execute(request)
    }
    /// Resolve a complete profile for the ordinary shared playback path.
    pub fn profile(&self, id: &str) -> Result<PlaybackProfile, String> {
        let result = self.execute(&json!({"action":"profile","id":id}).to_string())?;
        let value: Value = serde_json::from_str(&result).map_err(|e| e.to_string())?;
        PlaybackProfile::parse(&value["profile"])
    }
}
#[cfg(test)]
#[path = "presets_tests.rs"]
mod tests;
