//! Authenticated read-only access to playlists already present in watched roots.

use super::*;
use aede_core::playlist::files as library_files;
#[path = "personal_m3u_album.rs"]
mod album;
#[path = "personal_m3u_files_response.rs"]
mod response;

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/m3u-files", get(list))
        .route("/api/me/v1/m3u-files/:id", get(read))
        .route(
            "/api/me/v1/m3u-files/:id/playback",
            get(super::playback::library),
        )
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    pub(super) artwork: Option<bool>,
    offset: Option<String>,
    limit: Option<String>,
    q: Option<String>,
    #[serde(rename = "ref")]
    reference: Option<String>,
}

pub(super) fn parameters(query: Parameters) -> Result<(usize, usize, Option<String>), ApiError> {
    if query.reference.is_some() {
        return Err(invalid_query(
            "ref is supported only by library M3U file lookup",
        ));
    }
    let (offset, limit) = page_bounds(query.offset.as_deref(), query.limit.as_deref())?;
    let q = query
        .q
        .map(|q| {
            bounded_text(&q, "q", MAX_SEARCH_TEXT_BYTES)?;
            if q.trim().is_empty() {
                Err(invalid_query("q must contain text"))
            } else {
                Ok(q)
            }
        })
        .transpose()?;
    Ok((offset, limit, q))
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::personal) struct Scope {
    pub(in crate::personal) roots: Vec<String>,
    pub(in crate::personal) excluded: Vec<String>,
    pub(in crate::personal) scanned_at: u64,
    sqlite_revision: Option<i64>,
    canonical_paths: Vec<Option<PathBuf>>,
}

impl Scope {
    pub(in crate::personal) fn capture(state: &ApiState) -> Result<Self, ApiError> {
        let indexed = runtime::sqlite_page(state, |reader| {
            let (roots, excluded) = reader.folder_roots().map_err(runtime::sqlite_read_failed)?;
            Ok(Self {
                roots,
                excluded,
                scanned_at: reader.scanned_at,
                sqlite_revision: Some(reader.revision),
                canonical_paths: Vec::new(),
            })
        })?;
        let mut scope = if let Some(scope) = indexed {
            scope
        } else {
            let catalog = state.catalog.blocking_read();
            let catalog = catalog.as_ref().ok_or_else(unavailable)?;
            Self {
                roots: catalog.roots.clone(),
                excluded: catalog.excluded.clone(),
                scanned_at: catalog.scanned_at,
                sqlite_revision: None,
                canonical_paths: Vec::new(),
            }
        };
        // An encompassing watched root must never turn any account's retained
        // private exports into shared library files, even with a computable ID.
        let private_exports = std::path::absolute(state.data_dir.join("playlists"))
            .map_err(|_| failure(library_files::Error::InvalidPath))?;
        scope.excluded.push(
            private_exports
                .to_str()
                .ok_or_else(|| failure(library_files::Error::InvalidPath))?
                .to_owned(),
        );
        // Filesystem operations run after releasing the catalog guard. Unchanged
        // root strings do not authorize publication after an alias is retargeted.
        scope.canonical_paths = scope
            .roots
            .iter()
            .chain(&scope.excluded)
            .map(|path| Path::new(path).canonicalize().ok())
            .collect();
        Ok(scope)
    }

    pub(in crate::personal) fn confirm(
        &self,
        state: &ApiState,
        owner: &PersonalOwner,
    ) -> Result<(), ApiError> {
        if *self != Self::capture(state)? {
            return Err(failure(library_files::Error::Changed));
        }
        owner.recheck(state)
    }
}

#[derive(Serialize)]
struct Summary {
    id: String,
    name: String,
    filename: String,
    path: String,
    track_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork: Option<super::artwork::Artwork>,
}
impl From<library_files::File> for Summary {
    fn from(file: library_files::File) -> Self {
        Self {
            id: file.id,
            name: file.name,
            filename: file.filename,
            path: file.path,
            track_count: None,
            artwork: None,
        }
    }
}

#[derive(Serialize)]
struct Listing {
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<String>,
    #[serde(flatten)]
    page: Page<Summary>,
    unavailable_roots: usize,
    unreadable_directories: usize,
    issues: Vec<Issue>,
}

#[derive(Serialize)]
struct Issue {
    path: Option<String>,
    kind: &'static str,
    reason: &'static str,
}
impl From<library_files::Issue> for Issue {
    fn from(issue: library_files::Issue) -> Self {
        Self {
            path: issue.path,
            kind: if issue.root_unavailable {
                "root_unavailable"
            } else {
                "path_unreadable"
            },
            reason: if issue.permission_denied {
                "permission_denied"
            } else {
                "unavailable"
            },
        }
    }
}

