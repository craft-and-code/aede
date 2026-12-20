use super::*;
use crate::accounts_test_support::{Fixture, http, login};

#[test]
fn applying_a_preview_refuses_an_alias_reassigned_to_another_artist() {
    let state = crate::test_support::sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mbid = "55555555-5555-4555-8555-555555555555";
    catalog.artists[0].mbid = Some(mbid.into());
    let from = EntityRef::new(EntityKind::Artist, "missing artist");
    let alias = format!("artist:mbid:{mbid}");
    let mut data = UserData::default();
    data.entry("alice", &from, 1).note = Some("Archived note".into());
    let preview = execute(
        &catalog,
        &mut data,
        "alice",
        &Change::Preview {
            from: from.to_token(),
            to: alias.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        preview["to"],
        EntityRef::of(&catalog, EntityKind::Artist, 0)
            .unwrap()
            .to_token()
    );

    let mut other = catalog.artists[0].clone();
    other.id = 1;
    other.name = "Other artist".into();
    other.key = "other artist".into();
    catalog.artists[0].mbid = None;
    catalog.artists.push(other);
    let refusal = execute(
        &catalog,
        &mut data,
        "alice",
        &Change::Apply {
            from: from.to_token(),
            to: alias,
            revision: preview["revision"].as_str().unwrap().into(),
        },
    )
    .unwrap_err();
    assert_eq!(refusal.status, StatusCode::CONFLICT);
    assert!(data.relinks.is_empty());
    assert_eq!(
        data.find("alice", &from).unwrap().note.as_deref(),
        Some("Archived note")
    );
}

#[test]
fn an_undo_preview_only_authorizes_the_selected_reattachment() {
    let state = crate::test_support::sample_state();
    let catalog = state.catalog.blocking_read().clone().unwrap();
    let from = EntityRef::new(EntityKind::Track, "/old/track.flac");
    let to = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut data = UserData::default();
    data.entry("alice", &from, 1).note = Some("Archived note".into());
    let first = data.relink("alice", &from, &to, &catalog, 1).unwrap();
    let preview = execute(
        &catalog,
        &mut data,
        "alice",
        &Change::PreviewUndo { id: first },
    )
    .unwrap();
    data.undo_relink("alice", first, 2).unwrap();
    let second = data.relink("alice", &from, &to, &catalog, 3).unwrap();
    let undo = |revision: &Value| Change::Undo {
        id: second,
        revision: revision.as_str().unwrap().to_owned(),
    };
    let refusal = execute(&catalog, &mut data, "alice", &undo(&preview["revision"])).unwrap_err();
    assert_eq!(refusal.status, StatusCode::CONFLICT);
    assert!(data.find("alice", &to).is_some());
    let preview = execute(
        &catalog,
        &mut data,
        "alice",
        &Change::PreviewUndo { id: second },
    )
    .unwrap();
    execute(&catalog, &mut data, "alice", &undo(&preview["revision"])).unwrap();
    assert!(data.find("alice", &from).is_some());
}

#[test]
fn waiting_inventory_and_previews_share_a_read_lock_and_keep_sqlite_cold() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let from = EntityRef::new(EntityKind::Track, "/old/track.flac");
    let to = {
        let held = state.catalog.blocking_read();
        EntityRef::of(held.as_ref().unwrap(), EntityKind::Track, 0).unwrap()
    };
    let mut data = UserData::default();
    data.entry(&owner, &from, 1).note = Some("Archived note".into());
    let catalog = store::catalog_path(&state.data_dir);
    let mut publication = crate::runtime::storage_stamp(&catalog);
    {
        let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
        user::save(&data, &user::user_path(&state.data_dir)).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    runtime.block_on(crate::runtime::refresh_catalog(
        &catalog,
        state,
        &mut publication,
        &mut None,
    ));
    assert!(state.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(crate::test_support::start_server(state.clone()));
    let alice = login(address, "alice");
    let route = "/api/me/v1/reattachments";
    let _reader = StoreLock::try_read(&state.data_dir).unwrap();
    let (status, page, _) = http(address, "GET", route, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["items"][0]["reference"], from.to_token());
    let preview = json!({"action":"preview","from":from.to_token(),"to":to.to_token()});
    let (status, answer, _) = http(address, "POST", route, Some(&alice), &preview.to_string());
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["summary"]["annotations"], 1);
    assert!(state.catalog.blocking_read().is_none());
    server.abort();
}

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

#[tokio::test]
async fn forget_waiting_checks_owner_revision_and_unresolved_identity() {
    let fixture = Fixture::new();
    let alice = fixture.accounts().find("alice").unwrap().id.clone();
    let bob = fixture.accounts().find("bob").unwrap().id.clone();
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let from = EntityRef::new(EntityKind::Track, "/old/waiting.flac");
    let present = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut data = UserData::default();
    data.entry(&alice, &from, 1).note = Some("Old note".into());
    data.entry(&bob, &from, 1).note = Some("Keep this".into());
    data.entry(&alice, &present, 1).note = Some("Keep this too".into());
    let playlist = data
        .create_playlist(
            &alice,
            "Keep this playlist",
            vec![from.clone(), present.clone(), from.clone()],
            1,
        )
        .unwrap();
    let path = user::user_path(&fixture.0.data_dir);
    user::save(&data, &path).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let owner = login(address, "alice");
        let other = login(address, "bob");
        let auditor = login(address, "auditor");
        let route = "/api/me/v1/reattachments";
        let preview = json!({"action":"preview_forget","from":from.to_token()});
        assert_eq!(
            http(address, "POST", route, Some(&auditor), &preview.to_string()).0,
            403
        );
        let result = http(address, "POST", route, Some(&owner), &preview.to_string());
        assert_eq!(result.0, 200, "{}", result.1);
        assert_eq!(result.1["summary"]["annotations"], 1);
        assert_eq!(result.1["summary"]["playlists"], 1);
        assert_eq!(result.1["applied"], false);
        let mut forget = json!({"action":"forget","from":from.to_token(),"revision":"outdated"});
        assert_eq!(
            http(address, "POST", route, Some(&owner), &forget.to_string()).0,
            409
        );
        forget["revision"] = result.1["revision"].clone();
        assert_eq!(
            http(address, "POST", route, Some(&other), &forget.to_string()).0,
            409
        );
        let result = http(address, "POST", route, Some(&owner), &forget.to_string());
        assert_eq!(result.0, 200, "{}", result.1);
        assert_eq!(result.1["applied"], true);
        assert_eq!(http(address, "GET", route, Some(&owner), "").1["total"], 0);
        assert_eq!(http(address, "GET", route, Some(&other), "").1["total"], 1);
        let saved = user::load(&path).unwrap().unwrap();
        assert_eq!(
            saved.playlist(&alice, &playlist).unwrap().tracks,
            vec![present.clone()]
        );
        assert!(saved.find(&alice, &present).is_some());
        let live = json!({"action":"preview_forget","from":present.to_token()});
        assert_eq!(
            http(address, "POST", route, Some(&owner), &live.to_string()).0,
            400
        );
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn forget_all_covers_every_page_and_requires_a_fresh_owner_preview() {
    let fixture = Fixture::new();
    let alice = fixture.accounts().find("alice").unwrap().id.clone();
    let bob = fixture.accounts().find("bob").unwrap().id.clone();
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let present = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let release = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let missing = |index| EntityRef::new(EntityKind::Track, format!("/old/{index:02}.flac"));
    let mut data = UserData::default();
    for index in 0..51 {
        data.entry(&alice, &missing(index), 1).note = Some("Old note".into());
    }
    data.entry(&bob, &missing(0), 1).note = Some("Other owner".into());
    let relinked = EntityRef::new(EntityKind::Release, "old:already-reattached");
    data.entry(&alice, &relinked, 1).note = Some("Keep this".into());
    let relink_id = data
        .relink(&alice, &relinked, &release, &catalog, 1)
        .unwrap();
    data.entry(&alice, &present, 1).note = Some("Keep this track".into());
    let playlist = data
        .create_playlist(
            &alice,
            "Keep this list",
            vec![missing(0), present.clone(), missing(50)],
            1,
        )
        .unwrap();
    let path = user::user_path(&fixture.0.data_dir);
    user::save(&data, &path).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let owner = login(address, "alice");
        let other = login(address, "bob");
        let auditor = login(address, "auditor");
        let route = "/api/me/v1/reattachments";
        let get = || http(address, "GET", route, Some(&owner), "").1;
        let post =
            |token: &str, body: Value| http(address, "POST", route, Some(token), &body.to_string());
        assert_eq!(get()["items"].as_array().unwrap().len(), 50);
        let preview = json!({"action":"preview_forget_all"});
        assert_eq!(post(&auditor, preview.clone()).0, 403);
        let (code, reply, _) = post(&owner, preview.clone());
        assert_eq!(code, 200, "{reply}");
        assert_eq!(reply["total"], 51);
        assert_eq!(reply["summary"]["annotations"], 51);
        assert_eq!(reply["summary"]["playlists"], 1);
        assert_eq!(reply["applied"], false);
        assert_eq!(get()["total"], 51);

        let mut apply = json!({"action":"forget_all","revision":reply["revision"]});
        assert_eq!(post(&other, apply.clone()).0, 409);
        data.entry(&alice, &missing(50), 2).note = Some("New version".into());
        user::save(&data, &path).unwrap();
        assert_eq!(post(&owner, apply.clone()).0, 409);
        assert_eq!(get()["total"], 51);
        apply["revision"] = post(&owner, preview.clone()).1["revision"].clone();
        let (code, reply, _) = post(&owner, apply);
        assert_eq!(code, 200, "{reply}");
        assert_eq!(reply["applied"], true);
        assert_eq!(get()["total"], 0);

        let history = http(
            address,
            "GET",
            &format!("{route}?view=history"),
            Some(&owner),
            "",
        )
        .1;
        assert_eq!(history["total"], 1);
        assert_eq!(history["items"][0]["id"], relink_id);
        assert_eq!(history["items"][0]["can_undo"], true);
        let empty = post(&owner, preview).1;
        assert_eq!(empty["total"], 0);
        assert_eq!(
            post(
                &owner,
                json!({"action":"forget_all","revision":empty["revision"]})
            )
            .0,
            409
        );

        let saved = user::load(&path).unwrap().unwrap();
        assert!(saved.find(&bob, &missing(0)).is_some());
        assert!(saved.find(&alice, &present).is_some());
        assert_eq!(
            saved.playlist(&alice, &playlist).unwrap().tracks,
            vec![present]
        );
    })
    .await
    .unwrap();
    server.abort();
}
