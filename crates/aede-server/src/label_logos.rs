//! Missing label artwork and explicit administrator imports.
use super::*;
use aede_core::label_logo::{self, Identity, Logo, Origin, SearchResult};
use serde_json::{Value, json};

pub(super) fn routes(admin_enabled: bool) -> Router<ApiState> {
    let routes = Router::new().route("/api/v1/label-logos/missing", get(missing));
    if admin_enabled {
        routes.route("/api/admin/v1/label-logo", post(update))
    } else {
        routes
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    offset: Option<String>,
    limit: Option<String>,
}

fn with_catalog<T>(
    state: &ApiState,
    kind: EntityKind,
    key: Option<&str>,
    read: impl Fn(
        &Catalog,
        &aede_core::sources::Sources,
        Option<&store::sqlite::browse::Reader>,
    ) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let sources = inspection::held_sources(state)?;
    let projected = runtime::sqlite_page(state, |reader| {
        let catalog = match kind {
            EntityKind::Artist => reader
                .select_artists(
                    0,
                    1,
                    &store::sqlite::browse::Selection {
                        reference: key,
                        ..Default::default()
                    },
                )
                .map(|page| page.catalog),
            _ => match key {
                Some(key) => reader.label_metadata(key),
                None => reader.labels(),
            },
        }
        .map_err(runtime::sqlite_read_failed)?;
        read(&catalog, &sources, Some(reader))
    })?;
    if let Some(result) = projected {
        return Ok(result);
    }
    let guard = state.catalog.blocking_read();
    read(guard.as_ref().ok_or_else(unavailable)?, &sources, None)
}

fn resolve(
    catalog: &Catalog,
    sources: &aede_core::sources::Sources,
    reader: Option<&store::sqlite::browse::Reader>,
    kind: EntityKind,
    id: Id,
) -> Result<Option<Identity>, ApiError> {
    let identity = match kind {
        EntityKind::Artist => Identity::artist(catalog, sources, id),
        _ => Identity::resolve(catalog, sources, id),
    };
    #[cfg(feature = "fetch")]
    let mut identity = identity;
    #[cfg(feature = "fetch")]
    if let Some(identity) = &mut identity
        && let Some(reader) = reader
        && kind == EntityKind::Label
        && identity.uses_editions()
    {
        let editions = reader
            .label_logo_editions(id)
            .map_err(runtime::sqlite_read_failed)?;
        identity.set_editions(&editions);
    }
    #[cfg(not(feature = "fetch"))]
    let _ = reader;
    Ok(identity)
}

fn searchable(identity: Option<Identity>) -> bool {
    #[cfg(feature = "fetch")]
    return identity.is_some_and(|identity| identity.searchable());
    #[cfg(not(feature = "fetch"))]
    {
        let _ = identity;
        false
    }
}

async fn missing(
    State(state): State<ApiState>,
    query: Result<Query<Selection>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    let (offset, limit) = page_bounds(query.offset.as_deref(), query.limit.as_deref())?;
    inspection::inspect(state, move |state| {
        with_catalog(state, EntityKind::Label, None, |catalog, sources, reader| {
            let mut missing: Vec<_> = catalog.labels.iter().filter(|label| {
                !artwork::has_label_logo(catalog, sources, label.id, &state.data_dir)
            }).collect();
            missing.sort_by(|a,b| a.key.cmp(&b.key));
            let total = missing.len();
            let items = missing.into_iter().skip(offset).take(limit).map(|label| {
                let reference = EntityRef::new(EntityKind::Label, label.key.clone());
                Ok(json!({
                    "reference": reference.to_token(),
                    "name": label.name,
                    "searchable": searchable(resolve(catalog, sources, reader, EntityKind::Label, label.id)?)
                }))
            }).collect::<Result<Vec<_>, ApiError>>()?;
            Ok(json!({"offset":offset,"limit":limit,"total":total,"items":items,
                "max_import_bytes":label_logo::MAX_IMPORT_BYTES,
                "import_supported":state.admin.is_some()}))
        })
    }).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    reference: String,
    bytes: Option<Vec<u8>>,
    #[serde(default)]
    preview: bool,
    kind: Option<String>,
    candidate: Option<String>,
    accept: Option<bool>,
    #[serde(default)]
    discogs_fallback: bool,
    #[serde(default)]
    discogs_image: bool,
    #[cfg(feature = "fetch")]
    discogs_token: Option<String>,
    #[cfg(feature = "fetch")]
    #[serde(default, deserialize_with = "jobs::optional_object")]
    service_keys: Option<FetchServiceKeys>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum UpdateResult {
    #[cfg(any(feature = "fetch", test))]
    Candidate {
        candidate: String,
        preview: DiscogsPreview,
        origin: Origin,
    },
    Saved(Origin),
    Discogs {
        discogs_url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        preview: Option<DiscogsPreview>,
        #[serde(skip_serializing_if = "Option::is_none")]
        discogs_status: Option<&'static str>,
    },
}

#[derive(Serialize)]
struct DiscogsPreview {
    mime: &'static str,
    bytes: Vec<u8>,
    ttl_seconds: u32,
}

fn discogs_result(id: u64, include_preview: bool, requested_token: Option<String>) -> UpdateResult {
    #[cfg(feature = "fetch")]
    let (preview, discogs_status) = if include_preview {
        match requested_token.or_else(|| {
            std::env::var("AEDE_DISCOGS_TOKEN")
                .ok()
                .filter(|value| !value.trim().is_empty())
        }) {
            Some(token) => {
                discogs_preview_result(aede_core::discogs::download_label_image(id, token.trim()))
            }
            None => (None, Some("token_required")),
        }
    } else {
        (None, None)
    };
    #[cfg(not(feature = "fetch"))]
    let (preview, discogs_status) = {
        let _ = (include_preview, requested_token);
        (None, None)
    };
    UpdateResult::Discogs {
        discogs_url: aede_core::discogs::label_url(id),
        preview,
        discogs_status,
    }
}

#[cfg(feature = "fetch")]
fn discogs_preview_result(
    result: Result<Option<aede_core::coverart::RenderedImage>, aede_core::discogs::LabelImageError>,
) -> (Option<DiscogsPreview>, Option<&'static str>) {
    match result {
        Ok(Some(image)) => (
            Some(DiscogsPreview {
                mime: if image.format == "png" {
                    "image/png"
                } else {
                    "image/jpeg"
                },
                bytes: image.bytes,
                ttl_seconds: 3600,
            }),
            None,
        ),
        Ok(None) => (None, Some("missing")),
        Err(aede_core::discogs::LabelImageError::Authentication) => {
            (None, Some("authentication_required"))
        }
        Err(aede_core::discogs::LabelImageError::Unavailable) => (None, Some("unavailable")),
    }
}

fn target(state: &ApiState, reference: &EntityRef) -> Result<(Identity, Option<Origin>), ApiError> {
    with_catalog(
        state,
        reference.kind,
        Some(&reference.key),
        |catalog, sources, reader| {
            let id = reference.resolve(catalog).ok_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "label_not_found",
                    "no matching identity in this catalogue",
                )
            })?;
            let identity =
                resolve(catalog, sources, reader, reference.kind, id)?.ok_or_else(unavailable)?;
            let retained = identity.retained_origin(&state.data_dir).or_else(|| {
                if reference.kind == EntityKind::Artist {
                    artwork::artist_folders(catalog, sources, id, &state.data_dir)
                        .into_iter()
                        .any(|path| {
                            artwork::beside(path, aede_core::coverart::Kind::Logo).is_some()
                        })
                        .then_some(Origin::Manual)
                } else {
                    artwork::label_logo(catalog, sources, id, &state.data_dir).map(|_| {
                        Origin::Fanart {
                            source: "https://fanart.tv/".into(),
                        }
                    })
                }
            });
            Ok((identity, retained))
        },
    )
}

