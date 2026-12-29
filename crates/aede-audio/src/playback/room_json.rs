//! Portable room evidence and deterministic preview; no capture or filesystem access here.
use super::{PlaybackProfile, equalizer_json};
use crate::dsp::{
    equalizer::EqualizerProfile,
    room::{METHOD, Measurement, Point, Target, design},
};
use serde_json::{Value, json};
use std::sync::Arc;
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub measurement: Measurement,
    pub target: Target,
    pub sample_rate: u32,
    pub source: String,
    pub baseline: EqualizerProfile,
}
impl Origin {
    pub fn validate(&self) -> Result<(), String> {
        self.target
            .validate(self.sample_rate)
            .map_err(|e| e.to_string())?;
        if self.source.is_empty() || self.source.len() > 256 {
            return Err("Invalid room measurement source.".into());
        }
        if !self.baseline.channels_linked
            || self.baseline.right.is_some()
            || !self.baseline.channel_enabled(0)
        {
            return Err("Invalid room baseline channels.".into());
        }
        self.baseline.validate().map_err(|e| e.to_string())
    }
}
fn object<'a>(v: &'a Value, keys: &[&str]) -> Result<&'a serde_json::Map<String, Value>, String> {
    let o = v.as_object().ok_or("Invalid room correction.")?;
    if o.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err("Unknown room correction field.".into());
    }
    Ok(o)
}
fn target(v: &Value) -> Result<Target, String> {
    object(
        v,
        &[
            "low_hz",
            "high_hz",
            "tilt_db_octave",
            "max_boost_db",
            "max_cut_db",
            "bands",
            "smoothing_octaves",
        ],
    )?;
    let n = |key| {
        v[key]
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or("Invalid room target value.".to_string())
    };
    Ok(Target {
        low_hz: n("low_hz")?,
        high_hz: n("high_hz")?,
        tilt_db_octave: n("tilt_db_octave")?,
        max_boost_db: n("max_boost_db")?,
        max_cut_db: n("max_cut_db")?,
        bands: v["bands"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Invalid correction band count.")?,
        smoothing_octaves: n("smoothing_octaves")?,
    })
}
fn target_value(t: Target) -> Value {
    json!({"low_hz":t.low_hz,"high_hz":t.high_hz,"tilt_db_octave":t.tilt_db_octave,"max_boost_db":t.max_boost_db,"max_cut_db":t.max_cut_db,"bands":t.bands,"smoothing_octaves":t.smoothing_octaves})
}
pub(super) fn value(origins: &[Option<Arc<Origin>>; 2]) -> Value {
    json!(origins.iter().map(|o|o.as_ref().map(|o|json!({"method":METHOD,"points":o.measurement.points().iter().map(|p|[p.hz,p.db]).collect::<Vec<_>>(),"target":target_value(o.target),"sample_rate":o.sample_rate,"source":o.source,"equalizer":equalizer_json::value(&o.baseline)}))).collect::<Vec<_>>())
}
pub(super) fn parse(v: Option<&Value>) -> Result<[Option<Arc<Origin>>; 2], String> {
    let Some(v) = v else {
        return Ok(Default::default());
    };
    let a = v
        .as_array()
        .filter(|v| v.len() == 2)
        .ok_or("Invalid room correction channels.")?;
    let mut result: [Option<Arc<Origin>>; 2] = Default::default();
    for (i, v) in a.iter().enumerate() {
        if v.is_null() {
            continue;
        }
        object(
            v,
            &[
                "method",
                "points",
                "target",
                "sample_rate",
                "source",
                "equalizer",
            ],
        )?;
        if v["method"] != METHOD {
            return Err("Unsupported room correction method.".into());
        }
        let points = v["points"]
            .as_array()
            .filter(|p| p.len() <= crate::dsp::room::MAX_POINTS)
            .ok_or("Invalid room points.")?
            .iter()
            .map(|p| {
                let p = p
                    .as_array()
                    .filter(|p| p.len() == 2)
                    .ok_or("Invalid measurement point.")?;
                Ok(Point {
                    hz: p[0].as_f64().ok_or("Invalid Hz.")?,
                    db: p[1].as_f64().ok_or("Invalid magnitude.")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let o = Origin {
            measurement: Measurement::new(points).map_err(|e| e.to_string())?,
            target: target(&v["target"])?,
            sample_rate: v["sample_rate"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("Invalid room sample rate.")?,
            source: v["source"].as_str().ok_or("Invalid room source.")?.into(),
            baseline: equalizer_json::parse(v.get("equalizer"))?,
        };
        o.validate()?;
        result[i] = Some(Arc::new(o));
    }
    Ok(result)
}
pub(super) fn operation(profile: &PlaybackProfile, v: &Value, rate: u32) -> Result<Value, String> {
    object(
        v,
        &[
            "action",
            "sample_rate",
            "channel",
            "text",
            "target",
            "source",
            "combine_impulse",
        ],
    )?;
    let channel = v["channel"]
        .as_u64()
        .and_then(|c| usize::try_from(c).ok())
        .filter(|c| *c <= 1)
        .ok_or("Invalid output correction channel.")?;
    if v.get("combine_impulse").is_some_and(|v| !v.is_boolean()) {
        return Err("Invalid convolution consent.".into());
    }
    if profile.effects.impulse.is_some() && v["combine_impulse"] != true {
        return Err(
            "Confirm combining room correction with the existing convolution filter.".into(),
        );
    }
    let measurement = Measurement::parse(v["text"].as_str().ok_or("Missing room measurement.")?)
        .map_err(|e| e.to_string())?;
    let target = target(&v["target"])?;
    let result = design(&measurement, target, rate).map_err(|e| e.to_string())?;
    let source = v["source"]
        .as_str()
        .ok_or("Missing measurement source.")?
        .to_owned();
    let origin = Arc::new(Origin {
        measurement,
        target,
        sample_rate: rate,
        source,
        baseline: result.equalizer.clone(),
    });
    origin.validate()?;
    let mut next = profile.clone();
    let eq = &mut next.effects.equalizer;
    let was_enabled = eq.enabled;
    // Keep the heard curve when unlinking active EQ, or the stored right curve
    // if the master was bypassed and a separate right curve already exists.
    if eq.right.is_none() || (eq.channels_linked && was_enabled) {
        let mut right = eq.clone();
        // The root owns the global bypass. The detached channel must be enabled.
        right.enabled = true;
        right.right = None;
        right.channels_linked = true;
        eq.right = Some(Box::new(right));
        next.corrections[1] = next.corrections[0].clone();
    }
    eq.channels_linked = false;
    eq.enabled = true;
    if channel == 0 {
        let mut right = eq.right.take();
        if let Some(right) = &mut right {
            right.bypassed |= !was_enabled;
        }
        *eq = result.equalizer;
        eq.channels_linked = false;
        eq.right = right;
    } else {
        eq.bypassed |= !was_enabled;
        eq.right = Some(Box::new(result.equalizer));
    }
    next.corrections[channel] = None;
    next.room_corrections[channel] = Some(origin);
    next.validate()?;
    Ok(
        json!({"version":1,"profile":next.document()?,"view":next.equalizer_view(rate)?,"room_preview":{"method":METHOD,"frequencies_hz":result.frequencies_hz,"measured_db":result.measured_db,"target_db":result.target_db,"predicted_db":result.predicted_db,"reference_db":result.reference_db,"excluded_boost_bins":result.excluded_boost_bins}}),
    )
}
pub(super) fn view(profile: &PlaybackProfile) -> Value {
    let origins=profile.room_corrections.iter().enumerate().map(|(i,o)|o.as_ref().map(|o|{
        let mut controls=profile.effects.equalizer.channel_settings(i).clone();
        controls.right=None;controls.channels_linked=true;controls.enabled=true;
        let edited=controls!=o.baseline || !profile.effects.equalizer.enabled || profile.effects.equalizer.channels_linked;
        json!({"method":METHOD,"source":o.source,"sample_rate":o.sample_rate,"user_edited":edited})
    })).collect::<Vec<_>>();
    json!(origins)
}

pub(super) fn controls() -> Value {
    json!({"method":METHOD,"target":target_value(Target::default()),"limits":{"low_hz":[20,500],"high_hz":[200,20000],"tilt_db_octave":[-3,3],"max_boost_db":[0,6],"max_cut_db":[0,18],"bands":[1,8],"smoothing_octaves":[1./24.,1.]}})
}
#[cfg(test)]
#[path = "room_json_tests.rs"]
mod tests;
