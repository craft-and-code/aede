//! Explicit acoustic candidates are bound to the actual file; no proposal writes media.
use super::*;
use aede_core::{acoustid, fingerprint};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Analyze {
        reference: String,
        #[serde(default, deserialize_with = "jobs::optional_object")]
        service_keys: Option<FetchServiceKeys>,
    },
    Editions {
        recording_id: String,
        #[serde(default)]
        offset: usize,
    },
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/admin/v1/file-tags/identify", post(identify))
}
async fn identify(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let identity = access(&state, &request)?;
    let input: Input = personal::json_body(request).await?;
    match &input {
        Input::Analyze {
            reference,
            service_keys,
        } if !(reference.starts_with("track:") || reference.starts_with("video:"))
            || reference.len() > 8192
            || service_keys
                .as_ref()
                .is_some_and(|k| !k.valid() || k.fanarttv.is_some()) =>
        {
            return Err(denied(
                "choose one audio file and valid AcoustID credentials",
            ));
        }
        Input::Editions {
            recording_id,
            offset,
        } if !aede_core::musicbrainz::valid_id(recording_id) || *offset > 100_000 => {
            return Err(denied("invalid recording or edition offset"));
        }
        _ => {}
    }
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let current = || auth::confirm_access(&state, &identity);
        current()?;
        let response = match input {
            Input::Analyze { reference, service_keys } => {
                let catalog = catalog(&state)?;
                let path = selected(&catalog, &reference)?;
                let key = service_keys.and_then(|k| k.acoustid).or_else(acoustid::key)
                    .filter(|k| !k.trim().is_empty() && k.len() <= 1024 && !k.chars().any(char::is_control))
                    .ok_or_else(|| error(StatusCode::BAD_REQUEST,"file_tags_acoustid_key_required","AcoustID application key required"))?;
                let row = read_file(&catalog, &reference, &mut Default::default(), false)?.ok_or_else(|| denied("file unavailable"))?;
                if row["read_only"].as_str().is_some() { return Err(denied("file tags are read-only")); }
                let program = fingerprint::find().ok_or_else(|| error(StatusCode::BAD_REQUEST,"file_tags_fpcalc_required",fingerprint::missing()))?;
                let held = row["snapshot"]["revision"].as_str().ok_or_else(|| denied("file revision unavailable"))?;
                let fp = fingerprint::of_checked(&program, &path, std::time::Duration::from_secs(300), || current().map_err(|_| "account changed".into())).map_err(|message| error(StatusCode::BAD_REQUEST,"file_tags_fingerprint_failed",message))?;
                // The helper cannot associate a performance with a file changed during analysis.
                if tag_edit::read(&path).map_err(denied)?.revision != held { return Err(denied("file changed during acoustic analysis")); }
                current()?;
                let seconds = fp.seconds.to_string();
                let reply = state.tag_musicbrainz.0.lock().map_err(|_| denied("provider busy"))?
                    .post_form_json(acoustid::WEB_SERVICE, &[("meta", "recordings releasegroups"), ("duration", &seconds), ("fingerprint", &fp.data)], &[("Acoustid-App-Key", &key)]).map_err(|_| error(StatusCode::BAD_GATEWAY,"file_tags_acoustid_unavailable","AcoustID did not answer"))?;
                let matches = matches(&reply)?;
                let approval = identity.session.as_ref().is_none_or(|p| p.owner != accounts::LOCAL_OWNER);
                json!({"items":[row],"errors":[],"requires_approval":approval,"identification":{"reference":reference,"revision":held,"matches":matches,"source":"https://acoustid.org/"}})
            },
            Input::Editions { recording_id, offset } => {
                let url = format!("https://musicbrainz.org/ws/2/release?recording={recording_id}&inc=artist-credits+media&limit=25&offset={offset}&fmt=json");
                let reply = state.tag_musicbrainz.0.lock().map_err(|_| denied("provider busy"))?
                    .get_json(&url).map_err(|_| error(StatusCode::BAD_GATEWAY,"file_tags_musicbrainz_unavailable","MusicBrainz did not answer"))?;
                let reply: Value = serde_json::from_str(&reply.to_string_compact()).map_err(|_| denied("invalid edition response"))?;
                editions(&reply, &recording_id, offset)?
            },
        };
        current()?;
        Ok(Json(response))
    }).await.map_err(|_| denied("acoustic provider unavailable"))?
}
fn matches(reply: &aede_core::json::Json) -> Result<Vec<Value>, ApiError> {
    if acoustid::refused(reply).is_some() {
        return Err(denied(
            "AcoustID a refusé la recherche : vérifiez la clé configurée.",
        ));
    }
    acoustid::candidates(reply).into_iter().take(20).map(|m| {
        if !aede_core::musicbrainz::valid_id(&m.recording) { return Err(denied("invalid recording candidate")); }
        Ok(json!({"id":m.recording,"score":m.score,"title":m.title.unwrap_or_default().chars().take(512).collect::<String>(),"artist":m.artists.into_iter().take(32).collect::<Vec<_>>().join(", ").chars().take(1024).collect::<String>(),"album":m.album.unwrap_or_default().chars().take(512).collect::<String>()}))
    }).collect()
}
fn editions(reply: &Value, recording: &str, offset: usize) -> Result<Value, ApiError> {
    let rows = reply["releases"]
        .as_array()
        .filter(|r| r.len() <= 25)
        .ok_or_else(|| denied("invalid edition list"))?;
    let total = reply["release-count"]
        .as_u64()
        .filter(|n| *n <= 100_000)
        .ok_or_else(|| denied("invalid edition count"))?;
    if total < (offset + rows.len()) as u64 || (rows.is_empty() && offset < total as usize) {
        return Err(denied("incomplete edition list"));
    }
    let mut ids = std::collections::BTreeSet::new();
    let items = rows.iter().map(|r| {
        let id = r["id"].as_str().filter(|id| aede_core::musicbrainz::valid_id(id) && ids.insert(*id)).ok_or_else(|| denied("invalid edition identity"))?;
        let title = r["title"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| denied("missing edition title"))?;
        let formats = r["media"].as_array().into_iter().flatten().filter_map(|m| m["format"].as_str()).take(16).collect::<Vec<_>>().join(" / ");
        Ok(json!({"id":id,"title":title.chars().take(512).collect::<String>(),"artist":musicbrainz::artist(r).chars().take(1024).collect::<String>(),"date":r["date"].as_str().unwrap_or("").chars().take(32).collect::<String>(),"country":r["country"].as_str().unwrap_or("").chars().take(8).collect::<String>(),"format":formats.chars().take(512).collect::<String>(),"description":r["disambiguation"].as_str().unwrap_or("").chars().take(512).collect::<String>(),"barcode":r["barcode"].as_str().unwrap_or("").chars().take(128).collect::<String>()}))
    }).collect::<Result<Vec<_>, ApiError>>()?;
    let next = offset + rows.len();
    Ok(
        json!({"recording_id":recording,"items":items,"offset":offset,"total":total,"next_offset":(next < total as usize).then_some(next)}),
    )
}

#[cfg(test)]
#[path = "file_tags_identify_tests.rs"]
mod tests;
