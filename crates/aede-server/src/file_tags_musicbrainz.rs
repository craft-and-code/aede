//! Exact-edition proposals only; the provider never writes local tags.
use super::*;
pub(crate) struct Provider(pub(super) std::sync::Mutex<aede_core::http::Client>);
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
    if !aede_core::musicbrainz::valid_id(&input.release_id) {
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
        let source = format!("https://musicbrainz.org/release/{}", input.release_id);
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
        let response: Value = serde_json::from_str(&response.to_string_compact())
            .map_err(|_| denied("invalid provider data"))?;
        auth::confirm_access(&state, &identity)?;
        if response["id"]
            .as_str()
            .is_none_or(|id| !id.eq_ignore_ascii_case(&input.release_id))
        {
            return Err(denied("MusicBrainz returned a different edition"));
        }
        Ok(Json(json!({"source":source,"items":proposals(&response)})))
    })
    .await
    .map_err(|_| denied("provider unavailable"))?
}
pub(super) fn artist(value: &Value) -> String {
    value["artist-credit"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            format!(
                "{}{}",
                c["name"]
                    .as_str()
                    .or_else(|| c["artist"]["name"].as_str())
                    .unwrap_or(""),
                c["joinphrase"].as_str().unwrap_or("")
            )
        })
        .collect()
}
pub(super) fn proposals(release: &Value) -> Vec<Value> {
    let mut items = Vec::new();
    let media = release["media"].as_array().cloned().unwrap_or_default();
    for medium in &media {
        let tracks = medium["tracks"].as_array().cloned().unwrap_or_default();
        for track in &tracks {
            let mut fields = Fields::new();
            for (key, v) in [
                ("title", track["title"].as_str().unwrap_or("").to_owned()),
                ("album", release["title"].as_str().unwrap_or("").to_owned()),
                ("album_artist", artist(release)),
                ("artist", artist(track)),
                ("year", release["date"].as_str().unwrap_or("").to_owned()),
            ] {
                if !v.is_empty() {
                    fields.insert(key.into(), vec![v]);
                }
            }
            let genres: Vec<String> = release["genres"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|genre| genre["name"].as_str().map(str::to_owned))
                .collect();
            if !genres.is_empty() {
                fields.insert("genre".into(), genres);
            }
            if !fields.contains_key("artist")
                && let Some(artists) = fields.get("album_artist").cloned()
            {
                fields.insert("artist".into(), artists);
            }
            if let (Some(n), Some(d)) = (track["position"].as_u64(), medium["position"].as_u64()) {
                fields.insert("track".into(), vec![format!("{n}/{}", tracks.len())]);
                fields.insert("disc".into(), vec![format!("{d}/{}", media.len())]);
                items.push(json!({"track":n,"disc":d,"recording_id":track["recording"]["id"],"release_track_id":track["id"],"fields":fields}));
            }
        }
    }
    items
}
#[cfg(test)]
#[path = "file_tags_musicbrainz_tests.rs"]
mod tests;
