//! Authenticated, read-only query editing uses the core codec, never client grammar parsing.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EmptyQuery {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspect {
    expression: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compile {
    document: serde_json::Value,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Input {
    Inspect(Inspect),
    Compile(Compile),
}
pub(super) async fn edit(
    State(state): State<ApiState>,
    query: Result<Query<EmptyQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    parsed_query(query)?;
    let input: Input = json_body(request).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.recheck(&state)?;
        let result = match input {
            Input::Inspect(i) => aede_core::query::editor::inspect(&i.expression),
            Input::Compile(c) => aede_core::query::editor::compile(&c.document),
        }
        .map_err(invalid_query)?;
        owner.admit(&state, Json(result))
    })?
    .await
    .map_err(|_| unavailable())?
}
#[cfg(test)]
#[path = "personal_query_editor_tests.rs"]
mod tests;
