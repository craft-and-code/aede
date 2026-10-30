//! Bounded portable provenance, shared by profile and preset import/export.
use super::{AutoEqOrigin, CorrectionMetadata, PlaybackProfile, equalizer_json};
use serde_json::{Value, json};
use std::sync::Arc;
fn object<'a>(
    value: &'a Value,
    keys: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let obj = value.as_object().ok_or("Invalid correction document.")?;
    if obj.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err("Unknown correction field.".into());
    }
    Ok(obj)
}
pub(super) fn metadata(value: Option<&Value>) -> Result<CorrectionMetadata, String> {
    let Some(value) = value else {
        return Ok(Default::default());
    };
    object(
        value,
        &[
            "name",
            "headphone",
            "measurement_source",
            "target",
            "source_url",
            "data_version",
            "notes",
        ],
    )?;
    let field = |key| {
        value
            .get(key)
            .filter(|v| !v.is_null())
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or("Invalid correction attribution.")
            })
            .transpose()
    };
    let notes = match value.get("notes") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or("Invalid correction comments.")?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or("Invalid correction comment.")
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    let result = CorrectionMetadata {
        name: field("name")?,
        headphone: field("headphone")?,
        measurement_source: field("measurement_source")?,
        target: field("target")?,
        source_url: field("source_url")?,
        data_version: field("data_version")?,
        notes,
    };
    result.validate()?;
    Ok(result)
}
pub(super) fn parse(value: Option<&Value>) -> Result<[Option<Arc<AutoEqOrigin>>; 2], String> {
    let Some(value) = value else {
        return Ok(Default::default());
    };
    let values = value
        .as_array()
        .filter(|v| v.len() == 2)
        .ok_or("Correction provenance requires two channel slots.")?;
    let mut out = std::array::from_fn(|_| None);
    for (slot, value) in out.iter_mut().zip(values) {
        if value.is_null() {
            continue;
        }
        object(value, &["format", "metadata", "baseline", "user_edited"])?;
        if value["format"] != "autoeq-parametric-v1"
            || value.get("user_edited").is_some_and(|v| !v.is_boolean())
        {
            return Err("Unsupported correction provenance.".into());
        }
        let baseline = &value["baseline"];
        object(baseline, &["preamp", "bands", "linked"])?;
        let bands = baseline["bands"]
            .as_array()
            .ok_or("Missing correction baseline.")?;
        let parsed = equalizer_json::parse(Some(
            &json!({"enabled":true,"band_count":bands.len(),"bands":bands}),
        ))?;
        let preamp = baseline["preamp"]
            .as_f64()
            .filter(|n| {
                n.is_finite()
                    && (super::PREAMP_DB_LIMITS[0]..=super::PREAMP_DB_LIMITS[1]).contains(n)
            })
            .ok_or("Invalid correction preamp.")? as f32;
        let linked = baseline["linked"]
            .as_bool()
            .ok_or("Invalid correction channel policy.")?;
        let origin = AutoEqOrigin {
            metadata: metadata(value.get("metadata"))?,
            preamp,
            bands: parsed.bands,
            linked,
        };
        origin.validate()?;
        *slot = Some(Arc::new(origin));
    }
    Ok(out)
}
pub(super) fn value(profile: &PlaybackProfile) -> Value {
    json!(profile.corrections.iter().enumerate().map(|(channel,origin)|origin.as_ref().map(|o|json!({"format":"autoeq-parametric-v1","metadata":{"name":o.metadata.name,"headphone":o.metadata.headphone,"measurement_source":o.metadata.measurement_source,"target":o.metadata.target,"source_url":o.metadata.source_url,"data_version":o.metadata.data_version,"notes":o.metadata.notes},"baseline":{"preamp":o.preamp,"linked":o.linked,"bands":o.bands.iter().map(equalizer_json::band_value).collect::<Vec<_>>()},"user_edited":o.user_edited(profile,channel)})).unwrap_or(Value::Null)).collect::<Vec<_>>())
}
