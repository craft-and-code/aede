use crate::accounts_test_support::{Fixture, PASSWORD, http, login};
use crate::parental_test_support::{policy, save_policy};
use serde_json::json;

#[tokio::test]
async fn confirmed_promotion_clears_restrictions_with_the_role_and_never_reactivates_old_rules() {
    let fixture = Fixture::new();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let annotation = "/api/me/v1/annotation?ref=track%3A%2Fmusic%2Falbum%2F01.flac";
        assert_eq!(http(address,"PUT",annotation,Some(&user),r#"{"note":"Retained private note","loved":true}"#).0,200);
        let personal = std::fs::read(fixture.0.data_dir.join("user.json")).unwrap();
        let mut rules = policy(vec!["artist:ac/dc"]);
        rules["hidden_menus"] = json!(["analysis"]);
        rules["days"][0]["limit_seconds"] = json!(0);
        let before = save_policy(address,&admin,"alice",rules.clone());
        let other_policy = save_policy(address, &admin, "bob", policy(vec![]));
        let path = "/api/admin/v1/accounts/alice";
        assert_eq!(http(address,"PATCH",path,Some(&admin),r#"{"role":"admin"}"#).0,403);
        let body = json!({"expected_owner":before["owner"],"role":"admin","clear_parental":true,"expected_parental_revision":before["revision"]});
        // Other invalid fields must not publish either half of the confirmed operation.
        let mut invalid = body.clone(); invalid["password"] = json!("short");
        assert_eq!(http(address,"PATCH",path,Some(&admin),&invalid.to_string()).0,400);
        assert_eq!(http(address,"GET","/api/me/v1/parental",Some(&user),"").1["policy"]["enabled"],true);
        let policy_bytes = std::fs::read(aede_core::parental::path(&fixture.0.data_dir)).unwrap();
        let (status,promoted,_) = http(address,"PATCH",path,Some(&admin),&body.to_string());
        assert_eq!(status,200,"{promoted}");
        assert_eq!(promoted["role"],"admin");
        assert_eq!(promoted["id"],before["owner"]);
        assert_eq!(http(address,"GET","/api/auth/v1/session",Some(&user),"").0,401);
        let promoted_login = login(address,"alice");
        let status = http(address,"GET","/api/me/v1/parental",Some(&promoted_login),"").1;
        assert_eq!(status["policy"]["enabled"],false);
        assert_eq!(status["policy"]["blocked_artists"],json!([]));
        assert_eq!(status["policy"]["hidden_menus"],json!([]));
        assert_eq!(status["allowed"],true);
        assert_eq!(http(address,"GET","/api/v1/presentation/albums",Some(&promoted_login),"").1["total"],1);
        assert_eq!(http(address,"GET",annotation,Some(&promoted_login),"").1["annotation"]["note"],"Retained private note");
        assert_eq!(std::fs::read(fixture.0.data_dir.join("user.json")).unwrap(),personal);
        // The account write is the single commit point; no second policy-file publication is needed.
        assert_eq!(std::fs::read(aede_core::parental::path(&fixture.0.data_dir)).unwrap(),policy_bytes);
        let list = http(address,"GET","/api/admin/v1/accounts",Some(&admin),"").1;
        let promoted_row = list.as_array().unwrap().iter().find(|row|row["username"]=="alice").unwrap();
        assert!(promoted_row["parental_locked_by"].is_null());
        assert_eq!(http(address,"GET","/api/admin/v1/accounts/bob/parental",Some(&admin),"").1,other_policy);
        assert_eq!(http(address,"PATCH",path,Some(&admin),r#"{"role":"user"}"#).0,200);
        let user = login(address,"alice");
        assert_eq!(http(address,"GET","/api/me/v1/parental",Some(&user),"").1["policy"]["enabled"],false);
        let policy_path = "/api/admin/v1/accounts/alice/parental";
        let stale = json!({"expected_owner":before["owner"],"expected_revision":before["revision"],"policy":rules});
        assert_eq!(http(address,"PUT",policy_path,Some(&admin),&stale.to_string()).0,409);
        let current = http(address,"GET",policy_path,Some(&admin),"").1;
        assert!(current["revision"].as_u64().unwrap()>before["revision"].as_u64().unwrap());
        save_policy(address,&admin,"alice",rules);
        assert_eq!(http(address,"GET","/api/v1/presentation/albums",Some(&user),"").1["total"],0);
    }).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn confirmed_promotion_refuses_other_supervisors_and_stale_targets_or_policies() {
    let fixture = Fixture::new();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move||{
        let admin=login(address,"operator");
        assert_eq!(http(address,"POST","/api/admin/v1/accounts",Some(&admin),&json!({"username":"second-admin","password":PASSWORD,"role":"admin"}).to_string()).0,201);
        let other=login(address,"second-admin");
        let before=save_policy(address,&admin,"alice",policy(vec![]));
        let body=json!({"expected_owner":before["owner"],"role":"admin","clear_parental":true,"expected_parental_revision":before["revision"]});
        let path="/api/admin/v1/accounts/alice";
        assert_eq!(http(address,"PATCH",path,Some(&other),&body.to_string()).0,403);
        let mut stale=body.clone();stale["expected_owner"]=json!("replaced-owner");
        assert_eq!(http(address,"PATCH",path,Some(&admin),&stale.to_string()).0,409);
        stale=body.clone();stale["expected_parental_revision"]=json!(0);
        assert_eq!(http(address,"PATCH",path,Some(&admin),&stale.to_string()).0,409);
        for change in [json!({"clear_parental":true,"role":"user"}),json!({"role":"admin","clear_parental":false}),json!({"role":"admin","clear_parental":true})] {
            assert_eq!(http(address,"PATCH",path,Some(&admin),&change.to_string()).0,400);
        }
        assert_eq!(http(address,"GET",path,Some(&admin),"").1["role"],"user");
    }).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn deleting_a_promoted_account_does_not_restore_its_old_supervision_lock() {
    let fixture = Fixture::new();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let admin = login(address, "operator");
        let before = save_policy(address, &admin, "alice", policy(vec![]));
        let path = "/api/admin/v1/accounts/alice";
        let body = json!({"expected_owner":before["owner"],"role":"admin","clear_parental":true,"expected_parental_revision":before["revision"]});
        assert_eq!(http(address, "PATCH", path, Some(&admin), &body.to_string()).0, 200);
        let body = json!({"expected_owner":before["owner"]});
        assert_eq!(http(address, "DELETE", path, Some(&admin), &body.to_string()).0, 204);
        let accounts = http(address, "GET", "/api/admin/v1/accounts", Some(&admin), "").1;
        let operator = accounts.as_array().unwrap().iter().find(|row| row["username"] == "operator").unwrap();
        assert!(operator["parental_locked_by"].is_null(), "obsolete lock must not return after credentials are removed");
    }).await.unwrap();
    server.abort();
}
