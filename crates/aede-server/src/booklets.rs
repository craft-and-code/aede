//! Authenticated album-scoped PDF discovery and explicit bounded document reads.
use super::*;
use aede_core::booklets::{self, Error};
use axum::http::HeaderValue;
const TIMEOUT: Duration = Duration::from_secs(20);
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/booklets", get(read))
        .route("/api/v1/album-videos", get(videos))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    #[serde(rename = "ref")]
    release: String,
    id: Option<String>,
}
#[derive(PartialEq, Eq)]
struct Selection {
    source: booklets::AlbumSource,
    revision: u64,
}
fn select(state: &ApiState, reference: &str) -> Result<Selection, ApiError> {
    let requested = EntityRef::parse_token(reference)
        .filter(|r| r.kind == EntityKind::Release && !r.key.trim().is_empty())
        .ok_or_else(|| invalid_query("filter must be a release reference"))?;
    if let Some(selection) = runtime::sqlite_page(state, |reader| {
        let (catalog, id) = reader
            .release_tracks(&requested.key, None)
            .map_err(runtime::sqlite_read_failed)?
            .ok_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "entity_not_found",
                    "no entity matches this reference in the current catalog",
                )
            })?;
        from_release(&catalog, id, state.parental.catalog_revision())
    })? {
        return Ok(selection);
    }
    let held = state.catalog.blocking_read();
    let catalog = held.as_ref().ok_or_else(unavailable)?;
    let id = crate::catalog::filter_reference(catalog, reference, EntityKind::Release)?;
    from_release(catalog, id, state.parental.catalog_revision())
}

fn from_release(catalog: &Catalog, id: Id, revision: u64) -> Result<Selection, ApiError> {
    let release = catalog.release(id).ok_or_else(unavailable)?;
    let source = booklets::AlbumSource::new(catalog, release)
        .map_err(|_| invalid_query("album has too many source folders"))?;
    Ok(Selection { source, revision })
}
fn failure(error: Error) -> ApiError {
    let (status, code) = match error {
        Error::Unavailable => (StatusCode::NOT_FOUND, "booklet_unavailable"),
        Error::Changed => (StatusCode::CONFLICT, "booklet_changed"),
        Error::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "booklet_too_large"),
        Error::InvalidPdf => (StatusCode::UNPROCESSABLE_ENTITY, "booklet_invalid"),
    };
    super::error(status, code, error.to_string())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VideoQuery {
    #[serde(rename = "ref")]
    release: String,
    id: Option<String>,
    offset: Option<u64>,
    encoding: Option<String>,
    formats: Option<String>,
}

