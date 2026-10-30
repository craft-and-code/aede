//! JSON transport for the shared equalizer; no filter mathematics lives here.
use crate::dsp::equalizer::{Band, EqualizerProfile, MAX_BANDS};
use serde_json::{Value, json};
pub(crate) fn parse(value: Option<&Value>) -> Result<EqualizerProfile, String> {
    let Some(value) = value else {
        return Ok(EqualizerProfile::default());
    };
    let object = value.as_object().ok_or("Invalid parametric equalizer.")?;
    if object
        .keys()
        .any(|k| !["enabled", "band_count", "bands"].contains(&k.as_str()))
    {
        return Err("Unknown equalizer setting.".into());
    }
    let enabled = value["enabled"]
        .as_bool()
        .ok_or("Invalid equalizer activation.")?;
    let band_count = value["band_count"]
        .as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .filter(|v| (1..=MAX_BANDS).contains(v))
        .ok_or("Invalid equalizer band count.")?;
    let array = value["bands"]
        .as_array()
        .filter(|a| a.len() >= band_count && a.len() <= MAX_BANDS)
        .ok_or("Invalid equalizer bands.")?;
    let mut bands = Vec::with_capacity(array.len());
    for band in array {
        let object = band.as_object().ok_or("Invalid equalizer band.")?;
        if object
            .keys()
            .any(|k| !["enabled", "kind", "frequency_hz", "gain_db", "q"].contains(&k.as_str()))
        {
            return Err("Unknown equalizer band setting.".into());
        }
        let number = |key: &str| {
            band[key]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| "Invalid equalizer band value.".to_string())
        };
        let enabled = band["enabled"]
            .as_bool()
            .ok_or("Invalid equalizer band activation.")?;
        let kind = band["kind"]
            .as_str()
            .ok_or("Invalid equalizer filter type.")?
            .parse()
            .map_err(|_| "Invalid equalizer filter type.")?;
        let mut parsed = Band::new(
            kind,
            number("frequency_hz")?,
            number("gain_db")?,
            number("q")?,
        )
        .map_err(|e| e.to_string())?;
        parsed.enabled = enabled;
        bands.push(parsed);
    }
    let profile = EqualizerProfile {
        enabled,
        band_count,
        bands,
    };
    profile.validate().map_err(|e| e.to_string())?;
    Ok(profile)
}
pub(crate) fn value(profile: &EqualizerProfile) -> Value {
    json!({"enabled":profile.enabled,"band_count":profile.band_count,"bands":profile.bands.iter().map(|b|json!({"enabled":b.enabled,"kind":b.kind.as_str(),"frequency_hz":b.frequency_hz,"gain_db":b.gain_db,"q":b.q})).collect::<Vec<_>>()})
}

#[cfg(test)]
#[path = "equalizer_json_tests.rs"]
mod tests;
