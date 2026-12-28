//! Explicit acoustic candidates are bound to the actual file; no proposal writes media.
use super::*;
use aede_core::{
    acoustid, fingerprint,
    musicbrainz::{id_key, valid_id},
};
use std::borrow::Cow;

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
        } if !valid_id(recording_id) || *offset > 100_000 => {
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
                let keys = service_keys.unwrap_or_default();
                let user = keys.acoustid_user.or_else(acoustid::user_key);
                let key = keys.acoustid.or_else(acoustid::key)
                    .filter(|k| !k.trim().is_empty() && k.len() <= 1024 && !k.chars().any(char::is_control))
                    .ok_or_else(|| error(StatusCode::BAD_REQUEST,"file_tags_acoustid_key_required","AcoustID application key required"))?;
                let row = read_file(&catalog, &reference, &mut Default::default(), false)?.ok_or_else(|| denied("file unavailable"))?;
                if row["read_only"].as_str().is_some() { return Err(denied("file tags are read-only")); }
                let program = fingerprint::find().ok_or_else(|| error(StatusCode::BAD_REQUEST,"file_tags_fpcalc_required",fingerprint::missing()))?;
                let held = row["snapshot"]["revision"].as_str().ok_or_else(|| denied("file revision unavailable"))?;
                let fp = fingerprint::of_checked(&program, &path, std::time::Duration::from_secs(300), || current().map_err(|_| "account changed".into())).map_err(|message| error(StatusCode::BAD_REQUEST,"file_tags_fingerprint_failed",message))?;
                require_revision(&path, held)?;
                current()?;
                let seconds = fp.seconds.to_string();
                let mut headers = vec![("Acoustid-App-Key", key.as_str())];
                headers.extend(user.as_deref().map(|user| ("Acoustid-User-Key", user)));
                let (status, reply) = state.tag_musicbrainz.0.lock().map_err(|_| denied("provider busy"))?
                    .post_form_json_status(acoustid::WEB_SERVICE, &[("meta", "recordings releasegroups"), ("duration", &seconds), ("fingerprint", &fp.data)], &headers).map_err(acoustid_transport_failure)?;
                if status != 200 {
                    return Err(acoustid_status_failure(status, &reply));
                }
                let matches = matches_for_file(&reply, &path, held)?;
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

fn acoustid_transport_failure(failure: aede_core::http::Error) -> ApiError {
    use aede_core::http::Error;
    match failure {
        Error::Status(401 | 403) => acoustid_refused(),
        Error::NotJson(_) | Error::BodyTooLarge(_) => error(
            StatusCode::BAD_GATEWAY,
            "file_tags_acoustid_response",
            "AcoustID returned an unreadable response",
        ),
        _ => error(
            StatusCode::BAD_GATEWAY,
            "file_tags_acoustid_unavailable",
            "AcoustID did not answer",
        ),
    }
}

/// A refusal explained by the service. A missing user key has its own answer, because AcoustID
/// requires one for lookups from 2027.
fn acoustid_status_failure(status: u16, reply: &aede_core::json::Json) -> ApiError {
    use aede_core::acoustid_submission::{Refusal, refusal};
    match refusal(reply) {
        Refusal::UserKey => error(
            StatusCode::BAD_REQUEST,
            "file_tags_acoustid_user_key_required",
            "AcoustID requires a valid user key for lookups",
        ),
        Refusal::TooManyRequests => acoustid_transport_failure(aede_core::http::Error::RateLimited),
        _ if status == 400 => acoustid_refused(),
        _ => acoustid_transport_failure(aede_core::http::Error::Status(status)),
    }
}

fn acoustid_refused() -> ApiError {
    error(
        StatusCode::BAD_REQUEST,
        "file_tags_acoustid_refused",
        "AcoustID refused the lookup. Check the configured key.",
    )
}

fn require_revision(path: &Path, expected: &str) -> Result<(), ApiError> {
    if tag_edit::read(path).map_err(denied)?.revision != expected {
        return Err(denied("file changed during acoustic analysis"));
    }
    Ok(())
}

fn matches_for_file(
    reply: &aede_core::json::Json,
    path: &Path,
    expected: &str,
) -> Result<Vec<Value>, ApiError> {
    let candidates = matches(reply)?;
    // The provider may have been answering while this path was replaced.
    require_revision(path, expected)?;
    Ok(candidates)
}

fn matches(reply: &aede_core::json::Json) -> Result<Vec<Value>, ApiError> {
    let candidates = acoustid::checked_candidates(reply).map_err(|failure| match failure {
        acoustid::LookupFailure::Provider(_) => acoustid_refused(),
        acoustid::LookupFailure::Malformed(reason) => error(
            StatusCode::BAD_GATEWAY,
            "file_tags_acoustid_response",
            reason,
        ),
    })?;
    Ok(candidates
        .into_iter()
        .take(20)
        .map(|candidate| {
            let artists = candidate
                .artists
                .into_iter()
                .take(32)
                .collect::<Vec<_>>()
                .join(", ");
            json!({
                "id": id_key(&candidate.recording),
                "score": candidate.score,
                "title": display_text(candidate.title.as_deref().unwrap_or_default(), 512),
                "artist": display_text(&artists, 1024),
                "album": display_text(candidate.album.as_deref().unwrap_or_default(), 512),
            })
        })
        .collect())
}

fn display_text(mut text: &str, max_units: usize) -> Cow<'_, str> {
    // The client uses JavaScript string lengths. Count UTF-16 units while
    // slicing only at Rust character boundaries.
    let mut units = 0;
    for (index, character) in text.char_indices() {
        units += character.len_utf16();
        if units > max_units {
            text = &text[..index];
            break;
        }
    }
    if text.contains('\0') {
        Cow::Owned(text.replace('\0', "�"))
    } else {
        Cow::Borrowed(text)
    }
}

