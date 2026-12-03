//! Authenticated edition-scoped EAC reads and explicit cancellable file verification.
use super::*;
use aede_core::rip_eac::Source;
use std::sync::atomic::Ordering;

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/analysis/eac", get(read))
        .route("/api/admin/v1/analysis/eac", post(verify))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(rename = "ref")]
    reference: String,
}
fn source(state: &ApiState, reference: &str) -> Result<Source, ApiError> {
    bounded_text(reference, "ref", MAX_REFERENCE_BYTES)?;
    let held = state.catalog.blocking_read();
    let catalog = held.as_ref().ok_or_else(unavailable)?;
    let id = catalog::filter_reference(catalog, reference, EntityKind::Release)?;
    Source::new(catalog, catalog.release(id).ok_or_else(unavailable)?)
        .map_err(|_| invalid_query("EAC album exceeds supported bounds"))
}
fn failure(_: String) -> ApiError {
    error(
        StatusCode::CONFLICT,
        "eac_unavailable",
        "EAC sources could not be read or changed; refresh the album",
    )
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<Json<aede_core::rip_eac::Report>, ApiError> {
    let Query(query) = input.map_err(|e| invalid_query(e.body_text()))?;
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        auth::confirm_access(state, &identity)?;
        let captured = source(state, &query.reference)?;
        // Raw free-form journals cannot be projected onto a filtered artist graph.
        if parental::filters_catalogue(state) {
            return Ok(aede_core::rip_eac::Report {
                reference: query.reference,
                logs: vec![],
                checked_at: None,
                current: false,
            });
        }
        let mut report = captured.inspect(&state.data_dir).map_err(failure)?;
        if captured != source(state, &query.reference)? {
            return Err(failure("changed".into()));
        }
        auth::confirm_access(state, &identity)?;
        report.reference = query.reference;
        Ok(report)
    })
    .await
}
async fn verify(State(state): State<ApiState>, request: Request) -> Result<Response, ApiError> {
    let (parts, bytes) = jobs::administrative_body(&state, request, 16 * 1024).await?;
    let query: Selection = jobs::decode(&bytes)?;
    let reference = query.reference.clone();
    let captured = inspection::inspect(state.clone(), move |state| {
        let principal = parts.extensions.get::<auth::Principal>().cloned();
        if let Some(principal) = principal.as_ref() {
            auth::recheck(state, principal)?;
        }
        if parental::filters_catalogue(state) {
            return Err(error(
                StatusCode::FORBIDDEN,
                "eac_filtered_account",
                "EAC verification requires an unfiltered account",
            ));
        }
        Ok((
            source(state, &query.reference)?,
            state.parental.catalog_revision(),
            principal,
        ))
    })
    .await?
    .0;
    let (captured, revision, principal) = captured;
    if let Some(principal) = principal.as_ref() {
        auth::recheck(&state, principal)?;
    }
    jobs::enqueue_named_background(
        state,
        "eac_verify",
        Some(reference),
        move |state, cancel, id| {
            let cancelled =
                || cancel.load(Ordering::Acquire) || revision != state.parental.catalog_revision();
            let report = captured.verify(&state.data_dir, &cancelled, &mut |done, total| {
                let _ = jobs::progress(
                    &state,
                    id,
                    jobs::NativeProgress {
                        phase: "eac",
                        done,
                        total,
                        analyzed: done,
                        ..Default::default()
                    },
                );
            });
            if cancelled() {
                return Ok(jobs::JobOutput {
                    exit_code: 130,
                    ..Default::default()
                });
            }
            let report=report.map_err(|_|"EAC verification failed: unreadable, changed or unsupported source; refresh the album".to_owned())?;
            let count: usize = report.logs.iter().map(|l| l.checks.len()).sum();
            Ok(jobs::JobOutput {
                stdout: serde_json::json!({"checked":count,"current":report.current}).to_string(),
                ..Default::default()
            })
        },
    )
}
#[cfg(test)]
#[path = "rip_eac_tests.rs"]
mod tests;
