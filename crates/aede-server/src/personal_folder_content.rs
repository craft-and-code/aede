//! Bounded read-only content, using the exact same admission as folder enumeration.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    id: String,
    #[serde(default)]
    offset: u64,
    revision: Option<String>,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/folders/content", get(read))
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<folders::Chunk>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (scope, folders) = capture(&state)?;
        let chunk = folders
            .read_chunk(&query.id, query.offset, query.revision.as_deref())
            .map_err(failure)?;
        scope.confirm(&state, &owner)?;
        owner.admit(&state, Json(chunk))
    })?
    .await
    .map_err(|_| unavailable())?
}
