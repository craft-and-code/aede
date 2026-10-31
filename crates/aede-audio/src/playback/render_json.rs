//! One optional renderer-settings codec; numeric policy stays in RenderSettings.
use super::{BUFFER_MS_LIMITS, RenderSettings, TARGET_LUFS_LIMITS};
use crate::dsp::ResamplingQuality;
use serde_json::{Value, json};
pub(super) fn value(v: RenderSettings) -> Value {
    json!({"target_lufs":v.target_lufs,"output_rate":v.output_rate,"quality":v.quality.as_str(),"buffer_ms":v.buffer_ms})
}
pub(super) fn parse(v: Option<&Value>) -> Result<RenderSettings, String> {
    let Some(v) = v else {
        return Ok(Default::default());
    };
    let o = v.as_object().ok_or("Invalid renderer settings.")?;
    if o.keys()
        .any(|k| !["target_lufs", "output_rate", "quality", "buffer_ms"].contains(&k.as_str()))
    {
        return Err("Unknown renderer setting.".into());
    }
    let defaults = RenderSettings::default();
    let target_lufs = v
        .get("target_lufs")
        .map(|v| {
            v.as_f64()
                .filter(|n| {
                    n.is_finite() && (TARGET_LUFS_LIMITS[0]..=TARGET_LUFS_LIMITS[1]).contains(n)
                })
                .map(|n| n as f32)
                .ok_or("Invalid loudness target.")
        })
        .transpose()?
        .unwrap_or(defaults.target_lufs);
    let output_rate = v
        .get("output_rate")
        .filter(|v| !v.is_null())
        .map(|v| {
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("Invalid output rate.")
        })
        .transpose()?;
    let quality = match v.get("quality") {
        None => defaults.quality,
        Some(v) => ResamplingQuality::ALL
            .into_iter()
            .find(|q| Some(q.as_str()) == v.as_str())
            .ok_or("Unsupported resampling quality.")?,
    };
    let buffer_ms = v
        .get("buffer_ms")
        .map(|v| {
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (BUFFER_MS_LIMITS[0]..=BUFFER_MS_LIMITS[1]).contains(n))
                .ok_or("Invalid output buffer.")
        })
        .transpose()?
        .unwrap_or(defaults.buffer_ms);
    let settings = RenderSettings {
        target_lufs,
        output_rate,
        quality,
        buffer_ms,
    };
    settings.validate()?;
    Ok(settings)
}
