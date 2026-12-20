//! Owner-private notes on the same exact relationship identities used by the CLI.
use super::*;
use aede_core::graph::{self, GraphEdge, RelationRef};
use aede_core::sources::Sources;
use std::collections::{BTreeMap, BTreeSet};

const LIMIT: usize = 50;

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/relation-annotations", get(list).put(save))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(rename = "ref")]
    reference: Option<String>,
    offset: Option<usize>,
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Text {
    note: Option<String>,
    #[serde(deserialize_with = "unique_tags")]
    tags: BTreeSet<String>,
}

fn unique_tags<'de, D: serde::Deserializer<'de>>(input: D) -> Result<BTreeSet<String>, D::Error> {
    let values = Vec::<String>::deserialize(input)?;
    let count = values.len();
    let tags: BTreeSet<_> = values.into_iter().collect();
    if tags.len() != count {
        return Err(serde::de::Error::custom(
            "duplicate relation annotation tag",
        ));
    }
    Ok(tags)
}

impl From<&user::RelationAnnotation> for Text {
    fn from(row: &user::RelationAnnotation) -> Self {
        Self {
            note: row.note.clone(),
            tags: row.tags.clone(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    #[serde(deserialize_with = "jobs::object")]
    expected: Text,
    #[serde(deserialize_with = "jobs::object")]
    value: Text,
}

fn focus(raw: &str) -> Result<EntityRef, ApiError> {
    if raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err(invalid_reference("invalid relation focus"));
    }
    EntityRef::parse_token(raw)
        .filter(|reference| !reference.key.is_empty())
        .ok_or_else(|| invalid_reference("invalid relation focus"))
}

fn incident(catalog: &Catalog, sources: &Sources, focus: &EntityRef) -> Vec<GraphEdge> {
    let local = focus.resolve(catalog);
    let recording = if focus.kind == EntityKind::Track {
        local
            .and_then(|id| catalog.track(id))
            .map(|track| track.recording_id)
    } else {
        None
    };
    let near = |end: &EntityRef| {
        end == focus
            || (end.kind == focus.kind && local.is_some_and(|id| end.resolve(catalog) == Some(id)))
            || (end.kind == EntityKind::Recording
                && recording.is_some_and(|id| end.resolve(catalog) == Some(id)))
    };
    graph::edges(catalog, sources)
        .into_iter()
        .filter(|edge| {
            edge.trusted
                && !edge.excluded
                && (near(&edge.reference.source) || near(&edge.reference.target))
        })
        .collect()
}

fn item(
    reference: &RelationRef,
    catalog: &Catalog,
    edge: Option<&GraphEdge>,
    annotation: Option<&user::RelationAnnotation>,
) -> serde_json::Value {
    serde_json::json!({
        "id": reference.id(), "kind": reference.kind, "provenance": reference.provenance,
        "began": edge.and_then(|edge| edge.began.as_deref()),
        "ended": edge.and_then(|edge| edge.ended.as_deref()),
        "from": {
            "reference": reference.source.to_token(),
            "title": edge.map_or_else(|| reference.source.display_name(catalog), |edge| edge.source_name.clone())
        },
        "to": {
            "reference": reference.target.to_token(),
            "title": edge.map_or_else(|| reference.target.display_name(catalog), |edge| edge.target_name.clone())
        },
        "available": edge.is_some(),
        "annotation": annotation.map(Text::from),
    })
}

fn annotated(
    catalog: &Catalog,
    sources: &Sources,
    data: &UserData,
    owner: &str,
    supervised: bool,
    offset: usize,
) -> (usize, Vec<serde_json::Value>) {
    let mut seen = BTreeSet::new();
    let mut saved: Vec<_> = data
        .relation_annotations
        .iter()
        .filter(|row| row.owner == owner && seen.insert(&row.relation) && !row.is_empty())
        .collect();
    if saved.is_empty() {
        return (0, Vec::new());
    }
    let kinds: BTreeSet<_> = saved.iter().map(|row| row.relation.kind.as_str()).collect();
    let mut visible = BTreeMap::<&RelationRef, GraphEdge>::new();
    for edge in graph::edges(catalog, sources).into_iter().filter(|edge| {
        edge.trusted && !edge.excluded && kinds.contains(edge.reference.kind.as_str())
    }) {
        let Some(row) = data.find_relation_in(catalog, owner, &edge.reference) else {
            continue;
        };
        if row.relation == edge.reference || !visible.contains_key(&row.relation) {
            visible.insert(&row.relation, edge);
        }
    }
    if supervised {
        saved.retain(|row| visible.contains_key(&row.relation));
    }
    saved.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.relation.cmp(&b.relation))
    });
    let items = saved
        .iter()
        .skip(offset)
        .take(LIMIT)
        .map(|row| {
            let edge = visible.get(&row.relation);
            item(
                edge.map_or(&row.relation, |edge| &edge.reference),
                catalog,
                edge,
                Some(row),
            )
        })
        .collect();
    (saved.len(), items)
}

