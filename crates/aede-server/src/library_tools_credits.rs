use super::*;
use aede_core::{credit_edit, graph};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    offset: usize,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Add {
        #[serde(rename = "reference")]
        scope: String,
        artist: String,
        #[serde(default)]
        artist_mbid: String,
        role: String,
        instrument: Option<String>,
        revision: String,
    },
    Exclude {
        id: String,
        excluded: bool,
        revision: String,
    },
    Remove {
        id: String,
        revision: String,
    },
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/admin/v1/library-tools/credits", get(list).post(edit))
}
async fn list(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    let Query(selection) = Query::<Selection>::try_from_uri(request.uri())
        .map_err(|_| refused("expected one credit scope"))?;
    text(&selection.reference, MAX_REFERENCE_BYTES)?;
    let target = EntityRef::parse_token(&selection.reference)
        .filter(|r| {
            matches!(
                r.kind,
                EntityKind::Recording | EntityKind::Work | EntityKind::Release
            )
        })
        .ok_or_else(|| refused("invalid credit scope"))?;
    personal::empty_body(&personal::body(request).await?)?;
    inspection::inspect(state, move |state| {
        let held = held_read(state, &access)?;
        // Graph credit targets use EntityRef::of. Resolve the requested alias once,
        // rather than resolving every graph endpoint against the whole catalogue.
        let resolved = if target.kind == EntityKind::Release {
            credit_edit::resolve_edition(&held.catalog, &target.key).map_err(refused)?
        } else {
            target.resolve(&held.catalog)
        };
        let canonical = match resolved {
            Some(id) => EntityRef::of(&held.catalog, target.kind, id).ok_or_else(unavailable)?,
            // Some works are only known through retained source edges.
            None if target.kind == EntityKind::Work => target.clone(),
            None => {
                return Err(crate::catalog_commands::ambiguous_musicbrainz_identity(&held.catalog, &target)
                    .unwrap_or_else(|| error(
                        StatusCode::NOT_FOUND,
                        "credit_scope_not_found",
                        "no local recording or edition matches this credit scope",
                    )));
            }
        };
        let edges: Vec<_> = graph::edges(&held.catalog, &held.sources).into_iter()
            .filter(|edge| {
                let endpoint = &edge.reference.target;
                edge.reference.kind.starts_with("credit:")
                    && (endpoint == &target
                        || endpoint == &canonical
                        || (target.kind == EntityKind::Work
                            && endpoint.kind == EntityKind::Work
                            && aede_core::musicbrainz::same_id(&target.key, &endpoint.key)))
            })
            .collect();
        let items = edges.iter().skip(selection.offset).take(200).map(|edge| {
            value!({"id":edge.reference.id(),"artist":edge.source_name,
                "role":edge.reference.kind.trim_start_matches("credit:"),
                "source":edge.reference.provenance,"excluded":edge.excluded,"trusted":edge.trusted,
                "removable":credit_edit::removable(&edge.reference),
                "attributes":edge.attributes.iter().map(|a|a.name.clone()).collect::<Vec<_>>()})
        }).collect::<Vec<_>>();
        confirm(state, &access)?;
        Ok(value!({"reference":selection.reference,"revision":revision(&held),"total":edges.len(),"offset":selection.offset,"size":200,"items":items}))
    }).await
}
async fn edit(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let access = access(&state, &request)?;
    personal::no_query(&request)?;
    let edit: Edit = personal::json_body(request).await?;
    inspection::inspect(state, move |state| {
        let mut held = held(state, &access)?;
        let id = match edit {
            Edit::Add {
                scope,
                artist,
                artist_mbid,
                role,
                instrument,
                revision,
            } => {
                checked_revision(&held, &revision)?;
                text(&scope, MAX_REFERENCE_BYTES)?;
                text(&artist, 512)?;
                text(&role, 128)?;
                let artist_mbid = credit_edit::artist_mbid(&artist_mbid).map_err(|_| {
                    error(
                        StatusCode::BAD_REQUEST,
                        "credit_artist_mbid_invalid",
                        "expected an artist UUID or MusicBrainz artist page URL",
                    )
                })?;
                if let Some(value) = &instrument {
                    text(value, 512)?;
                }
                credit_edit::add(
                    &held.catalog,
                    &mut held.sources,
                    &scope,
                    &artist,
                    &artist_mbid,
                    &role,
                    instrument.as_deref(),
                )
                .map_err(refused)?
            }
            Edit::Exclude {
                id,
                excluded,
                revision,
            } => {
                checked_revision(&held, &revision)?;
                if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(refused("use the full credit ID"));
                }
                credit_edit::exclude(&held.catalog, &mut held.sources, &id, excluded)
                    .map_err(refused)?;
                id
            }
            Edit::Remove { id, revision } => {
                checked_revision(&held, &revision)?;
                if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(refused("use the full credit ID"));
                }
                credit_edit::remove(&held.catalog, &mut held.sources, &id).map_err(refused)?;
                id
            }
        };
        confirm(state, &access)?;
        sources::save(&held.sources, &sources::sources_path(&state.data_dir))
            .map_err(|_| storage())?;
        state.parental.invalidate();
        Ok(value!({"id":id,"saved":true}))
    })
    .await
}
