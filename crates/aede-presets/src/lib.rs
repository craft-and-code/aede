//! Renderer-owned DSP presets, shared by local clients without a catalogue or account.
//!
//! One optional-profile codec owns DSP validation. This crate adds named portable
//! records, optimistic library revisions and private, atomic local persistence.
//! No command opens audio, changes a running player or contacts a service.
mod library;
mod store;
mod unique_json;
pub use unique_json::UniqueJson;
/// Largest canonical profile, including inline resources.
pub const MAX_PROFILE_BYTES: usize = 4 * 1024 * 1024;
/// The audio owner supplies the sole DSP codec and its read-only templates.
#[derive(Clone, Copy)]
pub struct Codec {
    /// Validate and canonicalize a complete profile.
    pub canonical: fn(&Value) -> Result<Value, String>,
    /// Obtain versioned templates without file or network access.
    pub templates: fn() -> Result<Vec<Template>, String>,
}
/// A read-only template supplied by the profile owner.
pub struct Template {
    /// Stable template ID, outside the user ID namespace.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Complete canonical profile.
    pub profile: Value,
}
use serde_json::{Value, json};
pub use store::{DocumentStore, Store, default_directory};
/// Largest complete library on disk; individual profiles retain their own bound.
pub const MAX_LIBRARY_BYTES: usize = 32 * 1024 * 1024;
/// Largest portable preset or operation, including its embedded profile.
pub const MAX_DOCUMENT_BYTES: usize = MAX_PROFILE_BYTES + 16 * 1024;
const MAX_ENTRIES: usize = 128;
const MAX_INTEGER: u64 = (1 << 53) - 1;

fn object<'a>(
    value: &'a Value,
    allowed: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let value = value.as_object().ok_or("Expected a preset object.")?;
    if value.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("Unknown preset field.".into());
    }
    Ok(value)
}
fn text(value: &Value, key: &str, max: usize) -> Result<String, String> {
    value[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control))
        .map(|s| s.trim().to_owned())
        .ok_or_else(|| format!("Invalid preset {key}."))
}
fn number(value: &Value, key: &str) -> Result<u64, String> {
    value[key]
        .as_u64()
        .filter(|v| *v <= MAX_INTEGER)
        .ok_or_else(|| format!("Invalid preset {key}."))
}
fn profile(value: &Value, codec: Codec) -> Result<Value, String> {
    if value.to_string().len() > MAX_PROFILE_BYTES {
        return Err("Preset profile exceeds 4 MiB.".into());
    }
    (codec.canonical)(value)
}
fn parse(text: &str, limit: usize) -> Result<Value, String> {
    if text.len() > limit {
        return Err("Preset document exceeds its size limit.".into());
    }
    UniqueJson::parse(text).map_err(|e| format!("Invalid preset JSON: {e}"))
}
fn version(value: &Value) -> Result<(), String> {
    if value["version"].as_u64() != Some(1) {
        return Err("Unsupported preset version.".into());
    }
    Ok(())
}
#[derive(Clone)]
struct Preset {
    id: String,
    name: String,
    profile: Value,
    source: Option<String>,
}
impl Preset {
    fn portable(&self) -> Value {
        json!({"version":1,"format":"aede-dsp-preset","name":self.name,"profile":self.profile,"source":self.source})
    }
    fn imported(value: &Value, codec: Codec) -> Result<Self, String> {
        object(value, &["version", "format", "name", "profile", "source"])?;
        version(value)?;
        if value["format"].as_str() != Some("aede-dsp-preset") {
            return Err("Unsupported preset format.".into());
        }
        let source = if value.get("source").is_none_or(Value::is_null) {
            None
        } else {
            Some(text(value, "source", 2048)?)
        };
        Ok(Self {
            id: String::new(),
            name: text(value, "name", 120)?,
            profile: profile(&value["profile"], codec)?,
            source,
        })
    }
}
fn builtins(codec: Codec) -> Result<Vec<Preset>, String> {
    (codec.templates)()?
        .into_iter()
        .map(|template| {
            Ok(Preset {
                id: template.id.into(),
                name: template.name.into(),
                profile: profile(&template.profile, codec)?,
                source: None,
            })
        })
        .collect()
}
