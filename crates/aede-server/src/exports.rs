//! Explicit original-audio exports reuse the copy plan and revocable media transport.
use crate::*;
use aede_core::copy::{self, Extras, Recipe};
use aede_core::user;
use axum::http::HeaderMap;
use serde_json::{Value, json};

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/exports/plan", post(plan))
        .route("/api/me/v1/exports/original", get(original))
}

/// Raw originals cannot enforce supervised playback schedules after export.
pub(super) fn admit(state: &ApiState, principal: &auth::Principal) -> Result<(), ApiError> {
    auth::recheck(state, principal)?;
    auth::require_mutation(principal)?;
    if parental::snapshot(state, &principal.owner)?.policy.enabled {
        return Err(parental::refused("artist_blocked"));
    }
    Ok(())
}

pub(crate) fn admit_selected(
    state: &ApiState,
    principal: &auth::Principal,
    selected: &EntityRef,
) -> Result<(), ApiError> {
    admit(state, principal)?;
    let (_guard, catalog, data) = personal::locked_personal_read(state)?;
    let canonical = selected
        .resolve(&catalog)
        .and_then(|id| EntityRef::of(&catalog, EntityKind::Track, id))
        .ok_or_else(unavailable)?;
    if !user::AlbumSelection::new(&data, &principal.owner).includes(&canonical, None) {
        return Err(error(
            StatusCode::CONFLICT,
            "export_selection_changed",
            "the track is now unchecked; refresh the export preview",
        ));
    }
    admit(state, principal)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    references: Vec<String>,
    format: Option<String>,
    extras: Option<String>,
    #[serde(default)]
    omit_hidden: bool,
}

fn track_reference(token: &str) -> Result<EntityRef, ApiError> {
    EntityRef::parse_token(token)
        .filter(|value| value.kind == EntityKind::Track && token.len() <= MAX_REFERENCE_BYTES)
        .ok_or_else(|| invalid_query("a bounded track reference is required"))
}

async fn plan(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    personal::no_query(&request)?;
    let principal = auth::request_principal(&request)?;
    let selection: Selection = personal::json_body(request).await?;
    if selection.references.is_empty() || selection.references.len() > 200 {
        return Err(invalid_query(
            "select between 1 and 200 tracks per export plan",
        ));
    }
    let target = match selection.format.as_deref() {
        None | Some("original") => None,
        Some(value) => Some(
            copy::transcode::Target::parse(value)
                .ok_or_else(|| invalid_query("unsupported export conversion format"))?,
        ),
    };
    let extras = match selection.extras.as_deref() {
        None | Some("none") => Extras::None,
        Some("all") => Extras::All,
        _ => return Err(invalid_query("export extras must be none or all")),
    };
    let to_read = state.clone();
    let result = parental::blocking(&state, move || {
        admit(&to_read, &principal)?;
        let references = selection
            .references
            .iter()
            .map(|token| track_reference(token))
            .collect::<Result<Vec<_>, _>>()?;
        let plan_for = |catalog: &Catalog, policy: Option<&user::AlbumSelection>| {
            let result = plan_selection(
                catalog,
                &to_read.data_dir,
                &selection.references,
                &references,
                target,
                extras,
                policy,
            )?;
            admit(&to_read, &principal)?;
            Ok(result)
        };
        if selection.omit_hidden {
            // Keep the completed catalogue/user snapshot so moved omissions are reconciled.
            let (_guard, catalog, data) = personal::locked_personal_read(&to_read)?;
            let policy = user::AlbumSelection::new(&data, &principal.owner);
            return plan_for(&catalog, Some(&policy));
        }
        if let Some(answer) = runtime::sqlite_page(&to_read, |reader| {
            let catalog = reader
                .track_sources(&references)
                .map_err(runtime::sqlite_read_failed)?;
            plan_for(&catalog, None)
        })? {
            return Ok(answer);
        }
        let held = to_read.catalog.blocking_read();
        plan_for(held.as_ref().ok_or_else(unavailable)?, None)
    })
    .await?;
    Ok(Json(result))
}

