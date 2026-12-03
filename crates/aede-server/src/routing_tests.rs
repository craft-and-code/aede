use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};

#[test]
fn m2_strict_audit_route_and_method_refusals_precede_catalogue_work() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let mut publication = runtime::storage_stamp(&path);
    {
        let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    runtime.block_on(runtime::refresh_catalog(
        &path,
        state,
        &mut publication,
        &mut None,
    ));
    assert!(state.sqlite_scan.blocking_read().is_some());
    assert!(state.catalog.blocking_read().is_none());
    let path = store::catalog_path(&state.data_dir);
    let before = std::fs::read(&path).unwrap();
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let token = login(address, "alice");
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for contention in [true, false] {
        let writer = contention.then(|| StoreLock::try_acquire(&state.data_dir).unwrap());
        for credential in [None, Some("invalid-session")] {
            let (status, _, _) = http(address, "POST", "/api/v1/artists", credential, "");
            assert_eq!(status, 401, "authentication still precedes route admission");
            assert!(state.catalog.blocking_read().is_none());
        }
        let (status, _, _) = http(address, "GET", "/api/v1/status", Some(&token), "");
        assert_eq!(status, 200);
        assert!(state.catalog.blocking_read().is_none());
        for (method, route, wanted, code) in [
            ("POST", "/api/v1/artists", 405, "method_not_allowed"),
            ("PATCH", "/api/v1/tracks", 405, "method_not_allowed"),
            ("GET", "/api/v1/unknown-strict-audit", 404, "not_found"),
            ("HEAD", "/api/v1/unknown-strict-audit", 404, "not_found"),
        ] {
            *state.catalog.blocking_write() = None;
            let (status, body, headers) = http(address, method, route, Some(&token), "");
            if wanted == 405 {
                assert!(
                    headers.to_ascii_lowercase().contains("allow: get,head\r\n"),
                    "{headers}"
                );
            }
            if method == "HEAD" {
                assert!(body.is_null());
            }
            actual.push((
                contention,
                method,
                route,
                status,
                body["error"]["code"].as_str().map(str::to_owned),
                state.catalog.blocking_read().is_none(),
            ));
            expected.push((
                contention,
                method,
                route,
                wanted,
                (method != "HEAD").then(|| code.to_owned()),
                true,
            ));
        }
        *state.catalog.blocking_write() = None;
        if contention {
            let (status, body, _) = http(address, "GET", "/api/v1/artists", Some(&token), "");
            assert_eq!(
                status, 429,
                "a supported catalogue read still needs its snapshot: {body}"
            );
            assert!(state.catalog.blocking_read().is_none());
        }
        drop(writer);
    }
    let (status, page, _) = http(address, "GET", "/api/v1/artists", Some(&token), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1);
    assert!(state.catalog.blocking_read().is_some());
    assert_eq!(std::fs::read(path).unwrap(), before);
    server.abort();
    assert_eq!(actual, expected);
}

#[test]
fn account_writes_independent_of_the_catalogue_survive_its_publication() {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let token = login(address, "alice");
    let listening = serde_json::json!({
        "kind": "radio", "key": "station", "title": "Example radio", "event_id": "visit",
        "started_at": aede_core::clock::now_seconds(), "duration_ms": 5000,
    })
    .to_string();
    for (method, path, body) in [
        ("POST", "/api/me/v1/external-listening", listening.as_str()),
        (
            "PATCH",
            "/api/me/v1/preferences",
            r#"{"values":{"phemios.radio-favourites":{"stations":[]}}}"#,
        ),
    ] {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nExpect: 100-continue\r\nContent-Length: {}\r\n\r\n",
            body.len(),
        )
        .unwrap();
        const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";
        let mut interim = [0; CONTINUE.len()];
        stream.read_exact(&mut interim).unwrap();
        assert_eq!(interim, CONTINUE);
        // The handler requested the body, so the router has captured its scope.
        state.parental.invalidate();
        stream.write_all(body.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 "), "{path}: {answer}");
    }
    server.abort();
}

#[test]
fn a_pending_catalog_read_cannot_publish_after_logout_or_revocation_for_any_role() {
    test_runtime().block_on(async {
        let mut published = Vec::new();
        for name in ["operator", "alice", "auditor"] {
            for revoke in [false, true] {
                let fixture = Fixture::new();
                let (address, server) = start_server(fixture.0.clone()).await;
                let token = login(address, name);
                let catalog = fixture.0.catalog.write().await;
                let slots = fixture.0.inspection_slots.available_permits();
                let for_read = token.clone();
                let response = tokio::task::spawn_blocking(move || {
                    http(address, "GET", "/api/v1/artists", Some(&for_read), "")
                });
                wait_for_catalog_read(&fixture.0, slots).await;
                if revoke {
                    let _guard = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
                    let mut accounts = fixture.accounts();
                    accounts.revoke(name, 20).unwrap();
                    aede_core::accounts::save(
                        &accounts,
                        &aede_core::accounts::accounts_path(&fixture.0.data_dir),
                    )
                    .unwrap();
                } else {
                    assert_eq!(
                        http(address, "DELETE", "/api/auth/v1/session", Some(&token), "").0,
                        204
                    );
                }
                drop(catalog);
                let (status, _, _) = response.await.unwrap();
                server.abort();
                if status != 401 {
                    published.push((name, revoke, status));
                }
            }
        }
        assert!(
            published.is_empty(),
            "retired logins published pending catalogue reads: {published:?}"
        );
    });
}

#[test]
fn an_anonymous_catalog_read_waiting_during_account_activation_cannot_publish() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let path = aede_core::accounts::accounts_path(&fixture.0.data_dir);
        std::fs::remove_file(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let catalog = fixture.0.catalog.write().await;
        let slots = fixture.0.inspection_slots.available_permits();
        let response =
            tokio::task::spawn_blocking(move || http(address, "GET", "/api/v1/artists", None, ""));
        wait_for_catalog_read(&fixture.0, slots).await;
        aede_core::accounts::save(&accounts, &path).unwrap();
        let _ = login(address, "operator");
        drop(catalog);
        let (status, _, _) = response.await.unwrap();
        server.abort();
        assert_eq!(
            status, 401,
            "activation must retire pending anonymous catalogue reads"
        );
    });
}

async fn wait_for_catalog_read(state: &ApiState, slots: usize) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while state.inspection_slots.available_permits() == slots {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the admitted read must be waiting for the catalogue");
}