pub(super) fn failure(reason: library_files::Error) -> ApiError {
    use library_files::Error;
    let (status, code, message) = match reason {
        Error::InvalidIdentity => (
            StatusCode::BAD_REQUEST,
            "invalid_query",
            "invalid M3U file identity",
        ),
        Error::NotFound => (
            StatusCode::NOT_FOUND,
            "m3u_file_not_found",
            "no permitted M3U file has this identity",
        ),
        Error::Changed => (
            StatusCode::CONFLICT,
            "m3u_files_changed",
            "the file or watched roots changed; refresh the list",
        ),
        Error::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "m3u_file_unavailable",
            "the selected M3U file could not be read",
        ),
        Error::InvalidPath => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "m3u_path_invalid",
            "a playlist path is not bounded lossless UTF-8",
        ),
        Error::TooLarge => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "m3u_files_too_large",
            "the M3U traversal, content, entry or response limit was exceeded",
        ),
        Error::Timeout => (
            StatusCode::SERVICE_UNAVAILABLE,
            "m3u_files_timeout",
            "the M3U inspection deadline was reached",
        ),
        Error::InvalidText => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "m3u_text_invalid",
            "the selected file is not UTF-8 M3U text",
        ),
    };
    error(status, code, message)
}

async fn list(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Response, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let mut query = parsed_query(input)?;
    let reference = query.reference.take();
    let include_artwork = query.artwork.unwrap_or(false);
    let (offset, limit, q) = parameters(query)?;
    if include_artwork && limit > 50 {
        return Err(invalid_query("artwork pages are limited to 50 M3U files"));
    }
    let include_artwork = include_artwork && runtime::ensure_graph(&state).await.is_ok();
    let bytes = spawn_personal(state.inspection_slots.clone(), move || {
        let scope = Scope::capture(&state)?;
        let (roots, target) = match reference.as_deref() {
            Some(reference) => album::target(&state, &scope, reference)?,
            None => (scope.roots.clone(), None),
        };
        let discovery = match target.as_deref() {
            Some(path) => library_files::discover_exact(&roots, &scope.excluded, path),
            None => library_files::discover(&roots, &scope.excluded),
        }
        .map_err(failure)?;
        let q = q.as_deref().and_then(text::SearchText::new);
        let files: Vec<_> = discovery
            .files()
            .iter()
            .filter(|file| q.as_ref().is_none_or(|q| q.occurs_in(&file.path)))
            .collect();
        let total = files.len();
        let mut items: Vec<Summary> = files
            .into_iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .map(Summary::from)
            .collect();
        if include_artwork && !items.is_empty() {
            let ids = items.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
            // Unknown or refused inspection means no artwork proof, never a guessed album.
            if let Ok(documents) = discovery.read_page(&roots, &scope.excluded, &ids) {
                let held = state.catalog.blocking_read();
                if let Some(catalog) = held.as_ref() {
                    let index = aede_core::playlist::selection::Index::new(catalog);
                    for (row, document) in items.iter_mut().zip(documents) {
                        if let Ok(document) = document
                            && let Some(parent) = Path::new(&document.file.path).parent()
                            && let Ok(tracks) = index.resolve(&document.content, parent)
                        {
                            row.artwork = super::artwork::for_tracks(catalog, &tracks);
                        }
                    }
                }
            }
        }
        let answer = Listing {
            reference: reference.clone(),
            page: Page::new(items, total, offset, limit, scope.scanned_at),
            unavailable_roots: discovery.unavailable_roots,
            unreadable_directories: discovery.unreadable_directories,
            issues: discovery.issues.into_iter().map(Issue::from).collect(),
        };
        let bytes = response::serialize(&answer)?;
        if let Some(reference) = reference.as_deref()
            && album::target(&state, &scope, reference)? != (roots, target)
        {
            return Err(failure(library_files::Error::Changed));
        }
        scope.confirm(&state, &owner)?;
        Ok(bytes)
    })?
    .await
    .map_err(|_| unavailable())??;
    Ok(response::json(bytes))
}

#[derive(Serialize)]
struct Detail {
    #[serde(flatten)]
    file: Summary,
    content: String,
}

async fn read(
    State(state): State<ApiState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    no_query(&request)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let bytes = spawn_personal(state.inspection_slots.clone(), move || {
        let scope = Scope::capture(&state)?;
        let document = library_files::read(&scope.roots, &scope.excluded, &id).map_err(failure)?;
        let mut file = Summary::from(document.file);
        file.track_count = Some(document.track_count);
        let bytes = response::serialize(&Detail {
            file,
            content: document.content,
        })?;
        scope.confirm(&state, &owner)?;
        Ok(bytes)
    })?
    .await
    .map_err(|_| unavailable())??;
    Ok(response::json(bytes))
}

#[cfg(test)]
#[path = "personal_m3u_files_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "personal_m3u_files_privacy_tests.rs"]
mod privacy_tests;
