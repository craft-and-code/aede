//! Explicit administrator-selected images use catalogue-derived artist folders, or the confined
//! data folder of an identified artist whose editions share none.
use super::*;
use aede_core::{coverart, store_lock::StoreLock};
use serde_json::{Value, json};
use std::time::Duration;
const MAX_BYTES: usize = 8 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    reference: String,
    kind: String,
    bytes: Vec<u8>,
}
fn target(state: &ApiState, reference: &EntityRef) -> Result<PathBuf, ApiError> {
    let resolve = |catalog: &Catalog| {
        let id = reference
            .resolve(catalog)
            .ok_or_else(|| invalid_query("unknown artist"))?;
        let unavailable =
            |message| error(StatusCode::CONFLICT, "artist_folder_unavailable", message);
        let folder = artist_folder(catalog, id, &state.data_dir).ok_or_else(|| {
            unavailable("artist has neither a shared folder nor a MusicBrainz ID")
        })?;
        // Editions spread over several folders have no place of their own in the library. Their
        // images live in Aede's data, where reads already look for them.
        let cached = catalog
            .artist(id)
            .and_then(|artist| artist.mbid.as_deref())
            .filter(|mbid| aede_core::musicbrainz::valid_id(mbid))
            .and_then(|mbid| {
                coverart::asset_destination(&state.data_dir, EntityKind::Artist, mbid)
            });
        if cached.as_ref() == Some(&folder) {
            return Ok(folder);
        }
        let folder = folder.canonicalize().map_err(|_| storage_error())?;
        if !folder.is_dir()
            || !catalog
                .roots
                .iter()
                .filter_map(|root| Path::new(root).canonicalize().ok())
                .any(|root| folder != root && folder.starts_with(root))
        {
            return Err(unavailable("artist folder must be inside a watched root"));
        }
        Ok(folder)
    };
    if let Some(folder) = runtime::sqlite_page(state, |reader| {
        let catalog = reader
            .artist_artwork(&reference.key)
            .map_err(runtime::sqlite_read_failed)?;
        resolve(&catalog)
    })? {
        return Ok(folder);
    }
    let guard = state.catalog.blocking_read();
    resolve(guard.as_ref().ok_or_else(unavailable)?)
}
pub(super) async fn update(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &request)?;
    personal::no_query(&request)?;
    let access = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = SLOTS.try_acquire().map_err(|_| inspection::busy())?;
    let body = tokio::time::timeout(
        Duration::from_secs(10),
        axum::body::to_bytes(request.into_body(), 4 * MAX_BYTES + 16 * 1024),
    )
    .await
    .map_err(|_| invalid_query("image upload timed out"))?
    .map_err(|_| invalid_query("image upload too large"))?;
    let upload: Upload = jobs::decode(&body).map_err(|_| invalid_query("invalid image upload"))?;
    bounded_text(&upload.reference, "ref", MAX_REFERENCE_BYTES)?;
    let reference = EntityRef::parse_token(&upload.reference)
        .filter(|row| row.kind == EntityKind::Artist)
        .ok_or_else(|| invalid_query("provide an artist reference"))?;
    let kind = match upload.kind.as_str() {
        "portrait" => Kind::Artist,
        "logo" => Kind::Logo,
        "banner" => Kind::Banner,
        "background" => Kind::Background,
        _ => return Err(invalid_query("invalid image kind")),
    };
    if upload.bytes.is_empty() || upload.bytes.len() > MAX_BYTES {
        return Err(invalid_query("invalid image size"));
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _lock = StoreLock::try_acquire(&state.data_dir)
            .map_err(|_| error(StatusCode::CONFLICT, "store_busy", "Aede data is busy"))?;
        auth::confirm_access(&state, &access)?;
        publish(&state, &reference, kind, &upload.bytes, None).map(Json)
    })
    .await
    .map_err(|_| storage_error())?
}

fn storage_error() -> ApiError {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "artwork_storage",
        "artist artwork storage is unavailable",
    )
}

/// Called only after current administrator admission and the shared store writer lock.
pub(crate) fn publish(
    state: &ApiState,
    reference: &EntityRef,
    kind: Kind,
    bytes: &[u8],
    origin: Option<&aede_core::label_logo::Origin>,
) -> Result<Value, ApiError> {
    let folder = target(state, reference)?;
    if beside(folder.clone(), kind).is_some() {
        return Err(error(
            StatusCode::CONFLICT,
            "artwork_exists",
            "an image already exists for this artist and kind",
        ));
    }
    let saved = coverart::write_image(&folder, kind, (0, 1), bytes)
        .map_err(|_| invalid_query("invalid image or unwritable artist folder"))?;
    let coverart::Written::New(path) = saved else {
        return Err(error(
            StatusCode::CONFLICT,
            "artwork_exists",
            "an image already exists",
        ));
    };
    if let Some(origin) = origin {
        let provenance = serde_json::to_vec(origin).map_err(|_| storage_error())?;
        let result =
            aede_core::store::write_new_atomic(&path.with_extension("source.json"), &provenance);
        if !matches!(result, Ok(true)) {
            std::fs::remove_file(&path).map_err(|_| storage_error())?;
            return Err(storage_error());
        }
    }
    Ok(json!({"saved":true,"filename":path.file_name().and_then(|name|name.to_str())}))
}