fn editions(reply: &Value, recording: &str, offset: usize) -> Result<Value, ApiError> {
    if reply
        .get("release-offset")
        .is_some_and(|value| value.as_u64() != Some(offset as u64))
    {
        return Err(denied("unexpected edition list offset"));
    }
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
    let items = rows
        .iter()
        .map(|row| {
            let id = row["id"]
                .as_str()
                .filter(|id| valid_id(id))
                .map(id_key)
                .ok_or_else(|| denied("invalid edition identity"))?;
            if !ids.insert(id.clone()) {
                return Err(denied("repeated edition identity"));
            }
            let title = musicbrainz::proposal_text(row, "title")?
                .ok_or_else(|| musicbrainz::invalid_response("MusicBrainz returned no edition title"))?;
            let media = match row.get("media") {
                None | Some(Value::Null) => &[][..],
                Some(media) => media.as_array().map(Vec::as_slice).ok_or_else(|| {
                    musicbrainz::invalid_response("MusicBrainz returned an unreadable media list")
                })?,
            };
            let mut formats = Vec::new();
            for medium in media {
                if !medium.is_object() {
                    return Err(musicbrainz::invalid_response(
                        "MusicBrainz returned an unreadable medium",
                    ));
                }
                if let Some(format) = musicbrainz::proposal_text(medium, "format")?
                    && formats.len() < 16
                {
                    formats.push(format);
                }
            }
            let formats = formats.join(" / ");
            let artist = musicbrainz::artist(row)?;
            Ok(json!({
                "id": id,
                "title": display_text(title, 512),
                "artist": display_text(&artist, 1024),
                "date": display_text(musicbrainz::proposal_text(row, "date")?.unwrap_or_default(), 32),
                "country": display_text(musicbrainz::proposal_text(row, "country")?.unwrap_or_default(), 8),
                "format": display_text(&formats, 512),
                "description": display_text(musicbrainz::proposal_text(row, "disambiguation")?.unwrap_or_default(), 512),
                "barcode": display_text(musicbrainz::proposal_text(row, "barcode")?.unwrap_or_default(), 128),
            }))
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    let next = offset + rows.len();
    Ok(
        json!({"recording_id":recording,"items":items,"offset":offset,"total":total,"next_offset":(next < total as usize).then_some(next)}),
    )
}

#[cfg(test)]
#[path = "file_tags_identify_tests.rs"]
mod tests;