fn plan_selection(
    catalog: &Catalog,
    data_dir: &std::path::Path,
    tokens: &[String],
    references: &[EntityRef],
    target: Option<copy::transcode::Target>,
    extras: Extras,
    policy: Option<&user::AlbumSelection>,
) -> Result<Value, ApiError> {
    let mut omitted = Vec::new();
    let mut tracks = Vec::new();
    let mut originals = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (token, reference) in tokens.iter().zip(references) {
        let id = reference.resolve(catalog).ok_or_else(unavailable)?;
        if !seen.insert(id) {
            return Err(invalid_query("duplicate track reference"));
        }
        let canonical = EntityRef::of(catalog, EntityKind::Track, id).ok_or_else(unavailable)?;
        if policy.is_some_and(|policy| !policy.includes(&canonical, None)) {
            omitted.push(token.clone());
            continue;
        }
        let source =
            playback_api::source_from_catalog(catalog, reference).map_err(|_| unavailable())?;
        if source.sacd.is_some()
            && target.is_some_and(|target| {
                !matches!(
                    target,
                    copy::transcode::Target::Flac | copy::transcode::Target::Wav
                )
            })
        {
            return Err(invalid_query(
                "SACD tracks export as DFF or explicit PCM24 FLAC/WAV",
            ));
        }
        let stamp = subsonic::media::source_stamp(&source).map_err(|_| {
            error(
                StatusCode::CONFLICT,
                "export_unavailable",
                "the original audio has changed or is unavailable; refresh the catalogue",
            )
        })?;
        tracks.push(id);
        originals.push((token, source, stamp));
    }
    let recipe = Recipe {
        dsd_pcm_rate: Default::default(),
        extras,
        restrict_names: true,
        convert: None,
        quality: None,
    };
    let companion_excluded = if extras == Extras::All {
        let private = std::path::absolute(data_dir).map_err(|_| unavailable())?;
        let private = private.canonicalize().unwrap_or(private);
        let mut excluded = catalog.excluded.clone();
        excluded.push(private.to_str().ok_or_else(unavailable)?.to_owned());
        Some(excluded)
    } else {
        None
    };
    let plan = copy::plan_streamed_originals(
        catalog,
        &tracks,
        &recipe,
        companion_excluded.as_deref().unwrap_or(&catalog.excluded),
    );
    if !plan.rejected.is_empty() || !plan.rootless.is_empty() {
        return Err(unavailable());
    }
    let mut rows = Vec::new();
    let mut anchors = Vec::new();
    for (token, source, stamp) in originals {
        if target == Some(copy::transcode::Target::Wav)
            && let Some(sacd) = source.sacd
        {
            copy::sacd_wave_size_with_rate(
                sacd,
                source.file.properties.channels,
                recipe.dsd_pcm_rate,
            )
            .map_err(invalid_query)?;
        }
        let item = plan
            .items
            .iter()
            .find(|item| item.source_key().as_deref() == Some(source.reference.key.as_str()))
            .ok_or_else(unavailable)?;
        let components: Vec<_> = item
            .relative
            .components()
            .map(|part| {
                part.as_os_str()
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(unavailable)
            })
            .collect::<Result<_, _>>()?;
        let key: Vec<_> = components
            .iter()
            .map(|part| copy::names::portable_key(part))
            .collect();
        let output = copy::staged_output_path(&source.file, &components.join("/"), target)
            .map_err(invalid_query)?;
        let output_components: Vec<_> = output
            .components()
            .map(|part| {
                part.as_os_str()
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(unavailable)
            })
            .collect::<Result<_, _>>()?;
        let output_key: Vec<_> = output_components
            .iter()
            .map(|part| copy::names::portable_key(part))
            .collect();
        anchors.push((token.clone(), source.path.clone(), item.relative.clone()));
        rows.push(json!({"reference":token,"components":components,"key":key,"output_components":output_components,"output_key":output_key,"bytes":item.size,"stamp":stamp}));
    }
    let mut answer =
        json!({"version":1,"scanned_at":catalog.scanned_at,"items":rows,"roots":catalog.roots});
    if let Some(excluded) = companion_excluded {
        answer["extras"] = companion_plan(catalog, &excluded, &plan.items, &anchors)?;
    }
    if policy.is_some() {
        answer["omitted_references"] = json!(omitted);
    }
    Ok(answer)
}

