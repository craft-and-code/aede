//! Subsonic-shaped translation over the shared graph, never a second catalog.
//!
//! Revocable application keys authenticate ID3 browsing, original audio,
//! sidecar artwork and owner-private annotations, playlists and declarations.
//! Unsupported operations/options fail explicitly; native bearer sessions
//! and the PCM/DSP WebSocket keep their separate contracts.

use super::*;
use axum::extract::Path as RoutePath;
use serde_json::{Value, json};

pub(crate) mod artwork;
pub(crate) mod authentication;
mod catalog;
pub(crate) mod media;
mod now_playing;
mod parameters;
mod personal;
mod protocol;
mod queue;
mod transcode;

use parameters::Parameters;
use protocol::{Format, ProtocolError, opaque_id, utc_date};

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/rest/:method", get(handle).post(handle))
}

async fn handle(
    State(state): State<ApiState>,
    RoutePath(method): RoutePath<String>,
    request: Request,
) -> Response {
    // Axum's GET route also accepts HEAD. Subsonic GET operations can mutate
    // personal data, so implicit HEAD execution must never reach the adapter.
    if request.method() == axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let method = method.strip_suffix(".view").unwrap_or(&method).to_string();
    let headers = request.headers().clone();
    let parameters = match parameters::read(request, &method).await {
        Ok(parameters) => parameters,
        Err(failure) => return protocol::response(Format::Xml, Err(failure)),
    };
    let format = match parameters.format() {
        Ok(format) => format,
        Err(failure) => return protocol::response(Format::Xml, Err(failure)),
    };
    let result = execute(state, &method, parameters, headers).await;
    match result {
        Ok(Answer::Protocol(payload)) => protocol::response(format, Ok(payload)),
        Ok(Answer::Binary(response)) => response,
        Err(failure) => protocol::response(format, Err(failure)),
    }
}

enum Answer {
    Protocol(Value),
    Binary(Response),
}

async fn execute(
    state: ApiState,
    method: &str,
    parameters: Parameters,
    headers: HeaderMap,
) -> Result<Answer, ProtocolError> {
    parameters.common(method == "getOpenSubsonicExtensions")?;
    if method == "getOpenSubsonicExtensions" {
        parameters.allowed(&[])?;
        return Ok(Answer::Protocol(json!({"openSubsonicExtensions": [
            {"name": "apiKeyAuthentication", "versions": [1]},
            {"name": "formPost", "versions": [1]}
        ]})));
    }
    let identity = authentication::authenticate(&state, &parameters).await?;
    // Queue items are projected from the locked catalogue only when the queue has songs.
    let project_catalogue = !matches!(method, "getPlayQueue" | "savePlayQueue");
    let state = crate::parental::scoped(
        state,
        identity.owner.clone(),
        identity.role == aede_core::accounts::Role::Administrator,
        project_catalogue,
    )
    .await
    .map_err(|_| ProtocolError::new(50, "parental policy is unavailable"))?;
    if crate::parental::supervised(&state)
        && matches!(
            method,
            "stream" | "download" | "getPlaylists" | "getPlaylist"
        )
    {
        return Err(ProtocolError::new(
            50,
            "supervised playback requires the controlled PCM transport",
        ));
    }
    let payload = match method {
        "ping" => {
            parameters.allowed(&[])?;
            json!({})
        }
        "getLicense" => {
            parameters.allowed(&[])?;
            json!({"license": {"valid": true}})
        }
        "tokenInfo" => {
            parameters.allowed(&[])?;
            json!({"tokenInfo": {"username": identity.username}})
        }
        "getUser" => {
            parameters.allowed(&["username"])?;
            if !parameters
                .required("username")?
                .eq_ignore_ascii_case(&identity.username)
            {
                return Err(ProtocolError::new(50, "only your own user is available"));
            }
            let audio = identity.role != aede_core::accounts::Role::Auditor
                && !crate::parental::supervised(&state);
            // Installation administration is not exposed by this adapter.
            json!({"user": {"username": identity.username, "scrobblingEnabled": audio,
                "adminRole": false, "settingsRole": false, "downloadRole": audio,
                "uploadRole": false, "playlistRole": audio, "coverArtRole": true,
                "commentRole": false, "podcastRole": false, "streamRole": audio,
                "jukeboxRole": false, "shareRole": false, "videoConversionRole": false,
                "folder": [1]}})
        }
        "getCoverArt" => {
            return artwork::response(state, identity, parameters)
                .await
                .map(Answer::Binary);
        }
        "getScanStatus" => {
            parameters.allowed(&[])?;
            let running = state.scan_activity.is_running();
            inspect(state.clone(), move |catalog| {
                catalog::scan_status(catalog, running)
            })
            .await?
        }
        "getNowPlaying" => {
            // The list confirms reader, report keys and policy together after preparation.
            return now_playing::list(&state, &identity, &parameters)
                .await
                .map(Answer::Protocol);
        }
        "scrobble" => match parameters.get("submission") {
            Some("false") => now_playing::report(&state, &identity, &parameters).await?,
            None | Some("true") => {
                personal::execute(state.clone(), identity.clone(), method, parameters).await?
            }
            _ => return Err(ProtocolError::new(10, "submission must be true or false")),
        },
        "getStarred" | "getStarred2" | "star" | "unstar" | "setRating" | "getPlaylists"
        | "getPlaylist" | "createPlaylist" | "updatePlaylist" | "deletePlaylist"
        | "getPlayQueue" | "savePlayQueue" => {
            personal::execute(state.clone(), identity.clone(), method, parameters).await?
        }
        "stream" | "download" => {
            parameters.allowed(&[
                "id",
                "maxBitRate",
                "format",
                "timeOffset",
                "estimateContentLength",
                "converted",
                "videoSize",
            ])?;
            let processed = if method == "download" {
                original_only(&parameters)?;
                false
            } else {
                stream_processing(&parameters)?
            };
            authentication::require_audio(&identity)?;
            let wanted = parameters.required("id")?.to_string();
            let track = inspect(state.clone(), move |catalog| {
                catalog::track_reference(catalog, &wanted)
            })
            .await?;
            if processed {
                if let Some(options) = compressed_options(&parameters)? {
                    return media::transcode_response(state, identity, track, headers, options)
                        .await
                        .map(Answer::Binary);
                }
                return media::stream_response(
                    state,
                    identity,
                    track,
                    headers,
                    parameters.get("format") == Some("wav"),
                )
                .await
                .map(Answer::Binary);
            }
            return media::response(state, identity, track, headers, method == "download")
                .await
                .map(Answer::Binary);
        }
        _ => personal::catalog(state.clone(), identity.clone(), method, parameters).await?,
    };
    authentication::recheck(&state, &identity).await?;
    Ok(Answer::Protocol(payload))
}