async fn update(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Option<UpdateResult>>, ApiError> {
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
    // JSON byte arrays use at most four bytes per source byte. Keep the normal
    // small request limit for other administrator operations.
    let body = tokio::time::timeout(
        Duration::from_secs(5),
        axum::body::to_bytes(
            request.into_body(),
            4 * label_logo::MAX_IMPORT_BYTES + 16 * 1024,
        ),
    )
    .await
    .map_err(|_| {
        error(
            StatusCode::REQUEST_TIMEOUT,
            "request_timeout",
            "logo upload did not finish",
        )
    })?
    .map_err(|_| invalid_image())?;
    let update: Update = jobs::decode(&body).map_err(|_| invalid_image())?;
    bounded_text(&update.reference, "ref", MAX_REFERENCE_BYTES)?;
    let reference = EntityRef::parse_token(&update.reference)
        .filter(|reference| matches!(reference.kind, EntityKind::Label | EntityKind::Artist))
        .ok_or_else(|| invalid_query("provide a label or artist reference"))?;

    if update.preview || update.candidate.is_some() {
        let actor = access
            .session
            .as_ref()
            .map(|session| session.owner.clone())
            .unwrap_or_else(|| "installation".into());
        let value = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            review::run(&state, &access, &actor, &reference, update)
        })
        .await
        .map_err(|_| storage_error())??;
        return Ok(Json(value));
    }
    if update.kind.is_some() || update.accept.is_some() {
        return Err(invalid_image());
    }

    #[cfg(feature = "fetch")]
    let requested_token = checked_discogs_token(&update, &reference)?;
    #[cfg(not(feature = "fetch"))]
    let requested_token = None;

    let before = reference.clone();
    let Json((identity, existing)) =
        inspection::inspect(state.clone(), move |state| target(state, &before)).await?;
    if existing.is_some() {
        auth::confirm_access(&state, &access)?;
        return Ok(Json(existing.map(UpdateResult::Saved)));
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let discogs_fallback = update.discogs_fallback;
        let discogs_image = update.discogs_image;
        let search = match update.bytes {
            Some(bytes) => SearchResult::Logo(Logo::manual(&bytes).map_err(|_| invalid_image())?),
            None => find(&identity, update)?,
        };
        let logo = match search {
            SearchResult::Logo(logo) => logo,
            SearchResult::DiscogsPage(id) if discogs_fallback => {
                let result = discogs_result(id, discogs_image, requested_token);
                auth::confirm_access(&state, &access)?;
                let (latest, existing) = target(&state, &reference)?;
                if identity != latest {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "label_logo_changed",
                        "label identity changed; retry after refreshing",
                    ));
                }
                return Ok(Json(Some(
                    existing.map(UpdateResult::Saved).unwrap_or(result),
                )));
            }
            _ => {
                auth::confirm_access(&state, &access)?;
                return Ok(Json(None));
            }
        };
        let _lock = StoreLock::try_acquire(&state.data_dir).map_err(|failure| {
            if failure.kind() == std::io::ErrorKind::WouldBlock {
                error(
                    StatusCode::CONFLICT,
                    "store_busy",
                    "Aède data is busy; retry after the current write",
                )
            } else {
                storage_error()
            }
        })?;
        let (latest, existing) = target(&state, &reference)?;
        auth::confirm_access(&state, &access)?;
        if identity != latest {
            return Err(error(
                StatusCode::CONFLICT,
                "label_logo_changed",
                "label identity changed; retry after refreshing",
            ));
        }
        if let Some(existing) = existing {
            return Ok(Json(Some(UpdateResult::Saved(existing))));
        }
        if !logo
            .publish(&state.data_dir, &identity)
            .map_err(|failure| {
                eprintln!("Label logo publication failed: {failure}");
                storage_error()
            })?
        {
            return identity
                .retained_origin(&state.data_dir)
                .map(|origin| Json(Some(UpdateResult::Saved(origin))))
                .ok_or_else(storage_error);
        }
        state.artwork_revision.fetch_add(1, Ordering::Release);
        let _ = state
            .events
            .send(CatalogEvent::CatalogChanged { scanned_at: None });
        Ok(Json(Some(UpdateResult::Saved(logo.origin))))
    })
    .await
    .map_err(|_| unavailable())?
}

