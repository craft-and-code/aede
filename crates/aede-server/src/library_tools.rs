//! Explicit administrator catalogue maintenance; domain rules stay in aede-core.
use super::*;
use aede_core::{
    json,
    sources::{self, Sources},
    user::{self, UserData},
};
use serde_json::{Value, json as value};
use std::hash::{Hash, Hasher};
#[cfg(feature = "fetch")]
#[path = "library_tools_acoustid.rs"]
mod acoustid;
#[path = "library_tools_credits.rs"]
mod credits;
#[path = "library_tools_disc_names.rs"]
mod disc_names;
#[path = "library_tools_documents.rs"]
mod documents;
#[path = "library_tools_film_chapters.rs"]
mod film_chapters;
#[path = "library_tools_integrity.rs"]
mod integrity;
#[path = "library_tools_maintenance.rs"]
mod maintenance;
#[path = "library_tools_merges.rs"]
mod merges;
#[cfg(test)]
#[path = "library_tools_tests.rs"]
mod tests;

pub(super) fn routes() -> Router<ApiState> {
    let routes = Router::new();
    #[cfg(feature = "fetch")]
    let routes = routes.merge(acoustid::routes());
    routes
        .merge(credits::routes())
        .merge(merges::routes())
        .merge(disc_names::routes())
        .merge(film_chapters::routes())
        .merge(documents::routes())
        .merge(integrity::routes())
        .merge(maintenance::routes())
}
struct Access {
    identity: auth::SocketIdentity,
    owner: String,
}
fn access(state: &ApiState, request: &Request) -> Result<Access, ApiError> {
    require_admin(state, request)?;
    let principal = request.extensions().get::<auth::Principal>().cloned();
    let owner = principal
        .as_ref()
        .map(|p| p.owner.clone())
        .unwrap_or_else(|| user::LOCAL_USER.into());
    Ok(Access {
        owner,
        identity: auth::SocketIdentity {
            session: principal,
            administrative: request
                .extensions()
                .get::<auth::AdministrativeAccess>()
                .is_some(),
        },
    })
}
fn confirm(state: &ApiState, access: &Access) -> Result<(), ApiError> {
    auth::confirm_access(state, &access.identity)
}
fn storage() -> ApiError {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "library_tools_unavailable",
        "catalogue maintenance data could not be read or saved",
    )
}
fn refused(message: impl Into<String>) -> ApiError {
    error(StatusCode::BAD_REQUEST, "library_tools_refused", message)
}
fn changed() -> ApiError {
    error(
        StatusCode::CONFLICT,
        "library_tools_changed",
        "data changed; review the current preview before applying",
    )
}
fn lock(state: &ApiState) -> Result<StoreLock, ApiError> {
    StoreLock::try_acquire(&state.data_dir).map_err(lock_error)
}
fn lock_error(failure: std::io::Error) -> ApiError {
    if failure.kind() == std::io::ErrorKind::WouldBlock {
        error(StatusCode::CONFLICT, "store_busy", "Aède data is busy")
    } else {
        storage()
    }
}
struct Held {
    _lock: StoreLock,
    catalog: Catalog,
    personal: UserData,
    sources: Sources,
}
fn held(state: &ApiState, access: &Access) -> Result<Held, ApiError> {
    load_held(state, access, lock(state)?)
}
fn held_read(state: &ApiState, access: &Access) -> Result<Held, ApiError> {
    let guard = StoreLock::try_read(&state.data_dir).map_err(lock_error)?;
    load_held(state, access, guard)
}
fn load_held(state: &ApiState, access: &Access, guard: StoreLock) -> Result<Held, ApiError> {
    confirm(state, access)?;
    Ok(Held {
        _lock: guard,
        catalog: store::load(&store::catalog_path(&state.data_dir))
            .map_err(|_| storage())?
            .ok_or_else(unavailable)?,
        personal: user::load(&user::user_path(&state.data_dir))
            .map_err(|_| storage())?
            .unwrap_or_default(),
        sources: {
            #[cfg(all(test, unix))]
            state.source_read_pause.before_read();
            sources::load_all(&sources::sources_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default()
        },
    })
}
fn stamp(value: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    format!("{:016x}", h.finish())
}
fn revision(held: &Held) -> String {
    stamp(&format!(
        "{}|{}|{}",
        store::to_json(&held.catalog).to_string_compact(),
        user::to_json(&UserData {
            same_artist: held.personal.same_artist.clone(),
            ..Default::default()
        })
        .to_string_compact(),
        sources::to_json(&held.sources).to_string_compact()
    ))
}
fn checked_revision(held: &Held, wanted: &str) -> Result<(), ApiError> {
    if revision(held) != wanted {
        Err(changed())
    } else {
        Ok(())
    }
}
fn parse(text: &str) -> Result<json::Json, ApiError> {
    json::parse_unique_keys(text).map_err(|_| refused("invalid Aède JSON document"))
}

fn text(value: &str, max: usize) -> Result<(), ApiError> {
    if value.trim().is_empty() || value.len() > max || value.chars().any(char::is_control) {
        Err(refused("invalid or oversized text"))
    } else {
        Ok(())
    }
}
