//! Owner-scoped advanced search reuses the canonical saved-query evaluator.
use super::*;
use aede_core::query::{Sort, SortKey};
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
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal(&state)?;
        owner.recheck(&state)?;
        let sources = inspection::held_sources(&data_dir)?;
        let context =
            aede_core::query::Context::new(&catalog, &data, &owner.id).with_sources(&sources);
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
        let mut rows = aede_core::query::run(&parsed, &context);
        if let Some(sort) = sort {
            aede_core::query::sort(&mut rows, sort, &context);
        }
        owner.admit(
            &state,
            Json(crate::presentation::track_pages::render_rows(
                &catalog, &rows, offset, limit,
            )?),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_search_tests.rs"]
mod tests;
