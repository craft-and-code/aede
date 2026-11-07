//! Explicit administrator import of a report supplied by the client.
use super::*;
use aede_core::{analysis, clock, conclusions};

const MAX_REPORT: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    report: String,
}

pub(super) async fn import(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&state, &request)?;
    personal::no_query(&request)?;
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    static UPLOAD_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = UPLOAD_SLOTS.try_acquire().map_err(|_| inspection::busy())?;
    let bytes = tokio::time::timeout(
        Duration::from_secs(20),
        axum::body::to_bytes(request.into_body(), 2 * MAX_REPORT + 1024),
    )
    .await
    .map_err(|_| {
        error(
            StatusCode::REQUEST_TIMEOUT,
            "request_timeout",
            "analysis upload did not finish",
        )
    })?
    .map_err(|_| invalid_query("analysis upload is malformed or too large"))?;
    let Upload { report } = serde_json::from_slice(&bytes)
        .map_err(|_| invalid_query("expected a FlacCompagnon report document"))?;
    if report.len() > MAX_REPORT {
        return Err(invalid_query("analysis report exceeds 16 MiB"));
    }
    let reload = state.reload_gate.clone().lock_owned().await;
    inspection::inspect(state.clone(), move |state| {
        let _permit = permit;
        let _reload = reload;
        let report = analysis::parse_report(&report)
            .map_err(|_| invalid_query("invalid FlacCompagnon analysis report"))?;
        if report.files.is_empty() {
            return Err(invalid_query("analysis report contains no file paths"));
        }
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
        auth::confirm_access(state, &identity)?;
        let path = store::catalog_path(&state.data_dir);
        let mut catalog = store::load(&path)
            .map_err(|_| storage_error())?
            .ok_or_else(unavailable)?;
        let summary = analysis::merge_into(&mut catalog, report.files, clock::now_seconds());
        let conclusions_path = conclusions::conclusions_path(&state.data_dir);
        let mut gathered = conclusions::load(&conclusions_path)
            .map_err(|_| storage_error())?
            .unwrap_or_default();
        gathered.update_from_catalog(&catalog);
        auth::confirm_access(state, &identity)?;
        conclusions::save(&gathered, &conclusions_path).map_err(|_| storage_error())?;
        let scanned_at = catalog.scanned_at;
        {
            let mut published = state.catalog.blocking_write();
            *published = Some(catalog);
            state.parental.invalidate();
        }
        *state.loaded_stamp.blocking_write() = runtime::storage_stamp(&path);
        let _ = state.events.send(CatalogEvent::CatalogChanged {
            scanned_at: Some(scanned_at),
        });
        Ok(serde_json::json!({
            "matched":summary.matched,"moved":summary.moved,"waiting":summary.waiting,
            "stale":summary.stale,"older":summary.older
        }))
    })
    .await
}

fn storage_error() -> ApiError {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "store_error",
        "analysis data could not be read or saved",
    )
}

#[cfg(test)]
#[path = "analysis_upload_tests.rs"]
mod tests;
