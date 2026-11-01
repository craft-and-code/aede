//! One portable source-channel profile codec, shared by server and every native consumer.
use crate::dsp::{
    ChannelLayout,
    multichannel::{Channel, Profile},
};
use serde_json::{Value, json};
use std::sync::Arc;
fn object<'a>(v: &'a Value, keys: &[&str]) -> Result<&'a serde_json::Map<String, Value>, String> {
    let o = v.as_object().ok_or("Invalid source-channel profile.")?;
    if o.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err("Unknown source-channel setting.".into());
    }
    Ok(o)
}
fn number(v: &Value, lo: f64, hi: f64) -> Result<f32, String> {
    v.as_f64()
        .filter(|v| v.is_finite() && (lo..=hi).contains(v))
        .map(|v| v as f32)
        .ok_or("Invalid source-channel value.".into())
}
pub fn parse(v: Option<&Value>) -> Result<Option<Arc<Profile>>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    object(
        v,
        &["version", "enabled", "layout_mask", "matrix", "channels"],
    )?;
    if v["version"] != 1 {
        return Err("Unsupported source-channel profile.".into());
    }
    let mask = v["layout_mask"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or("Invalid speaker mask.")?;
    let layout = ChannelLayout::from_mask(mask).map_err(|e| e.to_string())?;
    let rows = v["matrix"].as_array().ok_or("Missing routing matrix.")?;
    let input = v["channels"].as_array().ok_or("Missing source channels.")?;
    if input.len() != usize::from(layout.channels())
        || !(1..=8).contains(&input.len())
        || rows.len() != input.len()
    {
        return Err("Invalid routing dimensions.".into());
    }
    let mut channels = Vec::new();
    for c in input {
        object(
            c,
            &["gain_db", "inverted", "delay_ms", "equalizer", "impulse"],
        )?;
        channels.push(Channel {
            gain_db: number(&c["gain_db"], -48., 12.)?,
            inverted: c["inverted"].as_bool().ok_or("Invalid polarity.")?,
            delay_ms: number(&c["delay_ms"], 0., 250.)?,
            equalizer: super::equalizer_json::parse(c.get("equalizer"))?,
            impulse: match c.get("impulse") {
                None | Some(Value::Null) => None,
                Some(ir) => Some(super::profile_json::read_impulse(ir)?),
            },
        });
    }
    let matrix = rows
        .iter()
        .map(|row| {
            let row = row
                .as_array()
                .filter(|r| r.len() == input.len())
                .ok_or("Invalid routing row.")?;
            row.iter()
                .map(|v| number(v, -2., 2.))
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, String>>()?;
    let profile = Profile {
        enabled: v["enabled"]
            .as_bool()
            .ok_or("Invalid source-channel activation.")?,
        layout,
        channels,
        matrix,
    };
    profile.validate_controls().map_err(|e| e.to_string())?;
    Ok(Some(Arc::new(profile)))
}
pub fn value(p: &Profile) -> Result<Value, String> {
    let mut channels = Vec::new();
    for c in &p.channels {
        let impulse=c.impulse.as_ref().map(|ir|json!({"sample_rate":ir.sample_rate(),"channels":ir.channels(),"samples":ir.coefficients().iter().flat_map(|f|f[..ir.channels()].iter().copied()).collect::<Vec<_>>()}));
        channels.push(json!({"gain_db":c.gain_db,"inverted":c.inverted,"delay_ms":c.delay_ms,"equalizer":super::equalizer_json::value(&c.equalizer),"impulse":impulse}));
    }
    Ok(
        json!({"version":1,"enabled":p.enabled,"layout_mask":p.layout.mask(),"matrix":p.matrix,"channels":channels}),
    )
}

pub(super) fn view(profile: Option<&Profile>) -> Result<Value, String> {
    let mut result = profile.map(value).transpose()?.unwrap_or(Value::Null);
    if let Some(channels) = result.get_mut("channels").and_then(Value::as_array_mut) {
        for c in channels {
            c["has_impulse"] = json!(!c["impulse"].is_null());
            c.as_object_mut()
                .ok_or("Invalid channel projection.")?
                .remove("impulse");
        }
    }
    let layouts = [
        1_u32, 3, 0xb, 7, 15, 0x33, 0x603, 0x107, 0x37, 0x3f, 0x607, 0x60f, 0x70f, 0x63f,
    ]
    .into_iter()
    .map(|mask| {
        let l = ChannelLayout::Mask(mask);
        json!({"mask":mask,"name":l.name()})
    })
    .collect::<Vec<_>>();
    let roles = profile.and_then(|p| p.layout.mask()).map(|mask| {
        (0..32)
            .filter(|b| mask & (1 << b) != 0)
            .map(|b| match b {
                0 => "FL",
                1 => "FR",
                2 => "FC",
                3 => "LFE",
                4 => "BL",
                5 => "BR",
                6 => "FLC",
                7 => "FRC",
                8 => "BC",
                9 => "SL",
                10 => "SR",
                _ => "?",
            })
            .collect::<Vec<_>>()
    });
    Ok(
        json!({"profile":result,"layouts":layouts,"roles":roles,"limits":{"gain_db":[-48,12],"delay_ms":[0,250],"routing":[-2,2]}}),
    )
}
pub(super) fn patch(
    profile: &super::PlaybackProfile,
    v: &Value,
) -> Result<super::PlaybackProfile, String> {
    object(
        v,
        &[
            "action",
            "sample_rate",
            "settings",
            "channel",
            "channel_settings",
        ],
    )?;
    let mut result = value(
        profile
            .pre_downmix
            .as_deref()
            .ok_or("Choose a source layout first.")?,
    )?;
    if let Some(settings) = v.get("settings") {
        for (k, v) in object(settings, &["enabled", "matrix"])? {
            result[k] = v.clone();
        }
    }
    if let Some(settings) = v.get("channel_settings") {
        let channel = v["channel"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n < result["channels"].as_array().map_or(0, Vec::len))
            .ok_or("Invalid source channel.")?;
        for (k, v) in object(
            settings,
            &["gain_db", "inverted", "delay_ms", "equalizer", "impulse"],
        )? {
            result["channels"][channel][k] = v.clone();
        }
    } else if v.get("channel").is_some() {
        return Err("Missing source channel settings.".into());
    }
    let mut next = profile.clone();
    next.pre_downmix = parse(Some(&result))?;
    next.validate()?;
    Ok(next)
}
