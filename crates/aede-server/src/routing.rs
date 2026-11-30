//! HTTP route registration.

use super::*;

pub(super) fn router(state: ApiState, address: SocketAddr) -> Router {
    router_with_policy(state, OriginPolicy::Local(address))
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;

/// HTTPS administration requires a named administrator session, never a legacy token.
pub(super) fn remote_router(mut state: ApiState, authority: RemoteAuthority) -> Router {
    if let Some(admin) = state.admin.as_mut() {
        admin.token.clear();
    }
    router_with_policy(state, OriginPolicy::Remote(authority))
}

fn application_routes(admin_enabled: bool) -> Router<ApiState> {
    let mut routes = Router::new()
        .route("/", get(landing::page))
        .route("/api/v1/status", get(status))
        .route("/api/v1/library", get(library))
        .route("/api/v1/artists", get(artists))
        .route("/api/v1/releases", get(releases))
        .route("/api/v1/tracks", get(tracks))
        .route("/api/v1/recordings", get(recordings))
        .route("/api/v1/entities", get(entity))
        .route("/api/v1/events", get(events))
        .route("/api/v1/activity", get(activity))
        .merge(accounts_api::routes())
        .merge(personal::account_routes())
        .merge(playback_api::routes())
        .merge(exports::routes())
        .merge(crate::parental::http::routes())
        .merge(subsonic::routes())
        .merge(catalog_commands::routes())
        .merge(catalogue_evidence::routes(admin_enabled))
        .route("/api/v1/credit-audit", get(credit_audit::read))
        .merge(inspection::routes())
        .merge(lyrics::routes())
        .merge(booklets::routes())
        .merge(rip_eac::routes())
        .merge(waveform::routes())
        .merge(audio_features::routes())
        .merge(presentation::routes())
        .merge(artwork::routes())
        .merge(label_logos::routes(admin_enabled))
        .merge(analysis_report::routes());
    if admin_enabled {
        routes = routes
            .route("/api/admin/v1/scan", post(jobs::scan_route))
            .route(
                "/api/admin/v1/analysis/import",
                post(analysis_upload::import).get(analysis_upload::availability),
            )
            .merge(jobs::routes())
            .merge(library_tools::routes())
            .merge(source_review::routes())
            .merge(file_tags::routes())
            .merge(network_audio::routes())
            .merge(personal::routes());
        #[cfg(feature = "fetch")]
        {
            routes = routes.merge(contributor_portraits::routes());
        }
    }
    routes
        .method_not_allowed_fallback(method_not_allowed)
        .fallback(not_found)
}

fn router_with_policy(state: ApiState, policy: OriginPolicy) -> Router {
    use tower::ServiceExt;
    let remote = matches!(policy, OriginPolicy::Remote(_));
    let access_log = access_log::AccessLog::from_environment();
    let mut template = application_routes(state.admin.is_some());
    if access_log.is_some() {
        template = template.layer(middleware::from_fn(access_log::label));
    }
    let mut routes =
        Router::new().fallback(move |State(state): State<ApiState>, request: Request| {
            let template = template.clone();
            async move {
                let principal = request.extensions().get::<auth::Principal>().cloned();
                let path = request.uri().path();
                let private_read = matches!(
                    *request.method(),
                    axum::http::Method::GET | axum::http::Method::HEAD
                ) && matches!(
                    path,
                    "/api/me/v1/listen-later"
                        | "/api/me/v1/annotations"
                        | "/api/me/v1/moods"
                        | "/api/me/v1/search"
                        | "/api/me/v1/collection"
                        | "/api/admin/v1/collection"
                        | "/api/me/v1/collections"
                        | "/api/admin/v1/collections"
                        | "/api/me/v1/collection/albums"
                        | "/api/me/v1/collection/members"
                        | "/api/me/v1/folders"
                        | "/api/me/v1/folders/content"
                        | "/api/me/v1/presentation/playback"
                        | "/api/me/v1/history"
                        | "/api/admin/v1/history"
                        | "/api/me/v1/home-statistics"
                        | "/api/me/v1/album-listening"
                );
                // These routes never project catalogue contents. A catalogue refresh must
                // not invalidate their replies or force a projection for supervised users.
                let catalog_independent = matches!(
                    path,
                    "/api/v1/status"
                        | "/api/me/v1/parental"
                        | "/api/me/v1/parental/lease"
                        | "/api/me/v1/preferences"
                        | "/api/me/v1/radio-note"
                        | "/api/me/v1/external-listening"
                );
                let export = matches!(
                    path,
                    "/api/me/v1/exports/plan" | "/api/me/v1/exports/original"
                );
                let defer_graph =
                    private_read || catalog_independent || export || path == "/api/me/v1/playback";
                let api_read = request.uri().path().starts_with("/api/")
                    && (matches!(
                        *request.method(),
                        axum::http::Method::GET | axum::http::Method::HEAD
                    ) || (request.method() == axum::http::Method::POST
                        && request.uri().path() == "/api/v1/presentation/biography-links"));
                let identity = auth::SocketIdentity {
                    session: principal.clone(),
                    administrative: request
                        .extensions()
                        .get::<auth::AdministrativeAccess>()
                        .is_some(),
                };
                let scoped = match principal {
                    Some(owner)
                        if !request.uri().path().starts_with("/api/auth/")
                            && !request.uri().path().starts_with("/api/admin/")
                            && !request.uri().path().starts_with("/api/me/v1/parental") =>
                    {
                        crate::parental::scoped(
                            state,
                            owner.owner,
                            owner.role == aede_core::accounts::Role::Administrator,
                            !defer_graph,
                        )
                        .await
                    }
                    _ => Ok(state),
                };
                let scoped = match scoped {
                    Ok(state) => state,
                    Err(error) => return error.into_response(),
                };
                if let Err(error) = crate::parental::route_allowed(&scoped, request.uri().path()) {
                    return error.into_response();
                }
                if !defer_graph
                    && requires_graph(path)
                    && let Err(error) = runtime::ensure_graph(&scoped).await
                {
                    return error.into_response();
                }
                let response = match template.with_state(scoped.clone()).oneshot(request).await {
                    Ok(response) => response,
                    Err(never) => match never {},
                };
                // Reads can outlive logout or account activation, including
                // administrator/anonymous reads with no parental projection.
                if scoped.parental_scope.is_some() || api_read {
                    let for_check = scoped.clone();
                    if let Err(error) = crate::parental::blocking(&scoped, move || {
                        auth::confirm_access(&for_check, &identity)?;
                        if catalog_independent {
                            crate::parental::confirm(&for_check)
                        } else {
                            crate::parental::finish(&for_check)
                        }
                    })
                    .await
                    {
                        return error.into_response();
                    }
                }
                response
            }
        });
    if remote {
        routes = routes.layer(middleware::from_fn_with_state(
            state.clone(),
            enforce_remote_request_budget,
        ));
    }
    let routes = routes
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::enforce_accounts,
        ))
        .layer(middleware::from_fn_with_state(policy, enforce_origin))
        .with_state(state);
    match access_log {
        Some(log) => routes.layer(middleware::from_fn_with_state(log, access_log::record)),
        None => routes,
    }
}

fn requires_graph(path: &str) -> bool {
    !path.starts_with("/api/auth/")
        && !matches!(
            path,
            "/" | "/api/v1/library"
                | "/api/v1/events"
                | "/api/v1/activity"
                | "/api/v1/presentation/artists"
                | "/api/v1/presentation/facets"
                | "/api/v1/presentation/albums"
                | "/api/v1/presentation/tracks"
                | "/api/v1/presentation/biography-links"
                | "/api/v1/booklets"
                | "/api/v1/album-videos"
                | "/api/v1/lyrics"
                | "/api/v1/waveform"
                | "/api/v1/labels"
                | "/api/v1/label-logos/missing"
                | "/api/admin/v1/label-logo"
                | "/api/v1/label"
                | "/api/v1/artwork"
                | "/api/v1/artwork/missing"
        )
}
