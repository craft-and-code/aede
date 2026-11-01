//! Strict optional advanced controls; hosts pass opaque profiles rather than reimplement bounds.
use crate::dsp::effects::{
    CUTOFF_HZ_LIMITS, CrossfeedConfig, DELAY_US_LIMITS, DIRECT_DB_LIMITS, FEED_DB_LIMITS,
    SLOPES_DB_OCT,
};
use serde_json::{Value, json};
pub(super) fn config(value: Option<&Value>) -> Result<CrossfeedConfig, String> {
    let Some(value) = value else {
        return Ok(CrossfeedConfig::default());
    };
    let object = value
        .as_object()
        .ok_or("Invalid crossfeed configuration.")?;
    if object.keys().any(|k| {
        ![
            "cutoff_hz",
            "feed_db",
            "direct_db",
            "delay_us",
            "slope_db_oct",
        ]
        .contains(&k.as_str())
    }) {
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
        delay_us: if value.get("delay_us").is_some() {
            number("delay_us", DELAY_US_LIMITS)?
        } else {
            0.
        },
        slope_db_oct: match value.get("slope_db_oct") {
            None => 6,
            Some(v) => v
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .filter(|v| SLOPES_DB_OCT.contains(v))
                .ok_or("Invalid crossfeed slope.")?,
        },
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
    json!({"cutoff_hz":config.cutoff_hz,"feed_db":config.feed_db,"direct_db":config.direct_db,"delay_us":config.delay_us,"slope_db_oct":config.slope_db_oct})
}