#[cfg(feature = "fetch")]
fn checked_discogs_token(
    update: &Update,
    reference: &EntityRef,
) -> Result<Option<String>, ApiError> {
    let Some(token) = &update.discogs_token else {
        return Ok(None);
    };
    if reference.kind != EntityKind::Label
        || !update.discogs_fallback
        || !update.discogs_image
        || update.bytes.is_some()
    {
        return Err(invalid_query(
            "a Discogs token requires an explicit label image fallback",
        ));
    }
    aede_core::discogs::validate_token(token)
        .map_err(|_| invalid_query("invalid Discogs access token"))?;
    Ok(Some(token.clone()))
}

#[cfg(feature = "fetch")]
fn find(identity: &Identity, update: Update) -> Result<SearchResult, ApiError> {
    use aede_core::fanarttv;
    if update
        .service_keys
        .as_ref()
        .is_some_and(|keys| !keys.valid() || keys.acoustid.is_some())
    {
        return Err(invalid_query("invalid Fanart.tv application key"));
    }
    static SEARCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _search = SEARCH.try_lock().map_err(|_| inspection::busy())?;
    let key = update
        .service_keys
        .and_then(|keys| keys.fanarttv)
        .or_else(fanarttv::key);
    identity.fetch_logo(key.as_deref()).map_err(|failure| {
        eprintln!("Logo lookup failed: {failure}");
        error(
            StatusCode::BAD_GATEWAY,
            "label_logo_lookup",
            "a logo provider could not complete the search",
        )
    })
}

#[cfg(not(feature = "fetch"))]
fn find(_identity: &Identity, _update: Update) -> Result<SearchResult, ApiError> {
    Err(error(
        StatusCode::NOT_IMPLEMENTED,
        "label_logo_lookup",
        "this Aède build does not include provider lookups",
    ))
}

fn invalid_image() -> ApiError {
    error(
        StatusCode::BAD_REQUEST,
        "label_logo_invalid_image",
        "provide a valid JPEG or PNG image up to 1 MiB",
    )
}

fn storage_error() -> ApiError {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "label_logo_storage",
        "the label logo could not be saved",
    )
}

#[cfg(all(test, feature = "fetch"))]
#[path = "label_logos_request_tests.rs"]
mod tests;

#[path = "artwork_review.rs"]
pub(crate) mod review;
