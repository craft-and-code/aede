//! Explicit Commons imports owned by the catalogue server.
use super::*;
use aede_core::{
    contributor_portrait as portraits, coverart::RenderedImage, musicbrainz::valid_id,
};

pub(super) fn mbid(reference: &EntityRef) -> Option<&str> {
    (reference.kind == EntityKind::Artist)
        .then(|| reference.key.strip_prefix("mbid:"))
        .flatten()
        .filter(|id| valid_id(id))
}

fn require_contributor(state: &ApiState, catalog: &Catalog, mbid: &str) -> Result<(), ApiError> {
    let sources = inspection::held_sources(state)?;
    if catalog_commands::music_entities::known_contributor(catalog, &sources, mbid) {
        Ok(())
    } else {
        Err(error(
            StatusCode::NOT_FOUND,
            "contributor_not_found",
            "no matching contributor in this catalogue",
        ))
    }
}

pub(super) fn attach(state: &ApiState, reference: &EntityRef, card: &mut serde_json::Value) {
    let Some(id) = mbid(reference).or_else(|| card["mbid"].as_str().filter(|id| valid_id(id)))
    else {
        return;
    };
    card["portrait"] = descriptor(state, id);
}

pub(super) fn descriptor(state: &ApiState, id: &str) -> serde_json::Value {
    serde_json::json!({
        "mbid": id,
        "importable": cfg!(feature = "fetch") && state.admin.is_some(),
        "automatic": cfg!(feature = "fetch") && state.admin.is_some(),
        "attribution": portraits::attribution(&state.data_dir, id),
    })
}

pub(super) fn read(
    state: &ApiState,
    catalog: &Catalog,
    reference: &EntityRef,
    size: Option<u32>,
) -> Result<RenderedImage, ApiError> {
    let id = mbid(reference)
        .ok_or_else(|| invalid_query("provide a contributor MusicBrainz reference"))?;
    require_contributor(state, catalog, id)?;
    portraits::image(&state.data_dir, id, size).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "artwork_unavailable",
            "no contributor portrait has been imported",
        )
    })
}

#[cfg(feature = "fetch")]
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/admin/v1/contributor-portrait", post(import))
}

#[cfg(feature = "fetch")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    reference: String,
    filename: Option<String>,
}

#[cfg(feature = "fetch")]
async fn import(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Option<portraits::Attribution>>, ApiError> {
    require_admin(&state, &request)?;
    personal::no_query(&request)?;
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    let parameters: Import = personal::json_body(request).await?;
    bounded_text(&parameters.reference, "ref", MAX_REFERENCE_BYTES)?;
    let reference = EntityRef::parse_token(&parameters.reference)
        .ok_or_else(|| invalid_query("provide a contributor reference"))?;
    let mbid = mbid(&reference)
        .ok_or_else(|| invalid_query("provide a contributor MusicBrainz reference"))?
        .to_owned();
    if parameters
        .filename
        .as_deref()
        .is_some_and(|name| !portraits::valid_filename(name))
    {
        return Err(invalid_query("provide a Commons JPEG or PNG filename"));
    }
    let id = mbid.clone();
    let Json(()) = inspection::inspect(state.clone(), move |state| {
        let guard = state.catalog.blocking_read();
        require_contributor(state, guard.as_ref().ok_or_else(unavailable)?, &id)
    })
    .await?;
    static IMPORT_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = IMPORT_SLOTS.try_acquire().map_err(|_| inspection::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if let Some(attribution) =
            portraits::stored_attribution(&state.data_dir, &mbid).map_err(|failure| {
                eprintln!("Contributor portrait storage check failed: {failure}");
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "contributor_portrait_storage",
                    "the existing contributor portrait is unreadable",
                )
            })?
        {
            auth::confirm_access(&state, &identity)?;
            return Ok(Json(Some(attribution)));
        }
        let filename = match parameters.filename {
            Some(filename) => filename,
            None => {
                use aede_core::{http::Client, musicbrainz};
                static LOOKUP: std::sync::OnceLock<std::sync::Mutex<Client>> =
                    std::sync::OnceLock::new();
                let client = LOOKUP.get_or_init(|| {
                    std::sync::Mutex::new(Client::new(
                        Client::identify(
                            "Aede",
                            env!("CARGO_PKG_VERSION"),
                            env!("CARGO_PKG_REPOSITORY"),
                        ),
                        musicbrainz::REQUEST_INTERVAL,
                    ))
                });
                let mut client = client.try_lock().map_err(|_| inspection::busy())?;
                let filename =
                    portraits::discover_filename(&mut client, &mbid, None).map_err(|failure| {
                        error(
                            StatusCode::BAD_GATEWAY,
                            "contributor_portrait_lookup",
                            failure,
                        )
                    })?;
                let Some(filename) = filename else {
                    return Ok(Json(None));
                };
                filename
            }
        };
        let download = portraits::Download::fetch(&filename).map_err(|failure| {
            error(
                StatusCode::BAD_GATEWAY,
                "contributor_portrait_download",
                failure,
            )
        })?;
        auth::confirm_access(&state, &identity)?;
        let guard = state.catalog.blocking_read();
        require_contributor(&state, guard.as_ref().ok_or_else(unavailable)?, &mbid)?;
        if download
            .publish(&state.data_dir, &mbid)
            .map_err(|failure| {
                eprintln!("Contributor portrait publication failed: {failure}");
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "contributor_portrait_storage",
                    "could not save the portrait in Aède",
                )
            })?
        {
            Ok(Json(Some(download.attribution)))
        } else {
            portraits::attribution(&state.data_dir, &mbid)
                .map(|attribution| Json(Some(attribution)))
                .ok_or_else(unavailable)
        }
    })
    .await
    .map_err(|_| unavailable())?
}
