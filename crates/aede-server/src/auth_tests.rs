use super::*;
use crate::accounts_test_support::{Fixture, PASSWORD};

#[test]
fn credential_admission_waits_for_short_bursts_and_cancels_without_a_read() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let capacity = fixture.0.auth.read_slots.available_permits();
        let held = fixture
            .0
            .auth
            .read_slots
            .clone()
            .acquire_many_owned(capacity.try_into().unwrap())
            .await
            .unwrap();
        let mut first = Box::pin(current_accounts(&fixture.0));
        std::future::poll_fn(|cx| {
            assert!(first.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        // A disconnected request must leave no queued account read behind.
        drop(first);
        let mut next = Box::pin(current_accounts(&fixture.0));
        std::future::poll_fn(|cx| {
            assert!(next.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(held);
        assert!(next.await.unwrap().is_some());
        assert_eq!(fixture.0.auth.read_slots.available_permits(), capacity);
    });
}

#[test]
fn queued_credentials_still_refuse_revocation_and_shutdown() {
    crate::test_support::test_runtime().block_on(async {
        for shutdown in [false, true] {
            let fixture = Fixture::new();
            let mut data = fixture.accounts();
            let (session, _) =
                start_session(&fixture.0, &data, data.find("alice").unwrap()).unwrap();
            let capacity = fixture.0.auth.read_slots.available_permits();
            let held = fixture
                .0
                .auth
                .read_slots
                .clone()
                .acquire_many_owned(capacity.try_into().unwrap())
                .await
                .unwrap();
            let mut request = Request::builder()
                .uri("/api/me/v1/playback")
                .header(header::AUTHORIZATION, format!("Bearer {}", session.token))
                .body(axum::body::Body::empty())
                .unwrap();
            let mut admission = Box::pin(check_request(&fixture.0, &mut request));
            std::future::poll_fn(|cx| {
                assert!(admission.as_mut().poll(cx).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            if shutdown {
                fixture.0.shutdown.send(()).unwrap();
            } else {
                data.revoke("alice", 20).unwrap();
                accounts::save(&data, &accounts::accounts_path(&fixture.0.data_dir)).unwrap();
            }
            // Both shutdown and a credential slot are ready when resumed.
            drop(held);
            let failure = admission.await.unwrap_err();
            assert_eq!(
                failure.code,
                if shutdown {
                    "authentication_busy"
                } else {
                    "unauthorized"
                }
            );
            assert_eq!(fixture.0.auth.read_slots.available_permits(), capacity);
        }
    });
}

#[test]
fn credential_admission_has_a_finite_queue_budget() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let capacity = fixture.0.auth.read_slots.available_permits();
        let held = fixture
            .0
            .auth
            .read_slots
            .clone()
            .acquire_many_owned(capacity.try_into().unwrap())
            .await
            .unwrap();
        let failure = tokio::time::timeout(Duration::from_secs(3), current_accounts(&fixture.0))
            .await
            .expect("credential admission must remain bounded")
            .unwrap_err();
        assert_eq!(failure.code, "authentication_busy");
        drop(held);
        assert_eq!(fixture.0.auth.read_slots.available_permits(), capacity);
    });
}

#[test]
fn sessions_expire_by_idle_and_absolute_time_without_notification_refresh() {
    let fixture = Fixture::new();
    let data = fixture.accounts();
    let account = data.find("alice").unwrap();
    let (session, _) = start_session(&fixture.0, &data, account).unwrap();
    let now = Instant::now();
    assert!(
        principal(
            &fixture.0,
            &data,
            &session.token,
            false,
            now + IDLE_LIFETIME
        )
        .is_err()
    );
    let (session, _) = start_session(&fixture.0, &data, account).unwrap();
    for minute in (20..720).step_by(20) {
        assert!(
            principal(
                &fixture.0,
                &data,
                &session.token,
                true,
                now + Duration::from_secs(minute * 60)
            )
            .is_ok()
        );
    }
    assert!(
        principal(
            &fixture.0,
            &data,
            &session.token,
            true,
            now + ABSOLUTE_LIFETIME + Duration::from_secs(1)
        )
        .is_err()
    );
}

#[test]
fn session_eviction_is_per_owner_and_revocation_is_durable() {
    let fixture = Fixture::new();
    let mut data = fixture.accounts();
    let (bob, _) = start_session(&fixture.0, &data, data.find("bob").unwrap()).unwrap();
    let (oldest, _) = start_session(&fixture.0, &data, data.find("alice").unwrap()).unwrap();
    for _ in 0..8 {
        start_session(&fixture.0, &data, data.find("alice").unwrap()).unwrap();
    }
    assert!(principal(&fixture.0, &data, &oldest.token, false, Instant::now()).is_err());
    assert!(principal(&fixture.0, &data, &bob.token, false, Instant::now()).is_ok());
    data.set_password("bob", PASSWORD, 20).unwrap();
    assert!(principal(&fixture.0, &data, &bob.token, false, Instant::now()).is_err());
    assert_eq!(fixture.0.auth.sessions.lock().unwrap().len(), 8);
}

#[test]
fn throttling_limits_unknown_names_and_recovers_without_unbounded_storage() {
    let now = Instant::now();
    let mut attempts = Attempts::default();
    for _ in 0..5 {
        attempts.take("alice", now).unwrap();
    }
    assert_eq!(
        attempts.take("alice", now).unwrap_err().status,
        StatusCode::TOO_MANY_REQUESTS
    );
    for i in 0..95 {
        attempts.take(&format!("unknown-{i}"), now).unwrap();
    }
    assert!(attempts.take("another", now).is_err());
    attempts.take("alice", now + RATE_WINDOW).unwrap();
    assert_eq!(attempts.names.len(), 1);
}

#[test]
fn missing_or_malformed_credentials_fail_closed_until_a_fresh_local_server_starts() {
    let fixture = Fixture::new();
    assert!(load_accounts(&fixture.0).unwrap().is_some());
    std::fs::remove_file(accounts::accounts_path(&fixture.0.data_dir)).unwrap();
    assert_eq!(
        load_accounts(&fixture.0).unwrap_err().status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let mut restarted = fixture.0.clone();
    restarted.auth = Arc::new(AuthState::default());
    assert!(
        load_accounts(&restarted).unwrap().is_none(),
        "an initially absent store retains the local anonymous compatibility mode"
    );
    let second = Fixture::new();
    std::fs::write(accounts::accounts_path(&second.0.data_dir), "{}").unwrap();
    assert!(load_accounts(&second.0).is_err());
    std::fs::remove_file(accounts::accounts_path(&second.0.data_dir)).unwrap();
    assert!(load_accounts(&second.0).is_err());
}

#[test]
fn bearer_http_credentials_preserve_scheme_whitespace_roles_and_exact_secrets() {
    use tower::ServiceExt;

    async fn check(
        app: &Router,
        route: &str,
        credentials: &[String],
        origin: bool,
        expected: StatusCode,
        label: &str,
        failures: &mut Vec<String>,
    ) {
        let mut request = Request::builder()
            .uri(route)
            .header(header::HOST, "127.0.0.1:8787")
            .body(axum::body::Body::empty())
            .unwrap();
        for value in credentials {
            request
                .headers_mut()
                .append(header::AUTHORIZATION, value.parse().unwrap());
        }
        if origin {
            request
                .headers_mut()
                .insert(header::ORIGIN, "http://127.0.0.1:8787".parse().unwrap());
        }
        let actual = app.clone().oneshot(request).await.unwrap().status();
        if actual != expected {
            failures.push(format!(
                "{label}: {route} returned {actual}, expected {expected}"
            ));
        }
    }

    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let mut data = fixture.accounts();
        let (operator, _) =
            start_session(&fixture.0, &data, data.find("operator").unwrap()).unwrap();
        let (alice, _) = start_session(&fixture.0, &data, data.find("alice").unwrap()).unwrap();
        let (auditor, _) = start_session(&fixture.0, &data, data.find("auditor").unwrap()).unwrap();
        let installation = crate::accounts_test_support::ADMIN_TOKEN;
        let address = "127.0.0.1:8787".parse().unwrap();
        let app = crate::router(fixture.0.clone(), address);
        let mut failures = Vec::new();
        for (name, token, administrator) in [
            ("operator", operator.token.as_str(), true),
            ("alice", alice.token.as_str(), false),
            ("auditor", auditor.token.as_str(), false),
            ("installation", installation, true),
        ] {
            for scheme in ["Bearer", "bearer", "BEARER"] {
                for spaces in [1, 3] {
                    let credentials = [format!("{scheme}{}{token}", " ".repeat(spaces))];
                    let label = format!("{name}, {scheme}, {spaces} spaces");
                    check(
                        &app,
                        "/api/v1/status",
                        &credentials,
                        false,
                        StatusCode::OK,
                        &label,
                        &mut failures,
                    )
                    .await;
                    check(
                        &app,
                        "/api/admin/v1/accounts",
                        &credentials,
                        false,
                        if administrator {
                            StatusCode::OK
                        } else {
                            StatusCode::FORBIDDEN
                        },
                        &label,
                        &mut failures,
                    )
                    .await;
                }
            }
        }
        for (name, token) in [
            ("session", operator.token.as_str()),
            ("installation", installation),
        ] {
            for (kind, credentials) in [
                ("wrong token", vec![format!("Bearer {token}wrong")]),
                ("other scheme", vec![format!("Basic {token}")]),
                ("tab separator", vec![format!("Bearer\t{token}")]),
                ("mixed separator", vec![format!("Bearer \t{token}")]),
                ("missing separator", vec![format!("Bearer{token}")]),
                (
                    "duplicate headers",
                    vec![format!("Bearer {token}"), format!("bearer   {token}")],
                ),
            ] {
                check(
                    &app,
                    "/api/admin/v1/accounts",
                    &credentials,
                    false,
                    StatusCode::UNAUTHORIZED,
                    &format!("{name}, {kind}"),
                    &mut failures,
                )
                .await;
            }
        }
        check(
            &app,
            "/api/admin/v1/accounts",
            &[format!("Bearer {}", installation.to_ascii_uppercase())],
            false,
            StatusCode::UNAUTHORIZED,
            "secret case remains significant",
            &mut failures,
        )
        .await;
        check(
            &app,
            "/api/admin/v1/accounts",
            &[format!("Bearer {installation}")],
            true,
            StatusCode::UNAUTHORIZED,
            "installation token refuses even a matching origin",
            &mut failures,
        )
        .await;
        check(
            &app,
            "/api/auth/v1/session",
            &[format!("Bearer {installation}")],
            false,
            StatusCode::UNAUTHORIZED,
            "installation token is not an account session",
            &mut failures,
        )
        .await;

        // Legacy installation secrets may themselves contain spaces. Only the
        // scheme and its separator are flexible; the secret stays byte-exact.
        let spaced_secret = " 0123456789abcdef 0123456789abcdef ";
        let mut spaced_state = fixture.0.clone();
        spaced_state.admin.as_mut().unwrap().token = spaced_secret.into();
        let spaced_app = crate::router(spaced_state, address);
        for scheme in ["Bearer", "bearer", "BEARER"] {
            for spaces in [1, 3] {
                check(
                    &spaced_app,
                    "/api/admin/v1/accounts",
                    &[format!("{scheme}{}{spaced_secret}", " ".repeat(spaces))],
                    false,
                    StatusCode::OK,
                    &format!("exact spaced legacy secret, {scheme}, {spaces} spaces"),
                    &mut failures,
                )
                .await;
            }
        }
        for changed in [
            spaced_secret.trim().to_owned(),
            spaced_secret.to_ascii_uppercase(),
        ] {
            check(
                &spaced_app,
                "/api/admin/v1/accounts",
                &[format!("Bearer {changed}")],
                false,
                StatusCode::UNAUTHORIZED,
                "changed legacy secret",
                &mut failures,
            )
            .await;
        }

        data.revoke("alice", 20).unwrap();
        accounts::save(&data, &accounts::accounts_path(&fixture.0.data_dir)).unwrap();
        for scheme in ["Bearer", "bearer", "BEARER"] {
            for spaces in [1, 3] {
                check(
                    &app,
                    "/api/v1/status",
                    &[format!("{scheme}{}{}", " ".repeat(spaces), alice.token)],
                    false,
                    StatusCode::UNAUTHORIZED,
                    &format!("revoked session, {scheme}, {spaces} spaces"),
                    &mut failures,
                )
                .await;
            }
        }
        for token in [operator.token.as_str(), installation] {
            check(
                &app,
                "/api/admin/v1/accounts",
                &[format!("Bearer {token}")],
                false,
                StatusCode::OK,
                "revoking alice preserves independent credentials",
                &mut failures,
            )
            .await;
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn bearer_credentials_reject_duplicate_headers_and_query_tokens() {
    let mut headers = HeaderMap::new();
    headers.insert(header::AUTHORIZATION, "Bearer first".parse().unwrap());
    assert_eq!(bearer(&headers, 5), Some("first"));
    headers.append(header::AUTHORIZATION, "Bearer second".parse().unwrap());
    assert!(bearer(&headers, 5).is_none());
    assert!(!token_matches(&"a".repeat(64), &"b".repeat(64)));
    assert!(!token_matches("short", "short"));
}

#[test]
fn captured_identity_is_refused_after_an_operator_revokes_it() {
    let fixture = Fixture::new();
    let mut data = fixture.accounts();
    let (session, _) = start_session(&fixture.0, &data, data.find("alice").unwrap()).unwrap();
    data.revoke("alice", 20).unwrap();
    accounts::save(&data, &accounts::accounts_path(&fixture.0.data_dir)).unwrap();
    assert!(recheck(&fixture.0, &session).is_err());
}

#[test]
fn the_global_session_limit_refuses_a_new_owner_without_evicting_other_accounts() {
    let fixture = Fixture::new();
    let mut document = accounts::to_json(&fixture.accounts());
    let template = document.get("account").unwrap().as_arr().unwrap()[1].clone();
    let mut rows = document.get("account").unwrap().as_arr().unwrap().to_vec();
    for index in 0..33 {
        let mut row = template.clone();
        row.set("id", format!("account-{:064x}", index + 1).into());
        row.set("username", format!("listener-{index}").into());
        rows.push(row);
    }
    document.set("account", aede_core::json::Json::Arr(rows));
    let mut data = accounts::from_json(&document).unwrap();
    for index in 0..32 {
        for _ in 0..8 {
            start_session(
                &fixture.0,
                &data,
                data.find(&format!("listener-{index}")).unwrap(),
            )
            .unwrap();
        }
    }
    assert_eq!(
        start_session(&fixture.0, &data, data.find("listener-32").unwrap())
            .err()
            .unwrap()
            .code,
        "session_limit"
    );
    assert_eq!(fixture.0.auth.sessions.lock().unwrap().len(), MAX_SESSIONS);
    data.revoke("listener-0", 20).unwrap();
    assert!(
        start_session(&fixture.0, &data, data.find("listener-32").unwrap()).is_ok(),
        "revoked sessions must release global capacity"
    );
}

#[test]
fn a_delayed_credential_snapshot_cannot_retire_a_newer_login() {
    let mut removed = Vec::new();
    for change in ["revision", "new-account", "epoch"] {
        for present_new_token in [false, true] {
            let fixture = Fixture::new();
            let before = fixture.accounts();
            let (bob, _) = start_session(&fixture.0, &before, before.find("bob").unwrap()).unwrap();
            // A request or notification worker has read credentials, but has not
            // yet resumed its in-memory session check when another login succeeds.
            let mut current = fixture.accounts();
            let name = match change {
                "revision" => {
                    current.revoke("alice", 20).unwrap();
                    "alice"
                }
                "new-account" => {
                    current.create("charlie", PASSWORD, Role::User, 20).unwrap();
                    "charlie"
                }
                _ => {
                    current.revoke_all().unwrap();
                    "alice"
                }
            };
            accounts::save(&current, &accounts::accounts_path(&fixture.0.data_dir)).unwrap();
            let (fresh, _) =
                start_session(&fixture.0, &current, current.find(name).unwrap()).unwrap();
            let token = if present_new_token {
                &fresh.token
            } else {
                &bob.token
            };
            let outcome = principal(&fixture.0, &before, token, false, Instant::now());
            if present_new_token {
                assert!(
                    outcome.is_err(),
                    "an old snapshot cannot authenticate a new generation"
                );
            }
            if recheck(&fixture.0, &fresh).is_err() {
                removed.push((change, present_new_token));
            }
            if change == "epoch" {
                assert!(recheck(&fixture.0, &bob).is_err());
            }
        }
    }
    assert!(
        removed.is_empty(),
        "delayed checks removed newer logins: {removed:?}"
    );
}
