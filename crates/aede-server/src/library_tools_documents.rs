//! Bounded administrator document transfer, with preview-bound explicit application.
use super::*;
use aede_core::{backup, conclusions, portable_rules};
const MAX_DOCUMENT: usize = 64 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Backup,
    Catalog,
    Graph,
    Albums,
    Tracks,
    Sources,
    Rules,
    SourceTemplate,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    kind: Kind,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    kind: Kind,
    document: String,
    #[serde(default)]
    apply: bool,
    revision: Option<String>,
    document_revision: Option<String>,
    #[serde(default)]
    preserve_local_admin: bool,
}
fn require_installation_backup(access: &Access) -> Result<(), ApiError> {
    if !access.identity.administrative {
        return Err(error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "installation backups require the trusted installation operator; use /api/me/v1/backup for this account",
        ));
    }
    Ok(())
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route(
        "/api/admin/v1/library-tools/documents",
        get(export).post(import),
    )
}
async fn upload(request: Request) -> Result<Upload, ApiError> {
    let bytes = tokio::time::timeout(
        Duration::from_secs(30),
        axum::body::to_bytes(request.into_body(), 2 * MAX_DOCUMENT + 1024),
    )
    .await
    .map_err(|_| refused("document upload timed out"))?
    .map_err(|_| refused("document upload exceeds 64 MiB"))?;
    let input: Upload = jobs::decode(&bytes).map_err(|_| refused("invalid document upload"))?;
    if input.document.len() > MAX_DOCUMENT {
        return Err(refused("document exceeds 64 MiB"));
    }
    Ok(input)
}
fn export_document(
    state: &ApiState,
    access: &Access,
    kind: Kind,
) -> Result<(String, &'static str), ApiError> {
    if matches!(kind, Kind::Backup) {
        require_installation_backup(access)?;
    }
    let _guard = StoreLock::try_read(&state.data_dir).map_err(lock_error)?;
    confirm(state, access)?;
    if matches!(kind, Kind::Backup) {
        let backup = backup::capture(&state.data_dir);
        // This route promises a complete archive and has no CLI partial-recovery summary.
        if matches!(backup.catalog, backup::Part::Unreadable(_))
            || matches!(backup.conclusions, backup::Part::Unreadable(_))
            || matches!(backup.user, backup::Part::Unreadable(_))
            || matches!(backup.sources, backup::Part::Unreadable(_))
            || matches!(backup.accounts, backup::Part::Unreadable(_))
            || matches!(backup.parental, backup::Part::Unreadable(_))
            || matches!(backup.integrity, backup::Part::Unreadable(_))
            || matches!(backup.physical_photos, backup::Part::Unreadable(_))
        {
            return Err(storage());
        }
        if backup.is_empty() {
            return Err(refused("nothing to back up"));
        }
        return Ok((
            backup::to_json(&backup).to_string_pretty(),
            "aede-backup.aede",
        ));
    }
    let (document, name) = match kind {
        Kind::Sources => {
            let evidence = sources::load_all(&sources::sources_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default();
            (
                sources::to_json(&evidence).to_string_pretty(),
                "aede-sources.json",
            )
        }
        Kind::Rules => {
            let personal = user::load(&user::user_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default();
            let evidence = sources::load_all(&sources::sources_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default();
            (
                portable_rules::to_json(
                    &portable_rules::for_owner(&personal, &access.owner),
                    &evidence,
                )
                .to_string_pretty(),
                "aede-rules.json",
            )
        }
        Kind::Graph => {
            let catalog = store::load(&store::catalog_path(&state.data_dir))
                .map_err(|_| storage())?
                .ok_or_else(unavailable)?;
            let personal = user::load(&user::user_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default();
            let evidence = sources::load(&sources::sources_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default();
            let gathered = conclusions::load(&conclusions::conclusions_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_else(|| conclusions::Conclusions::from_catalog(&catalog));
            let personal = aede_core::catalog_export::personal_for_owner(&personal, &access.owner);
            (
                aede_core::catalog_export::graph_document(
                    &catalog,
                    &evidence,
                    &personal,
                    &gathered,
                    &access.owner,
                )
                .to_string_pretty(),
                "aede-graph.json",
            )
        }
        Kind::Catalog | Kind::Albums | Kind::Tracks | Kind::SourceTemplate => {
            let path = store::catalog_path(&state.data_dir);
            let catalog = match kind {
                Kind::Catalog | Kind::SourceTemplate => store::load_catalog_only(&path),
                _ => store::load(&path),
            }
            .map_err(|_| storage())?
            .ok_or_else(unavailable)?;
            match kind {
                Kind::Catalog => (
                    store::to_json(&catalog).to_string_pretty(),
                    "aede-catalog.json",
                ),
                Kind::Albums => {
                    let ids = catalog.releases.iter().map(|r| r.id).collect::<Vec<_>>();
                    let (header, rows) = aede_core::catalog_export::album_rows(&catalog, &ids);
                    (
                        aede_core::catalog_export::csv(&header, &rows, ','),
                        "aede-albums.csv",
                    )
                }
                Kind::Tracks => {
                    let ids = catalog.tracks.iter().map(|r| r.id).collect::<Vec<_>>();
                    let (header, rows) = aede_core::catalog_export::track_rows(&catalog, &ids);
                    (
                        aede_core::catalog_export::csv(&header, &rows, ','),
                        "aede-tracks.csv",
                    )
                }
                Kind::SourceTemplate => (
                    sources::to_json(&portable_rules::source_template(&catalog, "manual", &[]))
                        .to_string_pretty(),
                    "aede-manual-sources.json",
                ),
                _ => return Err(storage()),
            }
        }
        Kind::Backup => return Err(storage()),
    };
    confirm(state, access)?;
    Ok((document, name))
}
async fn export(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(selection) = Query::<Selection>::try_from_uri(request.uri())
        .map_err(|_| refused("invalid export kind"))?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        let (document, filename) = export_document(state, &access, selection.kind)?;
        if document.len() > MAX_DOCUMENT {
            return Err(refused("export exceeds 64 MiB"));
        }
        Ok(value!({"document":document,"filename":filename}))
    })
    .await
}
fn preview(held: &backup::Backup) -> Value {
    fn part<T>(part: &backup::Part<T>) -> &'static str {
        match part {
            backup::Part::Held(_) => "replace",
            backup::Part::Empty => "preserve",
            backup::Part::Unreadable(_) => "unreadable_preserved",
        }
    }
    value!({"catalog":part(&held.catalog),"conclusions":part(&held.conclusions),"personal":part(&held.user),"sources":part(&held.sources),"accounts":part(&held.accounts),"parental":part(&held.parental),"integrity":part(&held.integrity),"physical_photos":part(&held.physical_photos),"made_at":held.made_at})
}
fn preview_revision(
    current: Option<&backup::Backup>,
    input: &Upload,
    state: &ApiState,
    access: &Access,
) -> Result<String, ApiError> {
    let retained_sources = || {
        sources::load_all(&sources::sources_path(&state.data_dir))
            .map(|held| held.as_ref().map_or(json::Json::Null, sources::to_json))
            .map_err(|_| storage())
    };
    let affected = match input.kind {
        Kind::Sources => retained_sources()?,
        Kind::Rules => {
            let personal = user::load(&user::user_path(&state.data_dir))
                .map_err(|_| storage())?
                .unwrap_or_default();
            let mut choices = portable_rules::to_json(
                &portable_rules::for_owner(&personal, &access.owner),
                &Sources::default(),
            );
            choices.set("exported_at", 0u32.into());
            choices.set("sources", retained_sources()?);
            let collection_ids = personal
                .collections
                .iter()
                .map(|row| row.id.as_str())
                .collect::<std::collections::BTreeSet<_>>();
            choices.set(
                "collection_ids",
                json::Json::Arr(collection_ids.into_iter().map(Into::into).collect()),
            );
            choices
        }
        Kind::Backup => {
            let mut stable = backup::to_json(current.ok_or_else(storage)?);
            stable.set("made_at", 0u32.into());
            stable
        }
        _ => return Err(refused("this format cannot be imported")),
    };
    Ok(stamp(&format!(
        "{:?}|{}|{}",
        input.kind,
        input.preserve_local_admin,
        affected.to_string_compact()
    )))
}
fn restore(
    state: &ApiState,
    access: &Access,
    input: &Upload,
    parsed: &json::Json,
    current: &backup::Backup,
) -> Result<(Value, bool), ApiError> {
    let mut incoming = backup::from_json(parsed).map_err(|_| refused("invalid Aède backup"))?;
    if incoming.is_empty() {
        return Err(refused("nothing can be restored"));
    }
    let mut summary = preview(&incoming);
    if input.preserve_local_admin {
        require_installation_backup(access)?;
        let retained = current.accounts.held().ok_or_else(storage)?;
        let account = retained
            .all()
            .iter()
            .find(|account| account.id == user::LOCAL_USER)
            .ok_or_else(storage)?;
        if let Some(accounts) = incoming.accounts.held() {
            let mut accounts = accounts.clone();
            accounts
                .preserve_local_administrator(retained, &account.username)
                .map_err(refused)?;
            incoming.accounts = backup::Part::Held(accounts);
            summary["managed_principal_preserved"] = value!(true);
        }
    }
    backup::preflight(&incoming, &state.data_dir)
        .map_err(|_| refused("restore destination is unavailable or unsafe"))?;
    if !input.apply {
        return Ok((summary, false));
    }
    let _maintenance = state.jobs.reserve_maintenance()?;
    if state.scan_activity.is_running() {
        return Err(error(
            StatusCode::CONFLICT,
            "library_restore_busy",
            "a scan is active",
        ));
    }
    let _audio = state
        .playback_slots
        .clone()
        .try_acquire_many_owned(MAX_PLAYBACKS as u32)
        .map_err(|_| {
            error(
                StatusCode::CONFLICT,
                "library_restore_busy",
                "stop playback before restoring",
            )
        })?;
    let _network = state.network_audio.maintenance_ready()?;
    confirm(state, access)?;
    backup::restore_to(&incoming, &state.data_dir).map_err(|_| storage())?;
    let catalog_target = incoming.catalog.held().is_some();
    let conclusions_target = incoming.conclusions.held().is_some();
    if !catalog_target && !conclusions_target {
        summary["catalog_reload"] = value!("not_needed");
        return Ok((summary, incoming.accounts.held().is_some()));
    }
    if conclusions_target {
        // A missing catalogue must not bypass readback of restored conclusions.
        conclusions::load(&conclusions::conclusions_path(&state.data_dir))
            .map_err(|_| storage())?
            .ok_or_else(storage)?;
    }
    if (!catalog_target && matches!(current.catalog, backup::Part::Unreadable(_)))
        || (!conclusions_target && matches!(current.conclusions, backup::Part::Unreadable(_)))
    {
        // A preserved unreadable part cannot turn successful independent
        // recovery into failure. Targeted parts still require a valid readback.
        if catalog_target {
            store::load_catalog_only(&store::catalog_path(&state.data_dir))
                .map_err(|_| storage())?
                .ok_or_else(storage)?;
        }
        summary["catalog_reload"] = value!("unavailable");
        let _ = state.events.send(CatalogEvent::Error {
            operation: "catalog_reload",
            code: "catalog_reload_failed",
            message: "backup parts were restored; a preserved unreadable catalogue or conclusions store prevents reloading the catalogue".into(),
        });
        return Ok((summary, incoming.accounts.held().is_some()));
    }
    let restored = store::load(&store::catalog_path(&state.data_dir)).map_err(|_| storage())?;
    if catalog_target && restored.is_none() {
        return Err(storage());
    }
    let scanned_at = restored.as_ref().map(|c| c.scanned_at);
    {
        let mut published = state.catalog.blocking_write();
        *published = restored;
        state.parental.invalidate();
        let stamp = runtime::storage_stamp(&store::catalog_path(&state.data_dir));
        *state.sqlite_scan.blocking_write() =
            scanned_at.filter(|_| stamp.is_some_and(|stamp| stamp.sqlite));
        *state.loaded_stamp.blocking_write() = stamp;
    }
    let _ = state
        .events
        .send(CatalogEvent::CatalogChanged { scanned_at });
    summary["catalog_reload"] = value!("reloaded");
    Ok((summary, incoming.accounts.held().is_some()))
}
fn import_sources(
    state: &ApiState,
    access: &Access,
    parsed: &json::Json,
    apply: bool,
) -> Result<Value, ApiError> {
    let mut evidence = sources::load_all(&sources::sources_path(&state.data_dir))
        .map_err(|_| storage())?
        .unwrap_or_default();
    let incoming = sources::from_json(parsed).map_err(|_| refused("invalid sources document"))?;
    let count = incoming.records.len();
    let (added, updated, decisions) = portable_rules::merge_sources(&mut evidence, incoming);
    if apply {
        confirm(state, access)?;
        sources::save(&evidence, &sources::sources_path(&state.data_dir)).map_err(|_| storage())?;
    }
    Ok(value!({"records":count,"added":added,"updated":updated,"decisions":decisions}))
}
fn import_rules(
    state: &ApiState,
    access: &Access,
    parsed: &json::Json,
    apply: bool,
) -> Result<Value, ApiError> {
    let mut personal = user::load(&user::user_path(&state.data_dir))
        .map_err(|_| storage())?
        .unwrap_or_default();
    let mut evidence = sources::load_all(&sources::sources_path(&state.data_dir))
        .map_err(|_| storage())?
        .unwrap_or_default();
    let (mut incoming, source) = portable_rules::parse(parsed).map_err(refused)?;
    portable_rules::reown(&mut incoming, &access.owner);
    // Installation-wide filing statements retain the legacy owner used by scan.
    for rule in &mut incoming.same_artist {
        rule.owner = user::LOCAL_USER.into();
    }
    let report = user::merge(&mut personal, incoming);
    let (added, updated, decisions) = portable_rules::merge_sources(&mut evidence, source);
    if apply {
        confirm(state, access)?;
        portable_rules::save(&state.data_dir, &personal, &evidence).map_err(|_| storage())?;
    }
    Ok(
        value!({"added":report.added,"updated":report.updated,"kept":report.kept,"collections":report.collections,"source_changes":added+updated+decisions,"scan_required":true}),
    )
}
async fn import(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    // Reserve capacity before buffering the large document envelope.
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| inspection::busy())?;
    let input = upload(request).await?;
    if matches!(input.kind, Kind::Backup) {
        require_installation_backup(&access)?;
    }
    let reload = state.reload_gate.clone().lock_owned().await;
    inspection::inspect_admitted(state, permit, move |state| {
        let _reload = reload;
        let _guard = lock(state)?;
        confirm(state, &access)?;
        let current = matches!(input.kind, Kind::Backup).then(|| backup::capture(&state.data_dir));
        let revision = preview_revision(current.as_ref(), &input, state, &access)?;
        let document_revision = stamp(&input.document);
        if input.apply && (input.revision.as_deref() != Some(&revision) || input.document_revision.as_deref() != Some(&document_revision)) { return Err(changed()); }
        if input.preserve_local_admin && !matches!(input.kind, Kind::Backup) {
            return Err(refused("administrator preservation applies to backup restoration only"));
        }
        let parsed = parse(&input.document)?;
        let (summary, reconnect_required) = match input.kind {
            Kind::Backup => restore(state, &access, &input, &parsed, current.as_ref().ok_or_else(storage)?)?,
            Kind::Sources => (import_sources(state, &access, &parsed, input.apply)?, false),
            Kind::Rules => (import_rules(state, &access, &parsed, input.apply)?, false),
            _ => return Err(refused("this format cannot be imported")),
        };
        if input.apply { state.parental.invalidate(); } else { confirm(state, &access)?; }
        Ok(value!({"revision":revision,"document_revision":document_revision,"summary":summary,"applied":input.apply,"reconnect_required":reconnect_required}))
    }).await
}
