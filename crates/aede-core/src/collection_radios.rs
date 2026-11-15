//! Public directory identities, not audio URLs or credentials.
use serde::{Deserialize, Serialize};
/// Public station snapshot admitted only through an explicit manual collection edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionRadio {
    /// Radio Browser station identity, resolved afresh at playback.
    pub uuid: String,
    /// Display name captured when explicitly added.
    pub name: String,
    /// Country name from the public directory.
    pub country: String,
    /// Optional ISO alpha-2 directory code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    /// Public genre labels.
    pub tags: String,
    /// Informative directory codec label.
    pub codec: String,
    /// Informative bitrate in kilobits per second.
    pub bitrate: u32,
    /// Optional public logo address; never fetched by the catalogue engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}
/// Validate a Radio Browser station identifier without resolving its stream.
pub fn validate_uuid(uuid: &str) -> Result<(), String> {
    if uuid.len() != 36
        || !uuid.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err("Invalid collection radio identity.".into());
    }
    Ok(())
}
impl CollectionRadio {
    pub(super) fn validate(&self) -> Result<(), String> {
        validate_uuid(&self.uuid)?;
        if self.name.trim().is_empty()
            || [&self.name, &self.country, &self.tags, &self.codec]
                .iter()
                .any(|s| s.len() > 4096 || s.chars().any(char::is_control))
            || self
                .country_code
                .as_ref()
                .is_some_and(|v| v.len() != 2 || !v.bytes().all(|b| b.is_ascii_uppercase()))
            || self.image.as_ref().is_some_and(|v| {
                v.len() > 2048
                    || v.chars().any(char::is_control)
                    || !(v.starts_with("https://") || v.starts_with("http://"))
            })
        {
            return Err("Invalid collection radio snapshot.".into());
        }
        Ok(())
    }
}