fn hex_bytes(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

async fn videos(
    State(state): State<ApiState>,
    query: Result<Query<VideoQuery>, QueryRejection>,
    request: Request,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|e| invalid_query(e.body_text()))?;
    bounded_text(&query.release, "release", MAX_REFERENCE_BYTES)?;
    let binary = query.encoding.as_deref() == Some("binary");
    let expanded = match query.formats.as_deref() {
        None => false,
        Some("all") if query.id.is_none() => true,
        _ => return Err(invalid_query("invalid video format selection")),
    };
    if !(match query.encoding.as_deref() {
        Some("binary") => query.id.is_some() && query.offset.is_none(),
        Some("hex") => query.id.is_some() && query.offset.is_some(),
        None => query.id.is_some() == query.offset.is_some(),
        _ => false,
    }) || query
        .id
        .as_ref()
        .is_some_and(|id| id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid_query("invalid video selection"));
    }
    if binary
        && (!request.headers().contains_key(header::RANGE)
            || request.headers().contains_key(header::IF_RANGE))
    {
        return Err(invalid_query("one unconditional byte range is required"));
    }
    let headers = request.headers().clone();
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    personal::empty_body(&personal::body(request).await?)?;
    let unavailable_video = |error: Error| match error {
        Error::TooLarge => super::error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "video_too_large",
            "video exceeds the supported limit",
        ),
        _ => super::error(
            StatusCode::CONFLICT,
            "video_unavailable",
            "video is unavailable; refresh the album",
        ),
    };
    tokio::time::timeout(TIMEOUT, inspection::inspect(state, move |state| {
        auth::confirm_access(state, &identity)?;
        let scope = select(state, &query.release)?;
        let answer = if let Some(id) = query.id.as_deref().filter(|_| binary) {
            let mut source = scope.source.open_video(id).map_err(unavailable_video)?;
            let size = source.size();
            let range = aede_devices::original::requested_range(&headers, size)
                .map_err(invalid_query)?;
            let response = Response::builder()
                .header(header::CONTENT_TYPE, source.mime())
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CACHE_CONTROL, "no-store")
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
            if let Some(range) = range {
                let bytes = source.read(range.start, range.length).map_err(unavailable_video)?;
                let end = range.start + bytes.len() as u64 - 1;
                response.status(StatusCode::PARTIAL_CONTENT)
                    .header(header::CONTENT_RANGE, format!("bytes {}-{end}/{size}", range.start))
                    .header(header::CONTENT_LENGTH, bytes.len())
                    .body(axum::body::Body::from(bytes))
            } else {
                response.status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                    .body(axum::body::Body::empty())
            }.map_err(|_| unavailable())?
        } else if let (Some(id), Some(offset)) = (&query.id, query.offset) {
            let compact = query.encoding.is_some();
            let part = scope.source.video_chunk(id, offset, compact).map_err(unavailable_video)?;
            if compact {
                Json(serde_json::json!({"id": id, "offset": offset, "next_offset": part.next_offset, "hex": hex_bytes(&part.bytes)})).into_response()
            } else {
                Json(serde_json::json!({"id": id, "offset": offset, "next_offset": part.next_offset, "bytes": part.bytes})).into_response()
            }
        } else {
            let videos = if expanded { scope.source.videos() } else { scope.source.legacy_videos() };
            let items = videos.map_err(unavailable_video)?.into_iter()
                .map(|row| serde_json::json!({"id": row.id, "selection_key": row.selection_key, "name": row.name, "duration_ms": row.duration_ms, "bytes": row.bytes, "mime": row.mime, "listed_as_tracks": row.listed_as_tracks}))
                .collect::<Vec<_>>();
            Json(serde_json::json!({"release": query.release, "items": items, "chunk_encoding": "hex"})).into_response()
        };
        if scope != select(state, &query.release)? {
            return Err(unavailable_video(Error::Changed));
        }
        auth::confirm_access(state, &identity)?;
        Ok(answer)
    })).await.map_err(|_| unavailable())?.map(|Json(response)| response)
}
fn payload(
    state: &ApiState,
    query: &Parameters,
    identity: &auth::SocketIdentity,
) -> Result<(bool, Vec<u8>), ApiError> {
    auth::confirm_access(state, identity)?;
    let scope = select(state, &query.release)?;
    let pdf = query.id.is_some();
    let bytes = if let Some(id) = &query.id {
        scope.source.read(id).map_err(failure)?
    } else {
        let found = scope.source.discover().map_err(failure)?;
        let items = found
            .iter()
            .map(|b| Document {
                id: &b.id,
                name: &b.name,
                bytes: b.bytes,
            })
            .collect();
        serde_json::to_vec(&Listing {
            release: &query.release,
            items,
        })
        .map_err(|_| unavailable())?
    };
    if scope != select(state, &query.release)? {
        return Err(failure(Error::Changed));
    }
    auth::confirm_access(state, identity)?;
    Ok((pdf, bytes))
}
#[derive(Serialize)]
struct Document<'a> {
    id: &'a str,
    name: &'a str,
    bytes: u64,
}
#[derive(Serialize)]
struct Listing<'a> {
    release: &'a str,
    items: Vec<Document<'a>>,
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Response, ApiError> {
    let Query(query) = input.map_err(|e| invalid_query(e.body_text()))?;
    bounded_text(&query.release, "release", MAX_REFERENCE_BYTES)?;
    if query
        .id
        .as_ref()
        .is_some_and(|id| id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid_query("invalid booklet identity"));
    }
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    personal::empty_body(&personal::body(request).await?)?;
    let Json((pdf, bytes)) = tokio::time::timeout(
        TIMEOUT,
        inspection::inspect(state, move |state| payload(state, &query, &identity)),
    )
    .await
    .map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "booklet_timeout",
            "booklet read timed out",
        )
    })??;
    let kind = if pdf {
        "application/pdf"
    } else {
        "application/json"
    };
    let mut response = ([(header::CONTENT_TYPE, kind)], bytes).into_response();
    if pdf {
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("inline; filename=\"Digital Booklet.pdf\""),
        );
    }
    Ok(response)
}
#[cfg(test)]
#[path = "booklets_tests.rs"]
mod tests;
