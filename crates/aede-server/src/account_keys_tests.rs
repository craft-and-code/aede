use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

#[test]
fn subsonic_key_secret_is_issued_once_and_revocation_is_account_scoped() {
    let fixture = Fixture::new();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let user = login(address, "alice");
    let path = "/api/admin/v1/accounts/alice/subsonic";
    assert_eq!(http(address, "GET", path, Some(&user), "").0, 403);
    assert_eq!(
        http(address, "POST", path, Some(&user), r#"{"label":"Player"}"#).0,
        403
    );
    let (status, issued, headers) =
        http(address, "POST", path, Some(&admin), r#"{"label":"Player"}"#);
    assert_eq!(status, 201);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("cache-control: no-store")
    );
    let token = issued["token"].as_str().unwrap();
    let id = issued["id"].as_str().unwrap();
    assert_eq!(token.len(), 129);
    let ping = format!("/rest/ping?apiKey={token}&v=1.16.1&c=test&f=json");
    assert_eq!(
        http(address, "GET", &ping, None, "").1["subsonic-response"]["status"],
        "ok"
    );
    let (_, keys, _) = http(address, "GET", path, Some(&admin), "");
    assert_eq!(
        keys,
        json!([{"id":id,"label":"Player","created_at":issued["created_at"]}])
    );
    let wrong = format!("/api/admin/v1/accounts/bob/subsonic/{id}");
    assert_eq!(http(address, "DELETE", &wrong, Some(&admin), "").0, 400);
    assert_eq!(
        http(address, "DELETE", &format!("{path}/{id}"), Some(&admin), "").0,
        200
    );
    assert_eq!(http(address, "GET", path, Some(&admin), "").1, json!([]));
    assert_eq!(
        http(address, "GET", &ping, None, "").1["subsonic-response"]["status"],
        "failed"
    );
    assert_eq!(
        http(address, "GET", "/api/auth/v1/session", Some(&user), "").0,
        200
    );
    server.abort();
}

#[test]
fn another_administrator_cannot_issue_or_revoke_a_supervised_accounts_subsonic_key() {
    use crate::accounts_test_support::PASSWORD;
    use crate::parental_test_support::{policy, save_policy};
    use aede_core::accounts;

    let fixture = Fixture::new();
    let mut accounts = fixture.accounts();
    accounts
        .create(
            "other-admin",
            PASSWORD,
            aede_core::accounts::Role::Administrator,
            10,
        )
        .unwrap();
    accounts::save(&accounts, &accounts::accounts_path(&fixture.0.data_dir)).unwrap();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let supervisor = login(address, "operator");
    let other_admin = login(address, "other-admin");
    let path = "/api/admin/v1/accounts/alice/subsonic";
    let label = r#"{"label":"Player"}"#;
    save_policy(address, &supervisor, "alice", policy(vec!["artist:ac/dc"]));
    let (status, result, _) = http(address, "POST", path, Some(&other_admin), label);
    assert_eq!(status, 403, "{result}");
    let (status, issued, _) = http(address, "POST", path, Some(&supervisor), label);
    assert_eq!(status, 201, "{issued}");
    let key = issued["id"].as_str().unwrap();
    let key_path = format!("{path}/{key}");
    assert_eq!(
        http(address, "DELETE", &key_path, Some(&other_admin), "").0,
        403
    );
    assert_eq!(
        http(address, "DELETE", &key_path, Some(&supervisor), "").0,
        200
    );
    server.abort();
}
