//! Authenticated album-scoped PDF discovery and explicit bounded document reads.
use super::*;
use aede_core::booklets::{self, Error};
use axum::http::HeaderValue;
const TIMEOUT: Duration = Duration::from_secs(20);
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/v1/booklets", get(read))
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
    let revision = state.parental.catalog_revision();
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
        from_release(&catalog, id, revision)
    })? {
        return Ok(selection);
    }
    let held = state.catalog.blocking_read();
    let catalog = held.as_ref().ok_or_else(unavailable)?;
    let id = crate::catalog::filter_reference(catalog, reference, EntityKind::Release)?;
    from_release(catalog, id, revision)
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
fn payload(
    state: &ApiState,
    query: &Parameters,
    identity: &auth::SocketIdentity,
) -> Result<(bool, Vec<u8>), ApiError> {
    auth::confirm_access(state, identity)?;
    let scope = select(state, &query.release)?;
    let found = scope.source.discover().map_err(failure)?;
    let pdf = query.id.is_some();
    let bytes = if let Some(id) = &query.id {
        scope.source.read(id).map_err(failure)?
    } else {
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
