//! Owner-scoped advanced search reuses the canonical saved-query evaluator.
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::*;
use aede_core::query::{Field, Query as Expression, Scope, Sort, SortKey, Test};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    expression: Option<String>,
    collection_id: Option<String>,
    revision: Option<String>,
    sort: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/search", get(search))
}
async fn search(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let input = parsed_query(input)?;
    let sort = match input.sort.as_deref() {
        None => None,
        Some("title" | "title-") if input.expression.is_some() => Some(Sort {
            key: SortKey::Title,
            descending: input.sort.as_deref() == Some("title-"),
        }),
        Some("annotation_created" | "annotation_created-") if input.expression.is_some() => {
            Some(Sort {
                key: SortKey::AnnotationCreated,
                descending: input.sort.as_deref() == Some("annotation_created-"),
            })
        }
        Some(_) => return Err(invalid_query("Invalid private track sort.")),
    };
    let parsed = match (&input.expression, &input.collection_id, &input.revision) {
        (Some(expression), None, None) if expression.len() <= 8192 => {
            Some(aede_core::query::parse(expression).map_err(|e| invalid_query(e.to_string()))?)
        }
        (None, Some(id), Some(revision))
            if user::valid_collection_id(id)
                && revision.len() == 32
                && revision.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            None
        }
        _ => {
            return Err(invalid_query(
                "Choose an expression or a collection identity with its revision.",
            ));
        }
    };
    let (offset, limit) = page_bounds(
        input.offset.map(|v| v.to_string()).as_deref(),
        input.limit.map(|v| v.to_string()).as_deref(),
    )?;
    if let Some(expression) = parsed
        .as_ref()
        .filter(|value| direct_track_annotations(value))
    {
        let expression = expression.clone();
        if let Some(page) =
            indexed_annotations(&state, &owner, true, move |catalog, data, owner| {
                let context = aede_core::query::Context::new(catalog, &data, owner);
                search_page(catalog, &context, &expression, sort, offset, limit)
            })
            .await?
        {
            return Ok(Json(page));
        }
    }
    runtime::ensure_graph(&state).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal_read(&state)?;
        owner.recheck(&state)?;
        let parsed = match parsed {
            Some(parsed) => parsed,
            None => {
                let id = input.collection_id.as_deref().ok_or_else(unavailable)?;
                let saved = data.collection_by_id(&owner.id, id).ok_or_else(|| {
                    error(
                        StatusCode::NOT_FOUND,
                        "collection_not_found",
                        "Collection is unavailable.",
                    )
                })?;
                if Some(saved.revision().as_str()) != input.revision.as_deref() {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "collection_changed",
                        "The collection changed; restart its selection.",
                    ));
                }
                aede_core::query::parse(&saved.expression)
                    .map_err(|e| invalid_query(e.to_string()))?
            }
        };
        let sources = if matches!(&parsed, Expression::Manual(_)) {
            Default::default()
        } else {
            inspection::held_sources(&state)?
        };
        let context =
            aede_core::query::Context::new(&catalog, &data, &owner.id).with_sources(&sources);
        owner.admit(
            &state,
            Json(search_page(
                &catalog, &context, &parsed, sort, offset, limit,
            )?),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}

// Only expressions requiring a direct positive annotation can omit every
// unannotated track. Text, negative predicates and inherited fields remain full queries.
fn direct_track_annotations(value: &Expression) -> bool {
    match value {
        Expression::And(terms) => !terms.is_empty() && terms.iter().all(direct_track_annotations),
        Expression::Term(term) => matches!(
            (&term.field, &term.test),
            (Field::Loved(Scope::Track), Test::Set)
                | (
                    Field::Rating(Scope::Track),
                    Test::Compare(_, _) | Test::Between(_, _)
                )
        ),
        _ => false,
    }
}

fn search_page(
    catalog: &Catalog,
    context: &aede_core::query::Context<'_>,
    expression: &Expression,
    sort: Option<Sort>,
    offset: usize,
    limit: usize,
) -> Result<serde_json::Value, ApiError> {
    let mut rows = aede_core::query::run(expression, context);
    if let Some(sort) = sort {
        // Explicit HTTP sorts retain catalogue ties independently of a rule's own order.
        rows.sort_unstable();
        aede_core::query::sort(&mut rows, sort, context);
    }
    let mut page =
        crate::presentation::track_pages::render_rows(catalog, &rows, offset, limit, None)?;
    // Ordinals can be reused across publications, even with the same scan timestamp.
    let mut revision = DefaultHasher::new();
    rows.len().hash(&mut revision);
    for id in rows {
        EntityRef::of(catalog, EntityKind::Track, id)
            .ok_or_else(unavailable)?
            .key
            .hash(&mut revision);
    }
    page["result_revision"] = serde_json::json!(format!("{:016x}", revision.finish()));
    Ok(page)
}

#[cfg(test)]
#[path = "personal_search_tests.rs"]
mod tests;
