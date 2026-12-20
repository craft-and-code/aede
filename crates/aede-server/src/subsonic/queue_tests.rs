//! Real HTTP save/restore workflows; no audio device or decoding is involved.
use super::*;
use crate::{
    accounts_test_support::Fixture,
    subsonic::{
        opaque_id,
        test_support::{json_request, key, request},
    },
};
use aede_core::{model, store, user};

fn fixture() -> (Fixture, Vec<String>) {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("music");
    let files = ["First", "Second"]
        .into_iter()
        .map(|title| {
            let mut tags = aede_core::tags::RawTags::default();
            tags.insert("artist", "Example Artist");
            tags.insert("album", "Example Album");
            tags.insert("title", title);
            model::ScannedFile {
                path: music.join(format!("{title}.flac")).to_str().unwrap().into(),
                size: 42,
                mtime: 0,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalog = model::build(
        files,
        vec![music.to_str().unwrap().into()],
        1_700_000_000,
        &[],
    );
    let ids = catalog
        .tracks
        .iter()
        .map(|track| opaque_id(&catalog, EntityKind::Track, track.id).unwrap())
        .collect();
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.blocking_write() = Some(catalog);
    (fixture, ids)
}

fn get(address: std::net::SocketAddr, token: &str) -> Value {
    json_request(
        address,
        &format!("/rest/getPlayQueue.view?apiKey={token}&v=1.16.1&c=QueueClient&f=json"),
    )["subsonic-response"]
        .clone()
}

fn save(address: std::net::SocketAddr, token: &str, extra: &str) -> Value {
    let mut form = format!("apiKey={token}&v=1.16.1&c=Queue%20%26%20Client&f=json");
    if !extra.is_empty() {
        form.push('&');
        form.push_str(extra);
    }
    let (status, _, bytes) = request(
        address,
        "POST",
        "/rest/savePlayQueue.view",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        &form,
    );
    assert_eq!(status, 200);
    serde_json::from_slice::<Value>(&bytes).unwrap()["subsonic-response"].clone()
}

#[test]
fn empty_queues_can_be_read_and_cleared_even_when_the_catalogue_is_unreadable() {
    let runtime = crate::test_support::test_runtime();
    let (fixture, ids) = fixture();
    let alice = key(&fixture, "alice");
    let bob = key(&fixture, "bob");
    let auditor = key(&fixture, "auditor");
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    assert_eq!(
        save(
            address,
            &alice,
            &format!("id={0}&current={0}&position=14", ids[0])
        )["status"],
        "ok"
    );
    let admin = crate::accounts_test_support::login(address, "operator");
    let policy = crate::parental_test_support::policy(vec!["artist:example artist"]);
    crate::parental_test_support::save_policy(address, &admin, "bob", policy);
    let path = store::catalog_path(&fixture.0.data_dir);
    std::fs::write(&path, b"{").unwrap();
    *fixture.0.catalog.blocking_write() = None;

    let empty = serde_json::json!([]);
    assert_eq!(get(address, &bob)["playQueue"]["entry"], empty);
    assert_eq!(get(address, &alice)["status"], "failed");
    assert_eq!(save(address, &auditor, "")["error"]["code"], 50);
    assert_eq!(save(address, &alice, "position=1")["error"]["code"], 10);
    assert_eq!(get(address, &alice)["status"], "failed");
    assert_eq!(save(address, &alice, "position=0")["status"], "ok");
    let cleared = get(address, &alice);
    assert_eq!(cleared["playQueue"]["entry"], empty);
    assert_eq!(cleared["playQueue"]["position"], 0);
    assert!(cleared["playQueue"].get("current").is_none());
    assert_eq!(
        get(address, &bob)["playQueue"],
        serde_json::json!({"entry": [], "username": "bob"})
    );
    assert_eq!(save(address, &bob, "")["status"], "ok");
    assert_eq!(get(address, &bob)["playQueue"]["position"], 0);
    assert_eq!(std::fs::read(path).unwrap(), b"{");
    server.abort();
}

#[test]
fn m25_queue_http_preserves_repetitions_owner_state_and_client_metadata_without_listens() {
    let runtime = crate::test_support::test_runtime();
    let (fixture, ids) = fixture();
    let tokens = [
        key(&fixture, "alice"),
        key(&fixture, "bob"),
        key(&fixture, "auditor"),
    ];
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let empty = get(address, &tokens[0]);
    assert_eq!(empty["status"], "ok", "{empty}");
    assert_eq!(empty["playQueue"]["entry"], json!([]));
    let body = save(
        address,
        &tokens[0],
        &format!(
            "id={}&id={}&id={}&current={}&position=1234",
            ids[0], ids[1], ids[0], ids[1]
        ),
    );
    assert_eq!(body["status"], "ok", "{body}");
    let body = get(address, &tokens[0]);
    assert_eq!(body["status"], "ok", "{body}");
    let queue = &body["playQueue"];
    let returned: Vec<_> = queue["entry"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        returned,
        [ids[0].as_str(), ids[1].as_str(), ids[0].as_str()]
    );
    assert_eq!(queue["current"], ids[1]);
    assert_eq!(queue["position"], 1234);
    assert_eq!(queue["username"], "alice");
    assert_eq!(queue["changedBy"], "Queue & Client");
    assert!(
        queue["changed"]
            .as_str()
            .is_some_and(|date| date.ends_with('Z'))
    );
    let path = user::user_path(&fixture.0.data_dir);
    let data = user::load(&path).unwrap().unwrap();
    assert_eq!(data.client_queue(&owner).unwrap().tracks.len(), 3);
    assert!(data.playlists.is_empty() && data.playback_states.is_empty());
    assert!(data.plays.is_empty() && data.counts.is_empty() && data.scrobbles.is_empty());
    let before = std::fs::read(&path).unwrap();
    for token in &tokens {
        let reply = get(address, token);
        assert_eq!(reply["status"], "ok", "{reply}");
    }
    assert_eq!(get(address, &tokens[1])["playQueue"]["entry"], json!([]));
    assert_eq!(get(address, &tokens[2])["playQueue"]["entry"], json!([]));
    let denied = save(
        address,
        &tokens[2],
        &format!("id={}&current={}", ids[0], ids[0]),
    );
    assert_eq!(denied["error"]["code"], 50);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let bob = save(
        address,
        &tokens[1],
        &format!("id={}&current={}&position=", ids[0], ids[0]),
    );
    assert_eq!(bob["status"], "ok", "{bob}");
    assert_eq!(get(address, &tokens[1])["playQueue"]["position"], 0);
    assert_eq!(save(address, &tokens[0], "")["status"], "ok");
    assert_eq!(get(address, &tokens[0])["playQueue"]["entry"], json!([]));
    assert_eq!(
        get(address, &tokens[1])["playQueue"]["entry"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let before = std::fs::read(&path).unwrap();
    let (status, _, body) = request(
        address,
        "GET",
        &format!("/rest/getPlayQueue?apiKey={}&v=1.16.1&c=reader", tokens[1]),
        "",
        "",
    );
    assert_eq!(status, 200);
    let xml = String::from_utf8(body).unwrap();
    assert!(
        xml.contains("<playQueue") && xml.contains("changedBy=\"Queue &amp; Client\""),
        "{xml}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    server.abort();
}

#[test]
fn m25_queue_http_invalid_saves_and_missing_members_preserve_the_complete_saved_queue() {
    let runtime = crate::test_support::test_runtime();
    let (fixture, ids) = fixture();
    let token = key(&fixture, "alice");
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    assert_eq!(
        save(
            address,
            &token,
            &format!(
                "id={}&id={}&current={}&position=400",
                ids[0], ids[1], ids[1]
            )
        )["status"],
        "ok"
    );
    let path = user::user_path(&fixture.0.data_dir);
    let before = std::fs::read(&path).unwrap();
    for extra in [
        format!("id={}", ids[0]),
        format!("id={}&current={}", ids[0], ids[1]),
        "id=track-unknown&current=track-unknown".into(),
        format!("id={}&current={}&position=-1", ids[0], ids[0]),
        format!("id={}&current={}&position=9007199254740992", ids[0], ids[0]),
        format!("current={}", ids[0]),
        "position=1".into(),
    ] {
        let failed = save(address, &token, &extra);
        assert_eq!(failed["status"], "failed", "{extra}: {failed}");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "failed save replaced the queue"
        );
    }
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let unavailable = model::Catalog {
        scanned_at: catalog.scanned_at,
        roots: catalog.roots.clone(),
        ..Default::default()
    };
    store::save_catalog_only(&unavailable, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.blocking_write() = Some(unavailable);
    let missing = get(address, &token);
    assert_eq!(missing["status"], "failed", "{missing}");
    assert_eq!(missing["error"]["code"], 70);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "a read must retain unavailable references"
    );
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.blocking_write() = Some(catalog);
    assert_eq!(
        get(address, &token)["playQueue"]["entry"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    server.abort();
}
