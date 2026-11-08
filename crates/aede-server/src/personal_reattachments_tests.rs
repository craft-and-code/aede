use super::*;
use crate::accounts_test_support::{Fixture, http, login};

#[tokio::test]
async fn recovery_is_owner_private_previewed_revision_bound_and_reversible() {
    let fixture = Fixture::new();
    let alice = fixture.accounts().find("alice").unwrap().id.clone();
    let bob = fixture.accounts().find("bob").unwrap().id.clone();
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let from = EntityRef::new(EntityKind::Track, "/old/moved.flac");
    let to = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut data = UserData::default();
    data.entry(&alice, &from, 1).note = Some("Keep my note".into());
    data.entry(&bob, &from, 1).note = Some("Other owner's note".into());
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        let path = "/api/me/v1/reattachments";
        let get = http(address, "GET", path, Some(&alice), "");
        assert_eq!(get.0, 200, "{}", get.1);
        assert_eq!(get.1["total"], 1);
        assert_eq!(get.1["items"][0]["summary"]["annotations"], 1);
        let preview = json!({"action":"preview","from":from.to_token(),"to":to.to_token()});
        assert_eq!(
            http(address, "POST", path, Some(&auditor), &preview.to_string()).0,
            403
        );
        let (code, answer, _) = http(address, "POST", path, Some(&alice), &preview.to_string());
        assert_eq!(code, 200, "{answer}");
        assert_eq!(answer["applied"], false);
        assert_eq!(http(address, "GET", path, Some(&alice), "").1["total"], 1);
        let mut apply = preview.clone();
        apply["action"] = json!("apply");
        apply["revision"] = json!("outdated");
        assert_eq!(
            http(address, "POST", path, Some(&alice), &apply.to_string()).0,
            409
        );
        apply["revision"] = answer["revision"].clone();
        let (code, saved, _) = http(address, "POST", path, Some(&alice), &apply.to_string());
        assert_eq!(code, 200, "{saved}");
        assert_eq!(http(address, "GET", path, Some(&alice), "").1["total"], 0);
        assert_eq!(http(address, "GET", path, Some(&bob), "").1["total"], 1);
        let undo = json!({"action":"preview_undo","id":saved["id"]});
        assert_eq!(
            http(address, "POST", path, Some(&bob), &undo.to_string()).0,
            400
        );
        let (code, answer, _) = http(address, "POST", path, Some(&alice), &undo.to_string());
        assert_eq!(code, 200, "{answer}");
        let undo = json!({"action":"undo","id":saved["id"],"revision":answer["revision"]});
        assert_eq!(
            http(address, "POST", path, Some(&alice), &undo.to_string()).0,
            200
        );
        assert_eq!(http(address, "GET", path, Some(&alice), "").1["total"], 1);
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{path}?view=history"),
                Some(&alice),
                ""
            )
            .1["items"][0]["can_undo"],
            false
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn artist_filtered_accounts_cannot_read_or_preview_unresolved_identities() {
    let fixture = Fixture::new();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let admin = login(address, "operator");
        let alice = login(address, "alice");
        crate::parental_test_support::save_policy(
            address,
            &admin,
            "alice",
            crate::parental_test_support::policy(vec!["artist:restricted"]),
        );
        let path = "/api/me/v1/reattachments";
        let result = http(address, "GET", path, Some(&alice), "");
        assert_eq!(result.0, 403, "{}", result.1);
        assert_eq!(result.1["error"]["code"], "reattachment_filtered");
        assert_eq!(
            http(
                address,
                "POST",
                path,
                Some(&alice),
                &json!({"action":"preview","from":"track:old","to":"track:new"}).to_string()
            )
            .0,
            403
        );
    })
    .await
    .unwrap();
    server.abort();
}
