//! Strict optional advanced controls; hosts pass opaque profiles rather than reimplement bounds.
use crate::dsp::effects::{CUTOFF_HZ_LIMITS, CrossfeedConfig, DIRECT_DB_LIMITS, FEED_DB_LIMITS};
use serde_json::{Value, json};
pub(super) fn config(value: Option<&Value>) -> Result<CrossfeedConfig, String> {
    let Some(value) = value else {
        return Ok(CrossfeedConfig::default());
    };
    let object = value
        .as_object()
        .ok_or("Invalid crossfeed configuration.")?;
    if object
        .keys()
        .any(|k| !["cutoff_hz", "feed_db", "direct_db"].contains(&k.as_str()))
    {
        return Err("Unknown crossfeed control.".into());
    }
    let number = |key: &str, limits: [f64; 2]| {
        value[key]
            .as_f64()
            .filter(|v| v.is_finite() && (limits[0]..=limits[1]).contains(v))
            .map(|v| v as f32)
            .ok_or_else(|| format!("Invalid crossfeed {key}."))
    };
    Ok(CrossfeedConfig {
        cutoff_hz: number("cutoff_hz", CUTOFF_HZ_LIMITS)?,
        feed_db: number("feed_db", FEED_DB_LIMITS)?,
        direct_db: if value["direct_db"].is_null() {
            None
        } else {
            Some(number("direct_db", DIRECT_DB_LIMITS)?)
        },
    })
}
pub(super) fn value(config: CrossfeedConfig) -> Value {
    json!({"cutoff_hz":config.cutoff_hz,"feed_db":config.feed_db,"direct_db":config.direct_db})
}
