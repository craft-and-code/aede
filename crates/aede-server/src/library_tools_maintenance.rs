//! Preview-bound selective forgetting. Audio files, original reports and integrity references are never deleted.
use super::*;
use aede_core::maintenance;
#[cfg(test)]
const ROOT: &str = "/api/admin/v1/library-tools/forget";
#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Sources,
    Analyses,
}
#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    kind: Kind,
    source: Option<String>,
    #[serde(default)]
    pending: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    kind: Kind,
    source: Option<String>,
    #[serde(default)]
    pending: bool,
    #[serde(default)]
    offset: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apply {
    #[serde(deserialize_with = "jobs::object")]
    filter: Filter,
    revision: String,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route(
        "/api/admin/v1/library-tools/forget",
        get(preview).post(apply),
    )
}
fn checked(filter: &Filter) -> Result<(), ApiError> {
    if matches!(filter.kind, Kind::Sources) && filter.pending {
        return Err(refused("pending applies to analyses only"));
    }
    if let Some(source) = &filter.source {
        text(source, 256)?;
    }
    Ok(())
}
fn items(held: &Held, filter: &Filter) -> Vec<maintenance::Item> {
    match filter.kind {
        Kind::Sources => maintenance::source_items(&held.sources, filter.source.as_deref()),
        Kind::Analyses => {
            maintenance::analysis_items(&held.catalog, filter.source.as_deref(), filter.pending)
        }
    }
}
fn token(held: &Held, filter: &Filter) -> Result<String, ApiError> {
    Ok(stamp(&format!(
        "{}:{}:{}",
        revision(held),
        serde_json::to_string(filter).map_err(|_| storage())?,
        aede_core::conclusions::to_json(&aede_core::conclusions::Conclusions::from_catalog(
            &held.catalog
        ))
        .to_string_compact()
    )))
}
fn admission(state: &ApiState, access: &Access) -> Result<(), ApiError> {
    confirm(state, access)?;
    if parental::filters_catalogue(state) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "maintenance_filtered_account",
            "maintenance requires an unfiltered administrator",
        ));
    }
    Ok(())
}
async fn preview(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(input) = Query::<Preview>::try_from_uri(request.uri())
        .map_err(|_| refused("invalid forgetting preview"))?;
    let filter = Filter {
        kind: input.kind,
        source: input.source,
        pending: input.pending,
    };
    checked(&filter)?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state,move|state|{
        admission(state,&access)?;
        let guard=StoreLock::try_read(&state.data_dir).map_err(lock_error)?;
        let held=load_held(state,&access,guard)?;
        let rows=items(&held,&filter);
        let all=items(&held,&Filter{source:None,pending:false,kind:filter.kind.clone()});
        let mut counts=std::collections::BTreeMap::<&str,usize>::new();
        for row in &rows{*counts.entry(row.kind).or_default()+=1;}
        let providers:std::collections::BTreeSet<_>=all.iter().map(|i|i.source.as_str()).collect();
        let result=value!({"version":1,"revision":token(&held,&filter)?,"filter":filter,"offset":input.offset,"limit":50,"total":rows.len(),"counts":counts,"providers":providers,"items":rows.iter().skip(input.offset).take(50).collect::<Vec<_>>(),"scan_required":matches!(filter.kind,Kind::Sources)});
        admission(state,&access)?;
        Ok(result)
    }).await
}
async fn apply(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    let input: Apply = jobs::decode(&personal::body(request).await?)
        .map_err(|_| refused("invalid forgetting confirmation"))?;
    checked(&input.filter)?;
    let reload = state.reload_gate.clone().lock_owned().await;
    inspection::inspect(state,move|state|{
        let _reload=reload;
        admission(state,&access)?;
        let _maintenance=state.jobs.reserve_maintenance().map_err(|_|error(StatusCode::CONFLICT,"library_maintenance_busy","stop active jobs before forgetting retained evidence"))?;
        if state.scan_activity.is_running(){return Err(error(StatusCode::CONFLICT,"store_busy","a scan is active"));}
        let mut held=held(state,&access)?;
        if input.revision!=token(&held,&input.filter)? {return Err(changed());}
        let count=items(&held,&input.filter).len();
        if count==0 {return Err(refused("nothing selected to forget"));}
        match input.filter.kind {
            Kind::Sources=>{
                maintenance::forget_sources(&mut held.sources,input.filter.source.as_deref());
                admission(state,&access)?;
                sources::save(&held.sources,&sources::sources_path(&state.data_dir)).map_err(|_|storage())?;
                state.parental.invalidate();
            },
            Kind::Analyses=>{
                maintenance::forget_analyses(&mut held.catalog,input.filter.source.as_deref(),input.filter.pending,&[]);
                admission(state,&access)?;
                let path = aede_core::conclusions::conclusions_path(&state.data_dir);
                aede_core::conclusions::save_analyses(&held.catalog, &path).map_err(|_|storage())?;
                // Refresh memory after saving so another read cannot retain the removed analyses.
                let mut published=state.catalog.blocking_write();
                *published=Some(held.catalog.clone());
                *state.loaded_stamp.blocking_write()=runtime::storage_stamp(&store::catalog_path(&state.data_dir));
                state.parental.invalidate();
                let _=state.events.send(CatalogEvent::CatalogChanged{scanned_at:Some(held.catalog.scanned_at)});
            }
        }
        Ok(value!({"applied":true,"removed":count,"scan_required":matches!(input.filter.kind,Kind::Sources)}))
    }).await
}
#[cfg(test)]
#[path = "library_tools_maintenance_tests.rs"]
mod tests;
