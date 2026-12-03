//! Opt-in, bounded HTTP summaries. Never record URIs, queries, headers or bodies.
use axum::{
    extract::{MatchedPath, Request, State},
    middleware::Next,
    response::Response,
};
use serde::Serialize;
use std::io::Write;
use std::{
    sync::mpsc::{self, SyncSender},
    time::Instant,
};

#[derive(Clone)]
pub(super) struct AccessLog(SyncSender<Record>);
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Record {
    method: &'static str,
    route: String,
    status: u16,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    subsonic_operation: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subsonic_error_code: Option<u32>,
}
#[derive(Clone, Copy)]
pub(crate) struct SubsonicFailure(pub(crate) u32);

fn subsonic_operation(path: &str) -> Option<&'static str> {
    let method = path.strip_prefix("/rest/")?;
    Some(match method.strip_suffix(".view").unwrap_or(method) {
        "ping" | "getOpenSubsonicExtensions" | "tokenInfo" | "getUser" | "getLicense" => {
            "connection"
        }
        "stream" => "stream",
        "download" => "download",
        "getCoverArt" => "artwork",
        "getPlayQueue" | "savePlayQueue" => "queue",
        "scrobble" | "getNowPlaying" => "playback_report",
        "getPlaylist" | "getPlaylists" | "createPlaylist" | "updatePlaylist" | "deletePlaylist" => {
            "playlist"
        }
        "star" | "unstar" | "setRating" | "getStarred" | "getStarred2" => "annotation",
        "getArtists" | "getArtist" | "getAlbum" | "getAlbumList2" | "getSong" | "search3"
        | "getMusicFolders" | "getGenres" | "getSongsByGenre" | "getRandomSongs"
        | "getScanStatus" | "getAlbumList" | "getIndexes" | "getMusicDirectory"
        | "getArtistInfo" | "getArtistInfo2" | "getAlbumInfo" | "getAlbumInfo2" => "catalog",
        _ => "other",
    })
}
#[derive(Clone)]
struct RouteLabel(String);
impl AccessLog {
    pub(super) fn from_environment() -> Option<Self> {
        if std::env::var_os("AEDE_REQUEST_LOG").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return None;
        }
        let (sender, receiver) = mpsc::sync_channel::<Record>(128);
        // A slow terminal must not block the async HTTP workers or grow an unbounded queue.
        std::thread::spawn(move || {
            for record in receiver {
                if let Ok(line) = serde_json::to_string(&record)
                    && writeln!(std::io::stderr().lock(), "AEDE_HTTP {line}").is_err()
                {
                    break;
                }
            }
        });
        Some(Self(sender))
    }
}
pub(super) async fn label(request: Request, next: Next) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned());
    let mut response = next.run(request).await;
    if let Some(route) = route {
        response.extensions_mut().insert(RouteLabel(route));
    }
    response
}
pub(super) async fn record(State(log): State<AccessLog>, request: Request, next: Next) -> Response {
    let method = match request.method().as_str() {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        _ => "OTHER",
    };
    let start = Instant::now();
    let operation = subsonic_operation(request.uri().path());
    let response = next.run(request).await;
    let record = Record {
        method,
        route: response
            .extensions()
            .get::<RouteLabel>()
            .map_or_else(|| "unmatched/rejected".into(), |label| label.0.clone()),
        status: response.status().as_u16(),
        subsonic_operation: operation,
        subsonic_error_code: response
            .extensions()
            .get::<SubsonicFailure>()
            .map(|error| error.0),
        elapsed_ms: start.elapsed().as_millis().min(u64::MAX as u128) as u64,
    };
    // Logs are diagnostic, not an audit ledger: saturated queues drop summaries.
    let _ = log.0.try_send(record);
    response
}
#[cfg(test)]
#[path = "access_log_tests.rs"]
mod tests;
