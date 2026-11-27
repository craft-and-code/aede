//! Account administration and explicit bearer-session endpoints.

use aede_core::accounts::{self, Account, Accounts, Role};
use axum::extract::{Path as PathParameter, rejection::PathRejection};

use super::*;
#[path = "account_keys.rs"]
mod keys;
#[path = "parental_accounts.rs"]
mod parental;

pub(super) fn routes() -> Router<ApiState> {
    remote_routes()
        .merge(parental::routes())
        .merge(keys::routes())
        .route(
            "/api/admin/v1/accounts",
            get(list_accounts).post(create_account),
        )
        .route(
            "/api/admin/v1/accounts/:username",
            get(account_info)
                .patch(update_account)
                .delete(delete_account),
        )
        .route(
            "/api/admin/v1/accounts/:username/sessions",
            axum::routing::delete(revoke_sessions),
        )
}

/// Session endpoints that remain available over the explicit remote transport.
pub(super) fn remote_routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/api/auth/v1/session",
            post(login).get(session_info).delete(logout),
        )
        .route("/api/auth/v1/password", axum::routing::put(change_password))
}

#[derive(Serialize)]
pub(super) struct AccountView {
    id: String,
    username: String,
    role: &'static str,
    enabled: bool,
    created_at: u64,
    updated_at: u64,
    parental_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parental_locked_by: Option<String>,
}

fn account_view(account: &Account) -> AccountView {
    AccountView {
        id: account.id.clone(),
        username: account.username.clone(),
        role: account.role.as_str(),
        enabled: account.enabled,
        created_at: account.created_at,
        updated_at: account.updated_at,
        parental_enabled: false,
        parental_locked_by: None,
    }
}

fn scoped_account_view(state: &ApiState, account: &Account) -> Result<AccountView, ApiError> {
    let mut view = account_view(account);
    if account.role == Role::Administrator {
        return Ok(view);
    }
    let policy = crate::parental::snapshot(state, &account.id)?;
    view.parental_enabled = account.role != Role::Administrator && policy.policy.enabled;
    Ok(view)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct SessionView {
    native_album_normalization: bool,
    native_album_normalization_reuse: bool,
    album_dsp_profiles: bool,
    token: String,
    token_type: &'static str,
    expires_at: u64,
    account: AccountView,
}

fn refused(message: impl Into<String>) -> ApiError {
    error(StatusCode::BAD_REQUEST, "account_refused", message)
}

fn missing() -> ApiError {
    error(
        StatusCode::NOT_FOUND,
        "account_not_found",
        "no account has this login name",
    )
}

fn enabled_accounts(state: &ApiState) -> Result<Accounts, ApiError> {
    auth::load_accounts(state)?.ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "accounts_not_configured",
            "initialize accounts with aede accounts init",
        )
    })
}

async fn login(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<SessionView>, ApiError> {
    personal::no_query(&request)?;
    let input: Login = personal::json_body(request).await?;
    let name = accounts::login_name(&input.username).map_err(refused)?;
    if input.password.len() > accounts::MAX_PASSWORD_BYTES {
        return Err(refused("password exceeds 1024 UTF-8 bytes"));
    }
    auth::take_attempt(&state, &name)?;
    let permit = state
        .auth
        .password_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let data = enabled_accounts(&state)?;
        let account = data
            .authenticate(&name, &input.password)
            .ok_or_else(|| {
                error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_credentials",
                    "invalid login name or password",
                )
            })?
            .clone();
        // Password work runs outside the writer lock. Recheck its exact
        // generation before publishing a session, so a concurrent reset wins.
        let _guard = lock_accounts(&state)?;
        let current = enabled_accounts(&state)?;
        let account = current
            .session_account(&account.id, data.epoch(), account.revision())
            .ok_or_else(auth::unauthorized)?;
        // A failed policy projection must not allocate a bearer or evict a live login.
        let view = scoped_account_view(&state, account)?;
        let (principal, expires_at) = auth::start_session(&state, &current, account)?;
        Ok(Json(SessionView {
            native_album_normalization: true,
            native_album_normalization_reuse: true,
            album_dsp_profiles: true,
            token: auth::session_token(&principal).into(),
            token_type: "Bearer",
            expires_at,
            account: view,
        }))
    })
    .await
    .map_err(|_| auth::busy())?
}

