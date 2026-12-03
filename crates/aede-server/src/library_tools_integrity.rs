//! Explicit global integrity work and bounded duplicate reports over shared observations.
use super::*;
use aede_core::{
    integrity_duplicates::{self, Kind as DuplicateKind},
    integrity_run,
    integrity_sources::{self, Selection as Physical},
    integrity_store::{self, Store},
};
use std::{collections::BTreeMap, path::Path, sync::atomic::Ordering};

#[cfg(test)]
const ROOT: &str = "/api/admin/v1/library-tools/integrity";
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/api/admin/v1/library-tools/integrity",
            get(read).post(start),
        )
        .route(
            "/api/admin/v1/library-tools/integrity/duplicates",
            get(duplicates),
        )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    offset: usize,
    #[serde(default = "page_size")]
    limit: usize,
    #[serde(default)]
    status: String,
}
fn page_size() -> usize {
    50
}
fn unavailable_integrity() -> ApiError {
    error(
        StatusCode::CONFLICT,
        "integrity_unavailable",
        "integrity references are unavailable or changed; refresh the report",
    )
}
fn snapshot(state: &ApiState, access: &Access) -> Result<(Catalog, Store, Physical), ApiError> {
    confirm(state, access)?;
    if parental::filters_catalogue(state) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "integrity_filtered_account",
            "integrity administration requires an unfiltered account",
        ));
    }
    let catalog = state
        .catalog
        .blocking_read()
        .as_ref()
        .ok_or_else(unavailable)?
        .clone();
    let store = integrity_store::load(&state.data_dir)
        .map_err(|_| unavailable_integrity())?
        .unwrap_or_default();
    let selection = Physical::new(&catalog, &store).map_err(|_| unavailable_integrity())?;
    Ok((catalog, store, selection))
}
fn file_row(
    file: &integrity_sources::File,
    store: &Store,
    selection: &Physical,
    kind: DuplicateKind,
) -> Value {
    // A current file hash cannot date an acoustic fingerprint retained by an older catalogue scan.
    let state = if matches!(kind, DuplicateKind::Acoustic) {
        None
    } else {
        store.files.get(&file.path)
    };
    let current = state
        .and_then(|s| s.last.stamp.as_ref())
        .is_some_and(|stamp| {
            selection.unavailable(Path::new(&file.path)).is_none()
                && integrity_sources::stamp(Path::new(&file.path)).as_ref() == Ok(stamp)
        });
    value!({"id":file.id,"path":file.path,"reference":file.reference,"title":file.title,"current":current,
        "reference_digest":state.and_then(|s|s.reference.as_ref()),"reference_at":state.and_then(|s|s.reference_at),"last":state.map(|s|&s.last)})
}
async fn read(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(page) = Query::<Page>::try_from_uri(request.uri())
        .map_err(|_| refused("invalid integrity page"))?;
    if !(1..=200).contains(&page.limit)
        || !matches!(
            page.status.as_str(),
            "" | "pending"
                | "reference"
                | "unchanged"
                | "changed"
                | "missing"
                | "unreadable"
                | "unavailable"
        )
    {
        return Err(refused("invalid integrity filter"));
    }
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state,move |state|{
        let(catalog,store,selection)=snapshot(state,&access)?;
        let mut counts=BTreeMap::<&str,usize>::new();
        for file in &selection.files {*counts.entry(store.files.get(&file.path).map_or("pending",|s|s.last.status.as_str())).or_default()+=1;}
        let files:Vec<_>=selection.files.iter().filter(|file|page.status.is_empty() || store.files.get(&file.path).map_or("pending",|s|s.last.status.as_str())==page.status).collect();
        let items=files.iter().skip(page.offset).take(page.limit).map(|file|file_row(file,&store,&selection,DuplicateKind::File)).collect::<Vec<_>>();
        confirm(state,&access)?;
        Ok(value!({"version":1,"scanned_at":catalog.scanned_at,"offset":page.offset,"limit":page.limit,"total":files.len(),"library_total":selection.files.len(),"counts":counts,"last_run":store.runs.last(),"history":store.runs.iter().rev().take(10).collect::<Vec<_>>(),"items":items}))
    }).await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    mode: integrity_run::Mode,
    #[serde(default)]
    audio: bool,
}
async fn start(State(state): State<ApiState>, request: Request) -> Result<Response, ApiError> {
    personal::no_query(&request)?;
    let (parts, bytes) = jobs::administrative_body(&state, request, 16384).await?;
    let options: Check = jobs::decode(&bytes)?;
    let (catalog, revision, principal) = inspection::inspect(state.clone(), move |state| {
        let principal = parts.extensions.get::<auth::Principal>().cloned();
        if let Some(principal) = principal.as_ref() {
            auth::recheck(state, principal)?;
        }
        if parental::filters_catalogue(state) {
            return Err(error(
                StatusCode::FORBIDDEN,
                "integrity_filtered_account",
                "integrity administration requires an unfiltered account",
            ));
        }
        Ok((
            state
                .catalog
                .blocking_read()
                .as_ref()
                .ok_or_else(unavailable)?
                .clone(),
            state.parental.catalog_revision(),
            principal,
        ))
    })
    .await?
    .0;
    if let Some(principal) = principal.as_ref() {
        auth::recheck(&state, principal)?;
    }
    jobs::enqueue_named_background(state, "integrity_check", None, move |state, cancel, id| {
        let cancelled =
            || cancel.load(Ordering::Acquire) || revision != state.parental.catalog_revision();
        let run = integrity_run::check(
            &catalog,
            &state.data_dir,
            options.mode,
            options.audio,
            &cancelled,
            &mut |done, total| {
                let _ = jobs::progress(
                    &state,
                    id,
                    jobs::NativeProgress {
                        phase: "integrity",
                        done,
                        total,
                        analyzed: done,
                        ..Default::default()
                    },
                );
            },
        )
        .map_err(|_| {
            "integrity work failed; references were preserved; inspect the integrity report"
                .to_owned()
        })?;
        Ok(jobs::JobOutput {
            exit_code: if run.cancelled { 130 } else { 0 },
            stdout: serde_json::to_string(&run).map_err(|_| "invalid integrity result")?,
            ..Default::default()
        })
    })
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Duplicates {
    #[serde(default)]
    offset: usize,
    #[serde(default = "page_size")]
    limit: usize,
    kind: DuplicateKind,
}
async fn duplicates(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(page) = Query::<Duplicates>::try_from_uri(request.uri())
        .map_err(|_| refused("invalid duplicate page"))?;
    if !(1..=50).contains(&page.limit) {
        return Err(refused("invalid duplicate evidence kind"));
    }
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state,move |state|{
        let(catalog,store,selection)=snapshot(state,&access)?;
        let groups=integrity_duplicates::groups(&catalog,&store,&selection,page.kind);
        let items=groups.iter().skip(page.offset).take(page.limit).map(|group|value!({"id":group.id,"kind":page.kind,"total":group.files.len(),"items":group.files.iter().take(100).map(|f|file_row(f,&store,&selection,page.kind)).collect::<Vec<_>>() })).collect::<Vec<_>>();
        confirm(state,&access)?;
        Ok(value!({"version":1,"kind":page.kind,"offset":page.offset,"limit":page.limit,"total":groups.len(),"library_total":selection.files.len(),"items":items}))
    }).await
}

#[cfg(test)]
#[path = "library_tools_integrity_tests.rs"]
mod tests;
