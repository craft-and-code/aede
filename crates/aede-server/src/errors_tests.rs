use super::*;

#[test]
fn m2_auth_challenge_audit_bearer_refusals_preserve_json_login() {
    use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, PASSWORD, http};
    use crate::test_support::{response_headers, start_server, test_runtime};
    use axum::body::Body;
    use tower::ServiceExt;

    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let mut differences = Vec::new();
        let mut check = |method: &str,
                         path: &str,
                         (status, body, headers): (u16, serde_json::Value, String),
                         (expected_status, code, challenge): (u16, Option<&str>, bool)| {
            let header_value = |wanted: &str| {
                headers.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case(wanted).then_some(value.trim())
                })
            };
            let expected_challenge = challenge.then_some("Bearer realm=\"aede\"");
            if status != expected_status
                || header_value("www-authenticate") != expected_challenge
                || header_value("cache-control") != Some("no-store")
                || header_value("content-type") != Some("application/json")
                || method == "HEAD" && !body.is_null()
                || method != "HEAD"
                    && code.is_some_and(|code| {
                        body["error"]["code"] != code
                            || body["error"].as_object().is_none_or(|error| error.len() != 2)
                            || !body["error"]["message"].is_string()
                    })
            {
                differences.push(format!(
                    "{method} {path}: expected {expected_status}, challenge={expected_challenge:?}, code={code:?}; got {status}, headers={headers:?}, body={body}"
                ));
            }
        };
        let login_body = serde_json::json!({"username":"alice", "password":PASSWORD});
        let login = http(
            address,
            "POST",
            "/api/auth/v1/session",
            None,
            &login_body.to_string(),
        );
        let token = login.1["token"].as_str().unwrap().to_owned();
        check("POST", "/api/auth/v1/session", login, (200, None, false));
        for path in ["/api/v1/status", "/api/auth/v1/session"] {
            for method in ["GET", "HEAD"] {
                for bearer in [None, Some("invalid-session")] {
                    check(
                        method,
                        path,
                        http(address, method, path, bearer, ""),
                        (401, Some("unauthorized"), true),
                    );
                }
                check(
                    method,
                    path,
                    http(address, method, path, Some(&token), ""),
                    (200, None, false),
                );
            }
        }
        check(
            "GET",
            "/api/admin/v1/accounts",
            http(address, "GET", "/api/admin/v1/accounts", Some(&token), ""),
            (403, Some("forbidden"), false),
        );
        let headers = response_headers(address, &format!(
            "GET /api/v1/events HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        ));
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        check(
            "GET",
            "/api/v1/events (upgrade)",
            (status, serde_json::Value::Null, headers),
            (401, None, true),
        );
        for (method, path, body, bearer) in [
            (
                "POST",
                "/api/auth/v1/session",
                serde_json::json!({"username":"alice", "password":"wrong password"}),
                None,
            ),
            (
                "PUT",
                "/api/auth/v1/password",
                serde_json::json!({"current_password":"wrong password", "new_password":"another valid long passphrase"}),
                Some(token.as_str()),
            ),
        ] {
            check(
                method,
                path,
                http(address, method, path, bearer, &body.to_string()),
                (401, Some("invalid_credentials"), false),
            );
        }
        server.abort();

        // Without an account store the installation guard creates its own 401,
        // rather than passing through account-session admission.
        let installation = Fixture::new();
        std::fs::remove_file(aede_core::accounts::accounts_path(&installation.0.data_dir)).unwrap();
        let (address, server) = start_server(installation.0.clone()).await;
        for method in ["GET", "HEAD"] {
            check(
                method,
                "/api/admin/v1/tasks/1 (installation)",
                http(address, method, "/api/admin/v1/tasks/1", None, ""),
                (401, Some("unauthorized"), true),
            );
            check(
                method,
                "/api/admin/v1/tasks/1 (installation)",
                http(address, method, "/api/admin/v1/tasks/1", Some(ADMIN_TOKEN), ""),
                (404, Some("task_not_found"), false),
            );
        }
        server.abort();

        // A credential change after password verification can also return
        // `unauthorized` from login. Control the result without a timing race.
        let app = Router::new()
            .route(
                "/api/auth/v1/session",
                get(|| async { auth::unauthorized() }).post(|| async { auth::unauthorized() }),
            )
            .layer(middleware::from_fn_with_state(
                fixture.0.clone(),
                auth::enforce_accounts,
            ));
        for method in ["GET", "POST"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/api/auth/v1/session")
                        .header(header::AUTHORIZATION, format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status().as_u16();
            let headers = response
                .headers()
                .iter()
                .map(|(name, value)| format!("{name}: {}\r\n", value.to_str().unwrap()))
                .collect();
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            check(
                method,
                "/api/auth/v1/session (controlled recheck refusal)",
                (status, serde_json::from_slice(&bytes).unwrap(), headers),
                (401, Some("unauthorized"), method == "GET"),
            );
        }
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    });
}

#[test]
fn temporary_capacity_has_a_machine_code_before_the_response_body() {
    for code in [
        "authentication_busy",
        "inspection_busy",
        "personal_busy",
        "playback_busy",
    ] {
        for status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let response = error(status, code, "fixture").into_response();
            assert_eq!(response.headers()["aede-error-code"], code);
        }
    }
    for (status, code) in [
        (StatusCode::SERVICE_UNAVAILABLE, "accounts_unavailable"),
        (StatusCode::FORBIDDEN, "playback_busy"),
        (StatusCode::TOO_MANY_REQUESTS, "login_limited"),
    ] {
        let response = error(status, code, "fixture").into_response();
        assert!(!response.headers().contains_key("aede-error-code"));
    }
}