async fn session_info(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<AccountView>, ApiError> {
    personal::no_query(&request)?;
    let captured = auth::request_principal(&request)?;
    personal::empty_body(&personal::body(request).await?)?;
    let for_work = state.clone();
    read_accounts(state, Some(captured.clone()), move |data| {
        let account = data
            .find(&captured.username)
            .ok_or_else(auth::unauthorized)?;
        scoped_account_view(&for_work, account).map(Json)
    })
    .await
}

async fn logout(State(state): State<ApiState>, request: Request) -> Result<StatusCode, ApiError> {
    personal::no_query(&request)?;
    let captured = auth::request_principal(&request)?;
    personal::empty_body(&personal::body(request).await?)?;
    auth::end_session(&state, &captured)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(state): State<ApiState>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    personal::no_query(&request)?;
    let captured = auth::request_principal(&request)?;
    auth::require_mutation(&captured)?;
    let input: PasswordChange = personal::json_body(request).await?;
    if input.current_password.len() > accounts::MAX_PASSWORD_BYTES {
        return Err(refused("password exceeds 1024 UTF-8 bytes"));
    }
    auth::take_attempt(&state, &captured.username)?;
    password_update(state, Some(captured.clone()), move |_, _, data| {
        if data
            .authenticate(&captured.username, &input.current_password)
            .is_none()
        {
            return Err(error(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "invalid login name or password",
            ));
        }
        data.set_password(
            &captured.username,
            &input.new_password,
            aede_core::clock::now_seconds(),
        )
        .map_err(refused)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

fn lock_accounts(state: &ApiState) -> Result<StoreLock, ApiError> {
    StoreLock::try_acquire(&state.data_dir).map_err(|failure| {
        if failure.kind() == std::io::ErrorKind::WouldBlock {
            error(
                StatusCode::CONFLICT,
                "store_busy",
                "Aède data is busy; retry after the current write",
            )
        } else {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "account data could not be locked",
            )
        }
    })
}

fn admin_capture(state: &ApiState, request: &Request) -> Result<Option<auth::Principal>, ApiError> {
    require_admin(state, request)?;
    personal::no_query(request)?;
    Ok(request.extensions().get::<auth::Principal>().cloned())
}

fn check_capture(state: &ApiState, captured: Option<&auth::Principal>) -> Result<(), ApiError> {
    if let Some(captured) = captured {
        auth::recheck(state, captured)?;
    }
    Ok(())
}

async fn password_update<T: Send + 'static>(
    state: ApiState,
    captured: Option<auth::Principal>,
    operation: impl FnOnce(&ApiState, Option<&auth::Principal>, &mut Accounts) -> Result<T, ApiError>
    + Send
    + 'static,
) -> Result<T, ApiError> {
    let permit = state
        .auth
        .password_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _guard = lock_accounts(&state)?;
        check_capture(&state, captured.as_ref())?;
        let mut data = enabled_accounts(&state)?;
        let result = operation(&state, captured.as_ref(), &mut data)?;
        check_capture(&state, captured.as_ref())?;
        accounts::save(&data, &accounts::accounts_path(&state.data_dir)).map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "account data could not be saved",
            )
        })?;
        Ok(result)
    })
    .await
    .map_err(|_| auth::busy())?
}

async fn read_accounts<T: Send + 'static>(
    state: ApiState,
    captured: Option<auth::Principal>,
    operation: impl FnOnce(&Accounts) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let data = auth::current_accounts(&state).await?.ok_or_else(missing)?;
    if let Some(captured) = captured.as_ref() {
        auth::principal(
            &state,
            &data,
            auth::session_token(captured),
            false,
            Instant::now(),
        )?;
    }
    let for_work = state.clone();
    crate::parental::blocking(&state, move || {
        let value = operation(&data)?;
        check_capture(&for_work, captured.as_ref())?;
        Ok(value)
    })
    .await
}

