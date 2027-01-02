//! Exact-edition proposals only; the provider never writes local tags.
use super::*;
use aede_core::musicbrainz::{id_key, valid_id};
use std::collections::BTreeSet;

const MAX_PROPOSALS: usize = 4096;

pub(crate) struct Provider(pub(crate) std::sync::Mutex<aede_core::http::Client>);
impl Default for Provider {
    fn default() -> Self {
        Self(std::sync::Mutex::new(aede_core::http::Client::new(
            aede_core::http::Client::identify(
                "Aede",
                env!("CARGO_PKG_VERSION"),
                env!("CARGO_PKG_REPOSITORY"),
            ),
            aede_core::musicbrainz::REQUEST_INTERVAL,
        )))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    release_id: String,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/admin/v1/file-tags/musicbrainz", post(lookup))
}
async fn lookup(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let identity = access(&state, &request)?;
    let input: Lookup = personal::json_body(request).await?;
    if !valid_id(&input.release_id) {
        return Err(denied("choose an exact MusicBrainz release ID"));
    }
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        auth::confirm_access(&state, &identity)?;
        let url = format!(
            "https://musicbrainz.org/ws/2/release/{}?inc=recordings+artist-credits+genres&fmt=json",
            input.release_id
        );
        let response = state
            .tag_musicbrainz
            .0
            .lock()
            .map_err(|_| denied("provider busy"))?
            .get_json(&url)
            .map_err(|_| denied("MusicBrainz did not answer"))?;
        auth::confirm_access(&state, &identity)?;
        edition_response(&response, &input.release_id).map(Json)
    })
    .await
    .map_err(|_| denied("provider unavailable"))?
}

fn edition_response(response: &aede_core::json::Json, requested: &str) -> Result<Value, ApiError> {
    aede_core::musicbrainz::lookup_id(response, requested)
        .ok_or_else(|| invalid_response("MusicBrainz returned an unreadable edition ID"))?;
    let response: Value = serde_json::from_str(&response.to_string_compact())
        .map_err(|_| invalid_response("MusicBrainz returned unreadable edition data"))?;
    // The requested release page remains the source link after a merge. Existing
    // clients bind that link to the edition they selected before staging tags.
    let source = format!("https://musicbrainz.org/release/{requested}");
    Ok(json!({"source":source,"items":proposals(&response)?}))
}

pub(super) fn artist(value: &Value) -> Result<String, ApiError> {
    let invalid_credit = || invalid_response("MusicBrainz returned an unreadable artist credit");
    let credits = match value.get("artist-credit") {
        None | Some(Value::Null) => return Ok(String::new()),
        Some(value) => value.as_array().ok_or_else(invalid_credit)?,
    };
    let mut artist = String::new();
    for credit in credits {
        let name = match credit.get("name") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_str().ok_or_else(invalid_credit)?)
                .filter(|name| !name.trim().is_empty()),
        };
        let name = name
            .or_else(|| field_text(&credit["artist"], "name"))
            .ok_or_else(invalid_credit)?;
        let join = match credit.get("joinphrase") {
            None | Some(Value::Null) => "",
            Some(value) => value.as_str().ok_or_else(invalid_credit)?,
        };
        artist.push_str(name);
        artist.push_str(join);
    }
    Ok(artist)
}

fn field_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)?
        .as_str()
        .filter(|text| !text.trim().is_empty())
}

pub(super) fn proposal_text<'a>(value: &'a Value, key: &str) -> Result<Option<&'a str>, ApiError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok((!text.trim().is_empty()).then_some(text.as_str())),
        Some(_) => Err(invalid_response("MusicBrainz returned unreadable tag text")),
    }
}

fn proposal_genres(release: &Value) -> Result<Vec<String>, ApiError> {
    let invalid = || invalid_response("MusicBrainz returned unreadable genres");
    let genres = match release.get("genres") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(genres) => genres.as_array().ok_or_else(invalid)?,
    };
    genres
        .iter()
        .map(|genre| {
            field_text(genre, "name")
                .map(str::to_owned)
                .ok_or_else(invalid)
        })
        .collect()
}

pub(super) fn invalid_response(reason: &'static str) -> ApiError {
    error(
        StatusCode::BAD_GATEWAY,
        "file_tags_musicbrainz_response",
        reason,
    )
}

