//! One extended profile boundary: explicit catalogue operations, otherwise pure SDK dispatch.
use crate::{Catalogue, DATA_REVISION, Fetch, PAGE_SIZE};
use aede_audio::playback::{MAX_EDITOR_REQUEST_BYTES, PlaybackProfile};
use serde_json::{Value, json};
fn object<'a>(v: &'a Value, keys: &[&str]) -> Result<&'a serde_json::Map<String, Value>, String> {
    let o = v.as_object().ok_or("Invalid catalogue operation.")?;
    if o.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err("Unknown catalogue operation field.".into());
    }
    Ok(o)
}
fn index(v: &Value, key: &str) -> Result<usize, String> {
    v[key]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("Invalid AutoEq {key}."))
}
fn flag(v: &Value, key: &str) -> Result<bool, String> {
    v.get(key)
        .map(|v| v.as_bool().ok_or("Invalid AutoEq flag."))
        .transpose()
        .map(|b| b.unwrap_or(false))
        .map_err(str::to_owned)
}
fn catalogue_request(request: Option<&str>) -> Result<Option<Value>, String> {
    let value = request
        .map(|r| {
            if r.len() > MAX_EDITOR_REQUEST_BYTES {
                return Err("Profile operation is too large.".to_owned());
            }
            serde_json::from_str::<Value>(r).map_err(|e| e.to_string())
        })
        .transpose()?;
    Ok(value.filter(|v| {
        v["action"]
            .as_str()
            .is_some_and(|a| matches!(a, "autoeq_search" | "autoeq_download"))
    }))
}
fn pure_reply(
    profile: &PlaybackProfile,
    rate: Option<u32>,
    request: Option<&str>,
) -> Result<String, String> {
    let reply = profile.editor_reply(rate, request)?;
    let mut reply: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if reply.get("response").is_some() {
        annotate(&mut reply);
    } else if let Some(view) = reply.get_mut("view") {
        annotate(view);
    }
    Ok(reply.to_string())
}
/// Shared host entry point. Ordinary profile operations never resolve cache paths or create HTTP clients.
pub fn editor_reply(
    profile: &PlaybackProfile,
    rate: Option<u32>,
    request: Option<&str>,
) -> Result<String, String> {
    match catalogue_request(request)? {
        Some(value) => crate::shared()?.catalogue_reply(profile, rate, &value),
        None => pure_reply(profile, rate, request),
    }
}
impl<F: Fetch> Catalogue<F> {
    /// Existing complete-profile IPC, with explicit search/download and no implicit network.
    pub fn editor_reply(
        &mut self,
        profile: &PlaybackProfile,
        rate: Option<u32>,
        request: Option<&str>,
    ) -> Result<String, String> {
        match catalogue_request(request)? {
            Some(value) => self.catalogue_reply(profile, rate, &value),
            None => pure_reply(profile, rate, request),
        }
    }
    fn catalogue_reply(
        &mut self,
        profile: &PlaybackProfile,
        rate: Option<u32>,
        v: &Value,
    ) -> Result<String, String> {
        if rate.is_some() {
            return Err("Choose profile inspection or a catalogue operation, not both.".into());
        }
        match v["action"].as_str() {
            Some("autoeq_search") => {
                object(v, &["action", "query", "offset", "refresh"])?;
                let query = v["query"].as_str().ok_or("Missing AutoEq query.")?;
                let offset = if v.get("offset").is_some() {
                    index(v, "offset")?
                } else {
                    0
                };
                let result = self.search(query, offset, flag(v, "refresh")?)?;
                Ok(json!({"version":1,"catalogue":result}).to_string())
            }
            Some("autoeq_download") => {
                object(
                    v,
                    &[
                        "action",
                        "sample_rate",
                        "channel",
                        "id",
                        "revision",
                        "combine_impulse",
                    ],
                )?;
                let channel = index(v, "channel")?;
                let rate = v["sample_rate"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("Invalid AutoEq sample rate.")?;
                // Reuse SDK admission before any network access, without validating old active coefficients.
                profile.validate_autoeq_target(channel, flag(v, "combine_impulse")?)?;
                profile
                    .effects
                    .equalizer
                    .point_handles(rate, 0)
                    .map_err(|e| e.to_string())?;
                let id = index(v, "id")?;
                let downloaded = self.download(
                    id,
                    v["revision"].as_str().ok_or("Missing AutoEq revision.")?,
                )?;
                let next = profile.import_autoeq(
                    &downloaded.text,
                    channel,
                    downloaded.metadata,
                    flag(v, "combine_impulse")?,
                )?;
                let mut view = next.equalizer_view(rate)?;
                annotate(&mut view);
                Ok(json!({"version":1,"profile":next.document()?,"view":view,"download":{"id":id,"revision":DATA_REVISION,"cached":downloaded.cached}}).to_string())
            }
            _ => Err("Unsupported AutoEq operation.".into()),
        }
    }
}
fn annotate(view: &mut Value) {
    view["autoeq_catalogue"] = json!({"version":1,"revision":DATA_REVISION,"page_size":PAGE_SIZE,"max_query_bytes":crate::MAX_QUERY_BYTES});
}
