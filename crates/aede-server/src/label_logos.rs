//! Missing label artwork and explicit administrator imports.
use super::*;
use aede_core::label_logo::{self, Identity, Logo, Origin};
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
    let sources = inspection::held_sources(&state.data_dir)?;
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
    #[cfg(feature = "fetch")]
    service_keys: Option<FetchServiceKeys>,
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
) -> Result<Json<Option<Origin>>, ApiError> {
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
    let update: Update = serde_json::from_slice(&body).map_err(|_| invalid_image())?;
    bounded_text(&update.reference, "ref", MAX_REFERENCE_BYTES)?;
    let reference = EntityRef::parse_token(&update.reference)
        .filter(|reference| matches!(reference.kind, EntityKind::Label | EntityKind::Artist))
        .ok_or_else(|| invalid_query("provide a label or artist reference"))?;

    let before = reference.clone();
    let Json((identity, existing)) =
        inspection::inspect(state.clone(), move |state| target(state, &before)).await?;
    if existing.is_some() {
        auth::confirm_access(&state, &access)?;
        return Ok(Json(existing));
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let logo = match update.bytes {
            Some(bytes) => Some(Logo::manual(&bytes).map_err(|_| invalid_image())?),
            None => find(&identity, update)?,
        };
        let Some(logo) = logo else {
            auth::confirm_access(&state, &access)?;
            return Ok(Json(None));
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
            return Ok(Json(Some(existing)));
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
                .map(|origin| Json(Some(origin)))
                .ok_or_else(storage_error);
        }
        state.artwork_revision.fetch_add(1, Ordering::Release);
        let _ = state
            .events
            .send(CatalogEvent::CatalogChanged { scanned_at: None });
        Ok(Json(Some(logo.origin)))
    })
    .await
    .map_err(|_| unavailable())?
}

#[cfg(feature = "fetch")]
fn find(identity: &Identity, update: Update) -> Result<Option<Logo>, ApiError> {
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
fn find(_identity: &Identity, _update: Update) -> Result<Option<Logo>, ApiError> {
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