async fn list(
    State(state): State<ApiState>,
    query: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(query)?;
    let focus = query.reference.as_deref().map(focus).transpose()?;
    let offset = query.offset.unwrap_or_default();
    if query.id.is_some() || offset > 1_000_000 {
        return Err(invalid_query("invalid relation page"));
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let (guard, catalog, data) = locked_personal_read(&state)?;
        owner.recheck(&state)?;
        let sources = inspection::held_sources(&state)?;
        drop(guard);
        let (total, items) = if let Some(focus) = &focus {
            let edges = incident(&catalog, &sources, focus);
            let items = edges.iter().skip(offset).take(LIMIT).map(|edge| {
                let text = data.find_relation_in(&catalog, &owner.id, &edge.reference);
                item(&edge.reference, &catalog, Some(edge), text)
            }).collect();
            (edges.len(), items)
        } else {
            annotated(&catalog, &sources, &data, &owner.id, crate::parental::supervised(&state), offset)
        };
        owner.admit(&state, Json(serde_json::json!({
            "reference":focus.as_ref().map(EntityRef::to_token), "offset":offset,"limit":LIMIT,"total":total,"items":items
        })))
    })?.await.map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_relation_annotations_tests.rs"]
mod tests;

async fn save(
    State(state): State<ApiState>,
    query: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let query = parsed_query(query)?;
    let focus = query.reference.as_deref().map(focus).transpose()?;
    let id = query
        .id
        .filter(|id| id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .filter(|_| query.offset.is_none())
        .ok_or_else(|| invalid_query("provide the exact relation ID"))?;
    let change: Change = json_body(request).await?;
    if change
        .value
        .note
        .as_deref()
        .is_some_and(|note| note.trim().is_empty())
    {
        return Err(invalid_query("note must contain text or be null"));
    }
    validate_tags(&change.value.tags.iter().cloned().collect::<Vec<_>>())?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let value = locked_update(&state.data_dir, &state, &owner, |catalog, data| {
            let unavailable_relation = || {
                error(
                    StatusCode::NOT_FOUND,
                    "relation_unavailable",
                    "relation unavailable for this focus",
                )
            };
            let reference = if let Some(focus) = &focus {
                let sources = inspection::held_sources(&state)?;
                graph::select(&incident(catalog, &sources, focus), &id)
                    .map_err(|_| unavailable_relation())?
                    .reference
                    .clone()
            } else {
                // Unsupervised owners may manage retained notes even after their link disappears.
                if crate::parental::supervised(&state) {
                    return Err(unavailable_relation());
                }
                let mut matches = data.relation_annotations.iter().filter(|row| {
                    row.owner == owner.id && !row.is_empty() && row.relation.id() == id
                });
                let reference = matches
                    .next()
                    .ok_or_else(unavailable_relation)?
                    .relation
                    .clone();
                if matches.any(|row| row.relation != reference) {
                    return Err(unavailable_relation());
                }
                reference
            };
            let current = data
                .find_relation_in(catalog, &owner.id, &reference)
                .map(Text::from)
                .unwrap_or_default();
            if current != change.expected {
                return Err(error(
                    StatusCode::CONFLICT,
                    "annotation_changed",
                    "relation annotation changed; reload before saving",
                ));
            }
            let value = change.value;
            if value == Text::default() {
                data.remove_relation_in(catalog, &owner.id, &reference)
                    .map_err(|detail| error(StatusCode::CONFLICT, "annotation_changed", detail))?;
                return Ok(None);
            }
            let now = clock::now_seconds();
            let entry = data
                .relation_entry_in(catalog, &owner.id, &reference, now)
                .map_err(invalid_query)?;
            entry.note = value.note.clone();
            entry.tags.clone_from(&value.tags);
            entry.mark_updated(now);
            Ok(Some(value))
        })?;
        Ok(Json(serde_json::json!({"id":id,"annotation":value})))
    })?
    .await
    .map_err(|_| unavailable())?
}
