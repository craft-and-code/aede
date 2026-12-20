//! Catalogue-wide coverage, with the same status rules as the CLI.
use super::*;
use aede_core::credit_coverage::{self, CreditCounts};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    offset: Option<String>,
    limit: Option<String>,
    status: Option<String>,
}

pub(super) async fn read(
    State(state): State<ApiState>,
    selection: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let Query(selection) = selection.map_err(|failure| invalid_query(failure.body_text()))?;
    personal::empty_body(&personal::body(request).await?)?;
    let (offset, limit) = page_bounds(selection.offset.as_deref(), selection.limit.as_deref())?;
    if selection.status.as_deref().is_some_and(|status| {
        !matches!(
            status,
            "waiting" | "unidentified" | "untrusted" | "empty" | "credited"
        )
    }) {
        return Err(invalid_query("unknown credit status"));
    }
    inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let sources = inspection::held_sources(state)?;
        let recordings = credit_coverage::recordings(catalog, &sources);
        let editions = credit_coverage::editions(catalog, &sources);
        let mut recording_summary = CreditCounts::default();
        let mut edition_summary = CreditCounts::default();
        for recording in &recordings {
            recording_summary.add(recording.status);
        }
        let mut rows = Vec::new();
        let mut total = 0;
        for edition in editions {
            edition_summary.add(edition.status);
            let Some(release) = catalog.release(edition.release_id) else { continue; };
            let mut counts = CreditCounts::default();
            for recording in credit_coverage::recordings_on_release(catalog, release, &recordings) {
                counts.add(recording.status);
            }
            let edition_status = edition.status.as_str();
            if let Some(status) = selection.status.as_deref() {
                let covered = match status {
                    "waiting" => counts.waiting,
                    "unidentified" => counts.unidentified,
                    "untrusted" => counts.untrusted,
                    "empty" => counts.empty,
                    _ => counts.credited,
                };
                if edition_status != status && covered == 0 { continue; }
            }
            if total >= offset && rows.len() < limit {
                let reference = EntityRef::of(catalog, EntityKind::Release, release.id)
                    .ok_or_else(unavailable)?;
                rows.push(json!({
                    "reference":reference.to_token(),
                    "title":release.title,
                    "artist":release.album_artist_id.and_then(|id| catalog.artist(id)).map(|artist| &artist.name),
                    "artist_reference": release.album_artist_id.and_then(|id| EntityRef::of(catalog, EntityKind::Artist, id)).map(|reference| reference.to_token()),
                    "recordings":counts,
                    "edition_status":edition_status
                }));
            }
            total += 1;
        }
        Ok(json!({
            "recordings":recording_summary,"editions":edition_summary,
            "items":rows,"total":total,"offset":offset,"limit":limit
        }))
    }).await
}

#[cfg(test)]
#[path = "credit_audit_tests.rs"]
mod tests;
