//! One extensible pure profile-operation boundary for every host and CLI.
use super::{PlaybackProfile, correction_json};
use crate::dsp::equalizer::{PointDirection, PointEdit};
use serde_json::{Value, json};
/// Bounded operation JSON, including two portable documents for an editor rebase.
pub const MAX_EDITOR_REQUEST_BYTES: usize = 2 * super::MAX_PROFILE_BYTES + 64 * 1024;
fn object<'a>(v: &'a Value, keys: &[&str]) -> Result<&'a serde_json::Map<String, Value>, String> {
    let o = v.as_object().ok_or("Invalid profile editor operation.")?;
    if o.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err("Unknown profile editor field.".into());
    }
    Ok(o)
}
fn index(v: &Value, key: &str) -> Result<usize, String> {
    v[key]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("Invalid editor {key}."))
}
fn flag(v: &Value, key: &str) -> Result<bool, String> {
    v.get(key)
        .map(|v| v.as_bool().ok_or_else(|| format!("Invalid editor {key}.")))
        .transpose()
        .map(|v| v.unwrap_or(false))
}
fn position(v: &Value) -> Result<PointEdit, String> {
    object(v, &["x", "y", "q_x", "q_right"])?;
    if v.get("q_x").is_some() || v.get("q_right").is_some() {
        if v.get("x").is_some() || v.get("y").is_some() {
            return Err("Width and centre edits are exclusive.".into());
        }
        return Ok(PointEdit::Width {
            x: v["q_x"]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or("Invalid Q endpoint.")?,
            right: v["q_right"].as_bool().ok_or("Missing Q side.")?,
        });
    }
    let coordinate = |key| {
        v.get(key)
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or("Invalid point coordinate.")
            })
            .transpose()
    };
    Ok(PointEdit::Position {
        x: coordinate("x")?,
        y: coordinate("y")?,
    })
}
impl PlaybackProfile {
    /// Route validation/export, response inspection or one pure edit through the same bridge.
    /// An operation returns `{version, profile, view}` and never mutates playback or a library.
    pub fn editor_reply(
        &self,
        response_rate: Option<u32>,
        request: Option<&str>,
    ) -> Result<String, String> {
        if response_rate.is_some() && request.is_some() {
            return Err("Choose profile inspection or an edit, not both.".into());
        }
        if let Some(request) = request {
            return Ok(self.editor_operation(request)?.to_string());
        }
        if let Some(rate) = response_rate {
            return Ok(self
                .equalizer_view(self.render.output_rate.unwrap_or(rate))?
                .to_string());
        }
        Ok(self.document()?.to_string())
    }
    /// Apply one bounded, strict operation to an immutable base and return its preview.
    ///
    /// `apply_edit` compares canonical `base` and `draft` documents, replacing only
    /// edited top-level fields on `self`. Unedited tone, routing and resources retain
    /// their current values; removal restores the field's validated default. Changed
    /// fields use the draft's value. This is a device-free transformation, not a
    /// playback command or an authorization to reopen an incompatible output.
    /// Its reply also includes the small `settings` projection for acknowledged UI
    /// controls, avoiding a later, potentially unrelated renderer snapshot.
    ///
    /// ```
    /// # fn main() -> Result<(), String> {
    /// use aede_audio::playback::PlaybackProfile;
    /// let base = PlaybackProfile::neutral();
    /// let mut draft = base.clone();
    /// draft.effects.equalizer.enabled = true;
    /// draft.effects.equalizer.bands[0].gain_db = 3.;
    /// let current = base.merge_json(r#"{"treble":-2}"#)?;
    /// let reply = current.editor_operation(&serde_json::json!({
    ///     "action":"apply_edit", "sample_rate":48000,
    ///     "base":base.document()?, "draft":draft.document()?
    /// }).to_string())?;
    /// assert_eq!(reply["settings"]["treble"], -2.);
    /// # Ok(())
    /// # }
    /// ```
    pub fn editor_operation(&self, request: &str) -> Result<Value, String> {
        if request.len() > MAX_EDITOR_REQUEST_BYTES {
            return Err("Profile editor request is too large.".into());
        }
        let value: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
        let rate = value["sample_rate"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("Invalid editor sample rate.")?;
        if value["action"] == "apply_edit" {
            object(&value, &["action", "sample_rate", "base", "draft"])?;
            let base = Self::parse(&value["base"])?.document()?;
            let draft = Self::parse(&value["draft"])?.document()?;
            let base = base.as_object().ok_or("Invalid editor baseline.")?;
            let draft = draft.as_object().ok_or("Invalid editor draft.")?;
            let mut current = self
                .document()?
                .as_object()
                .cloned()
                .ok_or("Invalid current profile.")?;
            // Canonical omissions mean default/bypass. Unedited controls come from
            // current intent, so an EQ draft cannot restore an older tone setting.
            for key in base.keys().chain(draft.keys()) {
                if base.get(key) != draft.get(key) {
                    if let Some(value) = draft.get(key) {
                        current.insert(key.clone(), value.clone());
                    } else {
                        current.remove(key);
                    }
                }
            }
            let next = Self::parse(&Value::Object(current))?;
            return Ok(
                json!({"version":1,"profile":next.document()?,"settings":next.value(),"view":next.equalizer_view(next.render.output_rate.unwrap_or(rate))?}),
            );
        }
        if value["action"] == "album_preamp" {
            object(&value, &["action", "sample_rate", "preamp"])?;
            let mut next = super::AlbumProfile::from_profile(self)?.profile();
            next.preamp = value["preamp"]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("Invalid album preamp.")? as f32;
            next.validate()?;
            return Ok(
                json!({"version":1,"profile":next.document()?,"view":next.equalizer_view(rate)?}),
            );
        }
        if value["action"] == "album_load" || value["action"] == "album_extract" {
            object(&value, &["action", "sample_rate", "document"])?;
            let album = if value["action"] == "album_load" {
                match value.get("document") {
                    Some(Value::Null) => super::AlbumProfile::from_profile(&Self::neutral())?,
                    Some(Value::String(text)) => super::AlbumProfile::parse(text)?,
                    _ => return Err("An explicit album document or null is required.".into()),
                }
            } else {
                if value.get("document").is_some() {
                    return Err("Album extraction uses the current profile.".into());
                }
                super::AlbumProfile::from_profile(self)?
            };
            let profile = album.profile();
            return Ok(
                json!({"version":1,"profile":profile.document()?,"album_document":album.document(),"view":profile.equalizer_view(rate)?}),
            );
        }
        let requested_rate = rate;
        let rate = self.render.output_rate.unwrap_or(rate);
        if value["action"] == "room_preview" {
            return super::room_json::operation(self, &value, rate);
        }
        if value["action"] == "pre_patch" {
            let next = super::pre_json::patch(self, &value)?;
            return Ok(
                json!({"version":1,"profile":next.document()?,"view":next.equalizer_view(rate)?}),
            );
        }
        if value["action"] == "pre_replace" {
            object(&value, &["action", "sample_rate", "profile"])?;
            let mut next = self.clone();
            let document = value
                .get("profile")
                .ok_or("Missing source profile; use null to remove it explicitly.")?;
            next.pre_downmix = super::pre_json::parse(Some(document))?;
            next.validate()?;
            return Ok(
                json!({"version":1,"profile":next.document()?,"view":next.equalizer_view(rate)?}),
            );
        }
        if value["action"] == "pre_setup" {
            object(&value, &["action", "sample_rate", "layout_mask"])?;
            let mask = value["layout_mask"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("Invalid source speaker mask.")?;
            let layout = crate::dsp::ChannelLayout::from_mask(mask).map_err(|e| e.to_string())?;
            let mut next = self.clone();
            next.pre_downmix = Some(std::sync::Arc::new(
                crate::dsp::multichannel::Profile::identity(layout).map_err(|e| e.to_string())?,
            ));
            return Ok(
                json!({"version":1,"profile":next.document()?,"view":next.equalizer_view(rate)?}),
            );
        }
        let channel = if matches!(
            value["action"].as_str(),
            Some("effects_patch" | "crossfeed_preset" | "render_patch" | "equalizer_reset")
        ) {
            0
        } else {
            index(&value, "channel")?
        };
        let next = match value["action"].as_str() {
            Some("render_patch") => {
                object(&value, &["action", "sample_rate", "settings"])?;
                let changes = object(
                    &value["settings"],
                    &[
                        "normalize",
                        "target_lufs",
                        "output_rate",
                        "quality",
                        "buffer_ms",
                    ],
                )?;
                let mut render = super::render_json::value(self.render);
                for (key, value) in changes {
                    if key != "normalize" {
                        render[key] = value.clone();
                    }
                }
                let mut next = self.clone();
                if let Some(mode) = changes.get("normalize") {
                    next.normalize = mode
                        .as_str()
                        .ok_or("Invalid normalization mode.")?
                        .parse()?;
                }
                next.render = super::render_json::parse(Some(&render))?;
                next
            }
            Some("effects_patch") => {
                object(&value, &["action", "sample_rate", "settings"])?;
                let patch = object(
                    &value["settings"],
                    &[
                        "crossfeed",
                        "crossfeed_config",
                        "equalizer_compensation",
                        "true_peak",
                        "ceiling_db",
                        "impulse",
                    ],
                )?;
                if patch.get("impulse").is_some_and(|v| !v.is_null()) {
                    return Err("Import a complete profile to load an IR.".into());
                }
                let mut patch = patch.clone();
                if let Some(changes) = patch.get("crossfeed_config") {
                    let changes = object(
                        changes,
                        &[
                            "cutoff_hz",
                            "feed_db",
                            "direct_db",
                            "delay_us",
                            "slope_db_oct",
                        ],
                    )?;
                    let mut config = super::effects_json::value(self.effects.crossfeed_config);
                    for (key, value) in changes {
                        config[key] = value.clone();
                    }
                    patch.insert("crossfeed_config".into(), config);
                }
                patch.insert("version".into(), json!(1));
                patch.insert(
                    "processing".into(),
                    json!(if self.legacy { "legacy" } else { "shared" }),
                );
                self.merge(&Value::Object(patch))?
            }
            Some("crossfeed_preset") => {
                object(&value, &["action", "sample_rate", "id"])?;
                let config = crate::dsp::effects::CrossfeedConfig::PRESETS
                    .into_iter()
                    .find(|(id, _)| Some(*id) == value["id"].as_str())
                    .ok_or("Unknown crossfeed preset.")?
                    .1;
                let mut next = self.clone();
                next.effects.crossfeed_config = config;
                next.effects.crossfeed = 1.;
                next
            }
            Some("autoeq_import") => {
                object(
                    &value,
                    &[
                        "action",
                        "sample_rate",
                        "channel",
                        "text",
                        "metadata",
                        "combine_impulse",
                    ],
                )?;
                self.import_autoeq(
                    value["text"].as_str().ok_or("Missing AutoEq text.")?,
                    channel,
                    correction_json::metadata(value.get("metadata"))?,
                    flag(&value, "combine_impulse")?,
                )?
            }
            Some("equalizer_reset") => {
                object(&value, &["action", "sample_rate"])?;
                let mut next = self.clone();
                next.effects.equalizer = Default::default();
                next
            }
            Some("equalizer_remove") => {
                object(&value, &["action", "sample_rate", "channel", "band"])?;
                let mut next = self.clone();
                next.effects.equalizer = self
                    .effects
                    .equalizer
                    .remove_curve_point(rate, channel, index(&value, "band")?)
                    .map_err(|e| e.to_string())?;
                next
            }
            Some("equalizer_add") => {
                object(&value, &["action", "sample_rate", "channel", "x", "y"])?;
                let mut next = self.clone();
                next.effects.equalizer = self
                    .effects
                    .equalizer
                    .add_curve_point(
                        rate,
                        channel,
                        value["x"].as_f64().ok_or("Missing curve x.")?,
                        value["y"].as_f64().ok_or("Missing curve y.")?,
                    )
                    .map_err(|e| e.to_string())?;
                next
            }
            Some("equalizer_point" | "equalizer_curve_point") => {
                object(
                    &value,
                    &[
                        "action",
                        "sample_rate",
                        "channel",
                        "band",
                        "position",
                        "key",
                        "fine",
                        "adjust_q",
                    ],
                )?;
                let edit = if let Some(p) = value.get("position") {
                    if ["key", "fine", "adjust_q"]
                        .iter()
                        .any(|k| value.get(k).is_some())
                    {
                        return Err("Point positions and keyboard edits are exclusive.".into());
                    }
                    position(p)?
                } else {
                    let direction = match value["key"].as_str() {
                        Some("ArrowLeft") => PointDirection::Left,
                        Some("ArrowRight") => PointDirection::Right,
                        Some("ArrowUp") => PointDirection::Up,
                        Some("ArrowDown") => PointDirection::Down,
                        _ => return Err("Unsupported point key.".into()),
                    };
                    PointEdit::Key {
                        direction,
                        fine: flag(&value, "fine")?,
                        adjust_q: flag(&value, "adjust_q")?,
                    }
                };
                let mut next = self.clone();
                next.effects.equalizer = if value["action"] == "equalizer_curve_point" {
                    self.effects.equalizer.edit_curve_point(
                        rate,
                        channel,
                        index(&value, "band")?,
                        edit,
                    )
                } else {
                    self.effects
                        .equalizer
                        .edit_point(rate, channel, index(&value, "band")?, edit)
                }
                .map_err(|e| e.to_string())?;
                next
            }
            _ => return Err("Unsupported profile editor operation.".into()),
        };
        // Validate against the requested display clock before publishing any draft.
        let view = next.equalizer_view(next.render.output_rate.unwrap_or(requested_rate))?;
        Ok(json!({"version":1,"profile":next.document()?,"view":view}))
    }
}
#[cfg(test)]
#[path = "profile_editor_tests.rs"]
mod tests;