fn positions(rows: &[Value]) -> Result<(Vec<u16>, Option<u16>), ApiError> {
    let mut seen = BTreeSet::new();
    let mut positions = Vec::with_capacity(rows.len());
    for row in rows {
        let position = row["position"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&n| n > 0)
            .ok_or_else(|| invalid_response("MusicBrainz returned an unreadable position"))?;
        if !seen.insert(position) {
            return Err(invalid_response(
                "MusicBrainz repeated a disc or track position",
            ));
        }
        positions.push(position);
    }
    // Distinct positive positions are complete only when their maximum equals their count.
    let total = u16::try_from(rows.len())
        .ok()
        .filter(|n| seen.last() == Some(n));
    Ok((positions, total))
}

fn optional_uuid(value: Option<&Value>) -> Result<Option<&str>, ApiError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .filter(|id| valid_id(id))
            .map(Some)
            .ok_or_else(|| {
                invalid_response("MusicBrainz returned an unreadable track or recording ID")
            }),
    }
}

fn proposals(release: &Value) -> Result<Vec<Value>, ApiError> {
    let mut items = Vec::new();
    let media = release["media"]
        .as_array()
        .ok_or_else(|| invalid_response("MusicBrainz returned no readable media list"))?;
    let (discs, disc_total) = positions(media)?;
    let album_artist = artist(release)?;
    let album_title = proposal_text(release, "title")?;
    let date = proposal_text(release, "date")?;
    let genres = proposal_genres(release)?;
    let mut release_track_ids = BTreeSet::new();
    for (medium, disc) in media.iter().zip(discs) {
        let tracks = match medium.get("tracks") {
            None | Some(Value::Null) => continue,
            Some(value) => value
                .as_array()
                .ok_or_else(|| invalid_response("MusicBrainz returned an unreadable track list"))?,
        };
        if items.len() + tracks.len() > MAX_PROPOSALS {
            return Err(invalid_response(
                "MusicBrainz returned too many track positions",
            ));
        }
        let (track_positions, listed_total) = positions(tracks)?;
        let track_total = match medium.get("track-count") {
            None | Some(Value::Null) => listed_total,
            Some(value) => Some(
                value
                    .as_u64()
                    .and_then(|count| u16::try_from(count).ok())
                    .filter(|count| track_positions.iter().all(|position| position <= count))
                    .ok_or_else(|| {
                        invalid_response("MusicBrainz returned an inconsistent track total")
                    })?,
            ),
        };
        for (track, track_number) in tracks.iter().zip(track_positions) {
            let recording = &track["recording"];
            if !recording.is_null() && !recording.is_object() {
                return Err(invalid_response(
                    "MusicBrainz returned an unreadable recording",
                ));
            }
            let recording_id = optional_uuid(recording.get("id"))?.map(id_key);
            let release_track_id = optional_uuid(track.get("id"))?;
            if let Some(id) = release_track_id
                && !release_track_ids.insert(id_key(id))
            {
                return Err(invalid_response("MusicBrainz repeated a release-track ID"));
            }
            let mut performer = artist(track)?;
            if performer.is_empty() {
                performer = artist(recording)?;
            }
            let title = match proposal_text(track, "title")? {
                Some(title) => Some(title),
                None => proposal_text(recording, "title")?,
            };
            let mut fields = Fields::new();
            for (key, value) in [
                ("title", title),
                ("album", album_title),
                ("album_artist", Some(album_artist.as_str())),
                ("artist", Some(performer.as_str())),
                ("year", date),
            ] {
                if let Some(value) = value.filter(|text| !text.is_empty()) {
                    fields.insert(key.into(), vec![value.to_owned()]);
                }
            }
            if !genres.is_empty() {
                fields.insert("genre".into(), genres.clone());
            }
            // Staging a number without a total would clear a retained total at write time.
            if let Some(total) = track_total {
                fields.insert("track".into(), vec![format!("{track_number}/{total}")]);
            }
            if let Some(total) = disc_total {
                fields.insert("disc".into(), vec![format!("{disc}/{total}")]);
            }
            if fields
                .values()
                .any(|values| !tag_edit::valid_text_values(values))
            {
                return Err(invalid_response("MusicBrainz tag text exceeds its limits"));
            }
            items.push(json!({
                "track":track_number, "disc":disc, "recording_id":recording_id,
                "release_track_id":release_track_id, "fields":fields,
            }));
        }
    }
    Ok(items)
}
#[cfg(test)]
#[path = "file_tags_musicbrainz_tests.rs"]
mod tests;
