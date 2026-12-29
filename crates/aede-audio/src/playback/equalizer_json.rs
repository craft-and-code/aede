//! JSON transport for the shared equalizer; no filter mathematics lives here.
use crate::dsp::equalizer::{Band, EqualizerProfile, GraphicGains, MAX_BANDS, Mode};
use serde_json::{Value, json};
pub(crate) fn parse(value: Option<&Value>) -> Result<EqualizerProfile, String> {
    parse_channel(value, true)
}
fn parse_channel(value: Option<&Value>, allow_right: bool) -> Result<EqualizerProfile, String> {
    let Some(value) = value else {
        return Ok(EqualizerProfile::default());
    };
    let object = value.as_object().ok_or("Invalid parametric equalizer.")?;
    if object.keys().any(|k| {
        ![
            "enabled",
            "bypassed",
            "band_count",
            "bands",
            "mode",
            "graphic",
            "channels_linked",
            "right",
        ]
        .contains(&k.as_str())
    }) {
        return Err("Unknown equalizer setting.".into());
    }
    let enabled = value["enabled"]
        .as_bool()
        .ok_or("Invalid equalizer activation.")?;
    let bypassed = object
        .get("bypassed")
        .map(|value| value.as_bool().ok_or("Invalid equalizer channel bypass."))
        .transpose()?
        .unwrap_or(false);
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
    let mode = match value.get("mode") {
        None => Mode::Parametric,
        Some(value) => Mode::ALL
            .into_iter()
            .find(|m| Some(m.as_str()) == value.as_str())
            .ok_or("Invalid equalizer mode.")?,
    };
    let mut graphic = GraphicGains::default();
    if let Some(value) = value.get("graphic") {
        let obj = value.as_object().ok_or("Invalid graphic equalizer.")?;
        if obj
            .keys()
            .any(|k| !["octave", "two_thirds", "third"].contains(&k.as_str()))
        {
            return Err("Unknown graphic equalizer setting.".into());
        }
        read_gains(value.get("octave"), &mut graphic.octave)?;
        read_gains(value.get("two_thirds"), &mut graphic.two_thirds)?;
        read_gains(value.get("third"), &mut graphic.third)?;
    }
    let channels_linked = value
        .get("channels_linked")
        .map(|v| v.as_bool().ok_or("Invalid equalizer channel link."))
        .transpose()?
        .unwrap_or(true);
    let right = match value.get("right") {
        None | Some(Value::Null) => None,
        Some(v) if allow_right => Some(Box::new(parse_channel(Some(v), false)?)),
        _ => return Err("Nested right equalizer is invalid.".into()),
    };
    let profile = EqualizerProfile {
        enabled,
        bypassed,
        band_count,
        bands,
        mode,
        graphic,
        channels_linked,
        right,
    };
    profile.validate().map_err(|e| e.to_string())?;
    Ok(profile)
}
fn read_gains(value: Option<&Value>, gains: &mut [f64]) -> Result<(), String> {
    let Some(value) = value else { return Ok(()) };
    let values = value
        .as_array()
        .filter(|v| v.len() == gains.len())
        .ok_or("Invalid graphic equalizer gains.")?;
    for (out, value) in gains.iter_mut().zip(values) {
        *out = value
            .as_f64()
            .filter(|v| {
                v.is_finite()
                    && (crate::dsp::equalizer::GAIN_DB_LIMITS[0]
                        ..=crate::dsp::equalizer::GAIN_DB_LIMITS[1])
                        .contains(v)
            })
            .ok_or("Invalid graphic equalizer gain.")?;
    }
    Ok(())
}
pub(crate) fn band_value(b: &Band) -> Value {
    json!({"enabled":b.enabled,"kind":b.kind.as_str(),"frequency_hz":b.frequency_hz,"gain_db":b.gain_db,"q":b.q})
}
pub(crate) fn legacy_value(profile: &EqualizerProfile) -> Value {
    json!({"enabled":profile.enabled,"band_count":profile.band_count,"bands":profile.bands.iter().map(band_value).collect::<Vec<_>>()})
}
pub(crate) fn value(profile: &EqualizerProfile) -> Value {
    let mut out = legacy_value(profile);
    if profile.bypassed {
        out["bypassed"] = json!(true);
    }
    out["mode"] = json!(profile.mode.as_str());
    out["graphic"] = json!({"octave":profile.graphic.octave,"two_thirds":profile.graphic.two_thirds,"third":profile.graphic.third});
    out["channels_linked"] = json!(profile.channels_linked);
    out["right"] = profile.right.as_deref().map(value).unwrap_or(Value::Null);
    out
}
#[cfg(test)]
#[path = "equalizer_json_tests.rs"]
mod tests;
