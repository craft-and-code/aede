//! Explicit administrator import of a report supplied by the client.
use super::*;
use aede_core::{analysis, clock, conclusions};

const MAX_REPORT: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    report: String,
    archive_for: Option<String>,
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
    let Upload {
        report,
        archive_for,
    } = jobs::decode(&bytes)
        .map_err(|_| invalid_query("expected a FlacCompagnon report document"))?;
    if report.len() > MAX_REPORT {
        return Err(invalid_query("analysis report exceeds 16 MiB"));
    }
    let worker = admission::queued(&state.reserved.analysis)
        .await
        .ok_or_else(inspection::busy)?;
    // A report in the queue must not hold up an unrelated catalogue publication.
    let reload = state.reload_gate.clone().lock_owned().await;
    inspection::inspect_admitted(state.clone(), worker, move |state| {
        let _permit = permit;
        let _reload = reload;
        let document = report;
        let report = analysis::parse_report(&document)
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
        let archival = archive_for.as_deref().map(|token| {
            if token.len() > MAX_REFERENCE_BYTES {
                return Err(invalid_query("invalid archive album"));
            }
            let reference = EntityRef::parse_token(token)
                .filter(|reference| reference.kind == EntityKind::Release)
                .ok_or_else(|| invalid_query("invalid archive album"))?;
            let album = reference.resolve(&catalog).ok_or_else(|| invalid_query("unknown archive album"))?;
            analysis::archive::plan(&catalog, &report, album).map_err(|_| error(StatusCode::BAD_REQUEST, "analysis_archive_scope", "the report cannot be archived for this album; check its files and album folders"))
        }).transpose()?;
        let summary = analysis::merge_into(&mut catalog, report.files, clock::now_seconds());
        let conclusions_path = conclusions::conclusions_path(&state.data_dir);
        let output = conclusions::stage_analyses(&catalog, &conclusions_path).map_err(|_| storage_error())?;
        auth::confirm_access(state, &identity)?;
        let archived = archival.as_ref().map(|plan| plan.save(&document).map(|path| path.is_some()))
            .transpose().map_err(|_| error(StatusCode::CONFLICT, "analysis_archive_failed", "the report could not be copied to the music folder; check its access and existing files"))?;
        if let Some(output) = output {
            output.publish().map_err(|_| storage_error())?;
        }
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
            "stale":summary.stale,"older":summary.older,"archived":archived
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AvailabilityQuery {
    #[serde(rename = "ref")]
    reference: String,
}

pub(super) async fn availability(
    State(state): State<ApiState>,
    query: Result<Query<AvailabilityQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&state, &request)?;
    let Query(query) = query.map_err(|_| invalid_query("select an album"))?;
    let reference = EntityRef::parse_token(&query.reference)
        .filter(|reference| {
            reference.kind == EntityKind::Release && query.reference.len() <= MAX_REFERENCE_BYTES
        })
        .ok_or_else(|| invalid_query("select a bounded album reference"))?;
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    let worker = admission::queued(&state.reserved.analysis)
        .await
        .ok_or_else(inspection::busy)?;
    inspection::inspect_admitted(state.clone(), worker, move |state| {
        auth::confirm_access(state, &identity)?;
        let held = state.catalog.blocking_read();
        let catalog = held.as_ref().ok_or_else(unavailable)?;
        let id = reference.resolve(catalog).ok_or_else(unavailable)?;
        use analysis::archive::ReportStatus;
        let status = analysis::archive::report_status(catalog, id).map_err(|_| storage_error())?;
        auth::confirm_access(state, &identity)?;
        Ok(serde_json::json!({
            "reference": reference.to_token(),
            "report_present": status == ReportStatus::Present,
            "folder_available": status != ReportStatus::MissingFolder,
        }))
    })
    .await
}
