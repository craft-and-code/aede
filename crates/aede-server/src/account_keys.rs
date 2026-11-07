//! Administrator controls for existing Subsonic application credentials.
use super::*;
use axum::http::header::CACHE_CONTROL;
use serde_json::{Value, json};

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/api/admin/v1/accounts/:username/subsonic",
            get(list).post(create),
        )
        .route(
            "/api/admin/v1/accounts/:username/subsonic/:id",
            axum::routing::delete(revoke),
        )
}

fn metadata(key: &accounts::ApiKey) -> Value {
    json!({"id":key.id,"label":key.label,"created_at":key.created_at})
}

async fn list(
    State(state): State<ApiState>,
    PathParameter(username): PathParameter<String>,
    request: Request,
) -> Result<Json<Vec<Value>>, ApiError> {
    let captured = admin_capture(&state, &request)?;
    personal::empty_body(&personal::body(request).await?)?;
    read_accounts(state, captured, move |data| {
        Ok(Json(
            data.api_keys(&username)
                .map_err(refused)?
                .into_iter()
                .map(metadata)
                .collect(),
        ))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateKey {
    label: String,
}

async fn create(
    State(state): State<ApiState>,
    PathParameter(username): PathParameter<String>,
    request: Request,
) -> Result<impl IntoResponse, ApiError> {
    let captured = admin_capture(&state, &request)?;
    let CreateKey { label } = personal::json_body(request).await?;
    let result = password_update(state, captured, move |state, actor, data| {
        let account = data.find(&username).ok_or_else(missing)?;
        parental::check_account_edit(state, actor, account)?;
        let (key, token) = data
            .create_api_key(&username, label.trim(), aede_core::clock::now_seconds())
            .map_err(refused)?;
        let mut result = metadata(&key);
        result["token"] = json!(token);
        Ok(result)
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        [(CACHE_CONTROL, "no-store")],
        Json(result),
    ))
}

async fn revoke(
    State(state): State<ApiState>,
    PathParameter((username, id)): PathParameter<(String, String)>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let captured = admin_capture(&state, &request)?;
    personal::empty_body(&personal::body(request).await?)?;
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(refused("invalid API key identifier"));
    }
    password_update(state, captured, move |state, actor, data| {
        let account = data.find(&username).ok_or_else(missing)?;
        parental::check_account_edit(state, actor, account)?;
        data.revoke_api_key(&username, &id).map_err(refused)
    })
    .await?;
    Ok(Json(json!({"status":"revoked"})))
}

#[cfg(test)]
#[path = "account_keys_tests.rs"]
mod tests;