/// The shared copy planner owns file selection and naming; folder reads retain revocable identities.
fn companion_plan(
    catalog: &Catalog,
    excluded: &[String],
    items: &[copy::Item],
    anchors: &[(String, std::path::PathBuf, std::path::PathBuf)],
) -> Result<Value, ApiError> {
    let scope =
        aede_core::folders::Scope::new(&catalog.roots, excluded).map_err(|_| unavailable())?;
    let mut rows = Vec::new();
    for item in items
        .iter()
        .filter(|item| item.kind != copy::ItemKind::Audio)
    {
        if rows.len() >= 2048 {
            return Err(invalid_query("too many companion files in one export plan"));
        }
        let (anchor, _, _) = anchors
            .iter()
            .filter(|(_, source, relative)| {
                source.parent().is_some_and(|folder| {
                    item.source
                        .strip_prefix(folder)
                        .is_ok_and(|rest| rest.components().count() <= 2)
                }) && relative.parent().is_some_and(|folder| {
                    item.relative
                        .strip_prefix(folder)
                        .is_ok_and(|rest| rest.components().count() <= 2)
                })
            })
            .min_by_key(|(_, source, _)| std::cmp::Reverse(source.components().count()))
            .ok_or_else(unavailable)?;
        let (id, _) = scope
            .selector_for_path(&item.source)
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let (size, revision) = scope.file_revision(&id).map_err(|_| unavailable())?;
        if size != item.size {
            return Err(unavailable());
        }
        let components: Vec<_> = item
            .relative
            .components()
            .map(|part| {
                part.as_os_str()
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(unavailable)
            })
            .collect::<Result<_, _>>()?;
        let key: Vec<_> = components
            .iter()
            .map(|part| copy::names::portable_key(part))
            .collect();
        rows.push(json!({"anchor":anchor,"id":id,"revision":revision,"bytes":size,"components":components,"key":key}));
    }
    Ok(json!(rows))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Original {
    stamp: String,
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    omit_hidden: bool,
}
async fn original(State(state): State<ApiState>, request: Request) -> Result<Response, ApiError> {
    let principal = auth::request_principal(&request)?;
    let Query(query): Query<Original> = Query::try_from_uri(request.uri())
        .map_err(|_| invalid_query("invalid original reference"))?;
    let reference = track_reference(&query.reference)?;
    let headers: HeaderMap = request.headers().clone();
    personal::empty_body(&personal::body(request).await?)?;
    let to_check = state.clone();
    let captured = principal.clone();
    let selected = reference.clone();
    parental::blocking(&state, move || {
        if query.omit_hidden {
            admit_selected(&to_check, &captured, &selected)
        } else {
            admit(&to_check, &captured)
        }
    })
    .await?;
    let identity = if query.omit_hidden {
        subsonic::media::MediaIdentity::SelectedExport {
            principal,
            track: reference.clone(),
        }
    } else {
        subsonic::media::MediaIdentity::Session(principal)
    };
    subsonic::media::response_for(state, identity, reference, headers, true, Some(query.stamp))
        .await
        .map_err(|failure| {
            if failure.code == 10 {
                return invalid_query(failure.message);
            }
            error(
                StatusCode::CONFLICT,
                "export_unavailable",
                "original audio is unavailable or authorization changed; refresh and retry",
            )
        })
}

#[cfg(test)]
#[path = "exports_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "exports_visibility_tests.rs"]
mod visibility_tests;