fn original_only(parameters: &Parameters) -> Result<(), ProtocolError> {
    for name in ["maxBitRate", "timeOffset"] {
        if parameters.get(name).is_some_and(|value| value != "0") {
            return Err(ProtocolError::new(
                0,
                "original audio does not accept a bitrate cap or time offset",
            ));
        }
    }
    if parameters.get("format").is_some_and(|value| value != "raw")
        || parameters.get("videoSize").is_some()
        || parameters
            .get("converted")
            .is_some_and(|value| value != "false")
        || parameters
            .get("estimateContentLength")
            .is_some_and(|value| !matches!(value, "true" | "false"))
    {
        return Err(ProtocolError::new(0, "only original audio is supported"));
    }
    Ok(())
}

fn stream_processing(parameters: &Parameters) -> Result<bool, ProtocolError> {
    if parameters.get("format") == Some("raw") {
        original_only(parameters)?;
        return Ok(false);
    }
    let compressed = compressed_options(parameters)?;
    if parameters
        .get("format")
        .is_some_and(|f| !matches!(f, "wav" | "mp3" | "aac"))
        || ["maxBitRate", "timeOffset"].iter().any(|p| {
            (*p == "timeOffset" || compressed.is_none())
                && parameters.get(p).is_some_and(|v| v != "0")
        })
        || parameters.get("videoSize").is_some()
        || ["converted", "estimateContentLength"].iter().any(|p| {
            parameters
                .get(p)
                .is_some_and(|v| !matches!(v, "true" | "false"))
        })
    {
        return Err(ProtocolError::new(
            0,
            "streaming supports raw, WAV or optional MP3/AAC; time offsets and video conversion are unavailable",
        ));
    }
    Ok(true)
}

fn compressed_options(
    parameters: &Parameters,
) -> Result<Option<transcode::Options>, ProtocolError> {
    let cap = parameters.number("maxBitRate", 0, u32::MAX as usize)? as u32;
    match parameters.get("format") {
        Some(format @ ("mp3" | "aac")) => transcode::Options::new(format, cap).map(Some),
        None if cap > 0 => transcode::Options::new("mp3", cap).map(Some),
        _ => Ok(None),
    }
}

async fn inspect<T: Send + 'static>(
    state: ApiState,
    operation: impl FnOnce(&Catalog) -> Result<T, ProtocolError> + Send + 'static,
) -> Result<T, ProtocolError> {
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ProtocolError::new(0, "catalog work is busy; retry shortly"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let guard = state.catalog.blocking_read();
        operation(
            guard
                .as_ref()
                .ok_or_else(|| ProtocolError::new(0, "catalog unavailable"))?,
        )
    })
    .await
    .map_err(|_| ProtocolError::new(0, "catalog work failed"))?
}

#[cfg(test)]
#[path = "integration_tests.rs"]
mod tests;

#[cfg(test)]
mod test_support;

#[cfg(test)]
#[path = "client_tests.rs"]
mod client_tests;

#[cfg(test)]
#[path = "parental_tests.rs"]
mod parental_tests;