async fn list_accounts(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Vec<AccountView>>, ApiError> {
    let captured = admin_capture(&state, &request)?;
    personal::empty_body(&personal::body(request).await?)?;
    let for_work = state.clone();
    read_accounts(state, captured, move |data| {
        let policies = crate::parental::load(&for_work)?;
        Ok(Json(
            data.all()
                .iter()
                .map(|account| {
                    let mut view = account_view(account);
                    view.parental_locked_by = if policies.supervises(&account.id) {
                        Some(account.id.clone())
                    } else {
                        policies.policy(&account.id).locked_by
                    };
                    view
                })
                .collect(),
        ))
    })
    .await
}

fn path_name(input: Result<PathParameter<String>, PathRejection>) -> Result<String, ApiError> {
    let PathParameter(name) = input.map_err(|_| refused("invalid login-name path"))?;
    accounts::login_name(&name).map_err(refused)
}

async fn account_info(
    State(state): State<ApiState>,
    input: Result<PathParameter<String>, PathRejection>,
    request: Request,
) -> Result<Json<AccountView>, ApiError> {
    let captured = admin_capture(&state, &request)?;
    personal::empty_body(&personal::body(request).await?)?;
    let name = path_name(input)?;
    read_accounts(state, captured, move |data| {
        data.find(&name)
            .map(account_view)
            .map(Json)
            .ok_or_else(missing)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateAccount {
    username: String,
    password: String,
    role: String,
}

async fn create_account(
    State(state): State<ApiState>,
    request: Request,
) -> Result<(StatusCode, Json<AccountView>), ApiError> {
    let captured = admin_capture(&state, &request)?;
    let input: CreateAccount = personal::json_body(request).await?;
    let role =
        Role::parse(&input.role).ok_or_else(|| refused("role must be admin, user or auditor"))?;
    password_update(state, captured, move |_, _, data| {
        data.create(
            &input.username,
            &input.password,
            role,
            aede_core::clock::now_seconds(),
        )
        .map_err(refused)?;
        let account = data.find(&input.username).ok_or_else(missing)?;
        Ok((StatusCode::CREATED, Json(account_view(account))))
    })
    .await
}

fn non_null<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountPatch {
    #[serde(default, deserialize_with = "non_null")]
    expected_owner: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    clear_parental: Option<bool>,
    #[serde(default, deserialize_with = "non_null")]
    expected_parental_revision: Option<u64>,
    #[serde(default, deserialize_with = "non_null")]
    username: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    role: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "non_null")]
    password: Option<String>,
}

async fn update_account(
    State(state): State<ApiState>,
    input: Result<PathParameter<String>, PathRejection>,
    request: Request,
) -> Result<Json<AccountView>, ApiError> {
    let captured = admin_capture(&state, &request)?;
    let name = path_name(input)?;
    let patch: AccountPatch = personal::json_body(request).await?;
    if patch.username.is_none()
        && patch.role.is_none()
        && patch.enabled.is_none()
        && patch.password.is_none()
    {
        return Err(refused("provide at least one account field"));
    }
    let clear_parental = patch.clear_parental == Some(true);
    if (patch.clear_parental.is_some() || patch.expected_parental_revision.is_some())
        && (!clear_parental
            || patch.role.as_deref() != Some("admin")
            || patch.expected_owner.is_none()
            || patch.expected_parental_revision.is_none())
    {
        return Err(refused(
            "clearing restrictions requires a confirmed administrator promotion and current owner/policy revision",
        ));
    }
    password_update(state, captured, move |state, actor, data| {
        let account = data.find(&name).ok_or_else(missing)?;
        if patch
            .expected_owner
            .as_ref()
            .is_some_and(|owner| owner != &account.id)
        {
            return Err(error(
                StatusCode::CONFLICT,
                "account_conflict",
                "the account changed; reload before editing",
            ));
        }
        parental::check_account_edit(state, actor, account)?;
        if clear_parental {
            let mut policies = crate::parental::load(state)?;
            let policy = policies.policy(&account.id);
            if Some(policy.revision) != patch.expected_parental_revision {
                return Err(error(
                    StatusCode::CONFLICT,
                    "parental_conflict",
                    "the parental policy changed; reload before promoting",
                ));
            }
            if actor.is_none() {
                return Err(error(
                    StatusCode::FORBIDDEN,
                    "parental_administrator_required",
                    "sign in as the responsible administrator before promoting",
                ));
            }
            let reset_revision = policy
                .revision
                .checked_add(1)
                .ok_or_else(|| refused("parental policy revision exhausted"))?;
            policies
                .apply_account_reset(&account.id, reset_revision)
                .map_err(refused)?;
        }
        parental::check_administrator_retained(
            state,
            account,
            if clear_parental {
                None
            } else {
                patch.role.as_deref()
            },
            patch.enabled,
        )?;
        let now = aede_core::clock::now_seconds();
        let mut current_name = name;
        if let Some(name) = patch.username {
            data.rename(&current_name, &name, now).map_err(refused)?;
            current_name = accounts::login_name(&name).map_err(refused)?;
        }
        if clear_parental {
            data.promote_unrestricted(
                &current_name,
                patch
                    .expected_parental_revision
                    .ok_or_else(|| refused("missing parental revision"))?,
                now,
            )
            .map_err(refused)?;
        } else if let Some(role) = patch.role {
            data.set_role(
                &current_name,
                Role::parse(&role).ok_or_else(|| refused("role must be admin, user or auditor"))?,
                now,
            )
            .map_err(refused)?;
        }
        if let Some(enabled) = patch.enabled {
            data.set_enabled(&current_name, enabled, now)
                .map_err(refused)?;
        }
        if let Some(password) = patch.password {
            data.set_password(&current_name, &password, now)
                .map_err(refused)?;
        }
        data.find(&current_name)
            .map(account_view)
            .map(Json)
            .ok_or_else(missing)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountDeletion {
    expected_owner: String,
}

async fn delete_account(
    State(state): State<ApiState>,
    input: Result<PathParameter<String>, PathRejection>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let captured = admin_capture(&state, &request)?;
    let name = path_name(input)?;
    let input: AccountDeletion = personal::json_body(request).await?;
    password_update(state, captured, move |state, actor, data| {
        let account = data.find(&name).ok_or_else(missing)?;
        if account.id != input.expected_owner {
            return Err(error(
                StatusCode::CONFLICT,
                "account_conflict",
                "the account changed; reload before deleting",
            ));
        }
        parental::check_account_edit(state, actor, account)?;
        parental::check_administrator_retained(state, account, None, Some(false))?;
        if actor.is_some_and(|actor| actor.owner == account.id) {
            return Err(refused(
                "sign in with another administrator before deleting this account",
            ));
        }
        let retain_reset = account.parental_reset_revision() > 0;
        data.remove(&name).map_err(refused)?;
        if retain_reset {
            // Preserve the already-effective reset before removing its credential marker.
            crate::parental::save(state, &crate::parental::load(state)?)?;
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn revoke_sessions(
    State(state): State<ApiState>,
    input: Result<PathParameter<String>, PathRejection>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let captured = admin_capture(&state, &request)?;
    let name = path_name(input)?;
    let body = personal::body(request).await?;
    let expected = if body.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        Some(
            serde_json::from_slice::<AccountDeletion>(&body)
                .map_err(|_| refused("provide only the expected account owner"))?
                .expected_owner,
        )
    };
    password_update(state, captured, move |state, actor, data| {
        let account = data.find(&name).ok_or_else(missing)?;
        if expected.as_ref().is_some_and(|owner| owner != &account.id) {
            return Err(error(
                StatusCode::CONFLICT,
                "account_conflict",
                "the account changed; reload before revoking sessions",
            ));
        }
        parental::check_account_edit(state, actor, account)?;
        data.revoke(&name, aede_core::clock::now_seconds())
            .map_err(refused)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[cfg(test)]
#[path = "accounts_api_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "accounts_personal_isolation_tests.rs"]
mod personal_isolation_tests;

#[cfg(test)]
#[path = "account_session_publication_tests.rs"]
mod session_publication_tests;

#[cfg(test)]
#[path = "account_promotion_tests.rs"]
mod promotion_tests;
