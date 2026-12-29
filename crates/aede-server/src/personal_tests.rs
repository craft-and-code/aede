//! Behavioural tests for authenticated personal-data routes.

use super::*;

#[test]
fn m2_nested_object_audit_personal_mutations_refuse_positional_records_before_writing() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server, test_runtime};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (artist, album, relation) = {
        let mut held = fixture.0.catalog.blocking_write();
        let catalog = held.as_mut().unwrap();
        catalog.relations.push(aede_core::model::Relation {
            source_kind: EntityKind::Artist,
            source_id: 0,
            target_kind: EntityKind::Release,
            target_id: 0,
            kind: "credit:producer".into(),
            weight: 1,
            source: "tags".into(),
        });
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        let artist = EntityRef::of(catalog, EntityKind::Artist, 0).unwrap();
        let album = EntityRef::of(catalog, EntityKind::Release, 0).unwrap();
        let relation = aede_core::graph::edges(catalog, &aede_core::sources::Sources::default())
            .into_iter()
            .find(|edge| {
                edge.reference.kind == "credit:producer"
                    && edge.reference.source == artist
                    && edge.reference.target == album
            })
            .unwrap()
            .reference
            .id();
        (artist.to_token(), album.to_token(), relation)
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let (status, collection, _) = http(
        address,
        "PUT",
        "/api/me/v1/collection?name=NestedRecords",
        Some(&alice),
        r#"{"kind":"manual","create_only":true}"#,
    );
    assert_eq!(status, 200, "{collection}");
    let relation_route = format!(
        "/api/me/v1/relation-annotations?ref={}&id={relation}",
        encoded(&artist)
    );
    let text = serde_json::json!({"note":null,"tags":[]});
    let changed = serde_json::json!({"note":"Reviewed context","tags":[]});
    let radio = serde_json::json!({
        "uuid":"12345678-1234-4234-8234-123456789abc",
        "name":"Example Radio","country":"France","tags":"rock","codec":"MP3","bitrate":128
    });
    let cases = [
        (
            "relation expected",
            "PUT",
            relation_route.clone(),
            serde_json::json!({"expected":[null,[]],"value":changed}),
            serde_json::json!({"expected":text,"value":changed}),
        ),
        (
            "relation value",
            "PUT",
            relation_route,
            serde_json::json!({"expected":text,"value":["Reviewed context",[]]}),
            serde_json::json!({"expected":text,"value":changed}),
        ),
        (
            "video exclusion",
            "PUT",
            format!("/api/me/v1/annotation?ref={}", encoded(&album)),
            serde_json::json!({"video_exclusion":["0000000000000001",true]}),
            serde_json::json!({"video_exclusion":{"id":"0000000000000001","hidden":true}}),
        ),
        (
            "radio snapshot",
            "PATCH",
            format!(
                "/api/me/v1/collection?id={}",
                collection["id"].as_str().unwrap()
            ),
            serde_json::json!({
                "action":"add","revision":collection["revision"],
                "radios":[["12345678-1234-4234-8234-123456789abc","Example Radio","France",null,"rock","MP3",128,null]]
            }),
            serde_json::json!({"action":"add","revision":collection["revision"],"radios":[radio]}),
        ),
    ];
    let path = user::user_path(&fixture.0.data_dir);
    let before = std::fs::read(&path).unwrap();
    let mut failures = Vec::new();
    for (name, method, route, invalid, valid) in cases {
        let (status, reply, _) = http(address, method, &route, Some(&alice), &invalid.to_string());
        let after = std::fs::read(&path).unwrap();
        // Reset only the private fixture between independent protocol cases.
        std::fs::write(&path, &before).unwrap();
        let (accepted, positive, _) =
            http(address, method, &route, Some(&alice), &valid.to_string());
        if status != 400 || after != before || accepted != 200 {
            failures.push(format!(
                "{name}: positional status={status}, unchanged={}, reply={reply}; object status={accepted}, reply={positive}",
                after == before
            ));
        }
        std::fs::write(&path, &before).unwrap();
    }
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn personal_read_can_outlast_a_brief_burst_without_adding_workers() {
    let slots = Arc::new(Semaphore::new(1));
    let occupied = slots.clone().acquire_owned().await.unwrap();
    let (result, ()) = tokio::join!(read_personal_slot(&slots), async {
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        drop(occupied);
    });
    let permit = result.unwrap_or_else(|_| panic!("brief read contention is absorbed"));
    assert_eq!(slots.available_permits(), 0);
    drop(permit);
    assert_eq!(slots.available_permits(), 1);
}

#[test]
fn admitted_personal_workers_keep_their_read_budget_after_caller_cancellation() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let state = crate::test_support::sample_state();
        let capacity = state.playback_preparation_slots.available_permits();
        let permit = inspection::playback_read_slot(&state)
            .await
            .unwrap_or_else(|_| panic!("admit fixture read"));
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let worker = spawn_personal_admitted(permit, move || {
            started.send(()).unwrap();
            let _ = held.recv();
            Ok(())
        });
        ready.await.unwrap();
        drop(worker);
        let retained = state.playback_preparation_slots.available_permits();
        drop(release);
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert_eq!(retained, capacity - 1);
        assert_eq!(
            state.playback_preparation_slots.available_permits(),
            capacity
        );
    });
}

use axum::body::Body;
use std::io::{Read, Write};
use std::sync::Arc;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

#[test]
fn personal_selectors_reject_oversized_names_and_references_before_store_reads() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let name = "x".repeat(257);
        let read = collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: name.clone(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", ""),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(read.status, StatusCode::BAD_REQUEST);
        assert_eq!(read.code, "invalid_query");
        let delete = delete_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name,
                ..Default::default()
            })),
            request("/api/admin/v1/collection", ""),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(delete.status, StatusCode::BAD_REQUEST);
        let read = annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: format!("track:{}", "x".repeat(MAX_REFERENCE_BYTES)),
            })),
            request("/api/admin/v1/annotation", ""),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(read.status, StatusCode::BAD_REQUEST);
        assert!(!user::user_path(&state.data_dir).exists());
        cleanup(&state);
    });
}

fn state() -> ApiState {
    let mut state = crate::test_support::sample_state();
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let sequence = NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed);
    state.data_dir = std::env::temp_dir().join(format!(
        "aede_personal_api_{}_{}_{}",
        std::process::id(),
        nonce,
        sequence
    ));
    state.admin = Some(Admin {
        token: TOKEN.into(),
        data_dir: state.data_dir.clone(),
        scan: Arc::new(|_| Ok(())),
        job: Arc::new(|_, _| Ok(JobOutput::default())),
    });
    store::save_catalog_only(
        state.catalog.try_read().unwrap().as_ref().unwrap(),
        &store::catalog_path(&state.data_dir),
    )
    .unwrap();
    state
}

// Publish a new track without refreshing the server's old in-memory catalog.
async fn add_track_on_disk(state: &ApiState) -> EntityRef {
    let mut catalog = state.catalog.read().await.clone().unwrap();
    let mut file = catalog.files[0].clone();
    file.id = 1;
    file.path = "/music/new-album/01.flac".into();
    file.size = 99;
    catalog.files.push(file);
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    track.release_id = None;
    track.recording_id = 1;
    catalog.tracks.push(track);
    let mut recording = catalog.recordings[0].clone();
    recording.id = 1;
    recording.mbid = Some("new-recording".into());
    recording.track_ids = vec![1];
    recording.work_ids.clear();
    catalog.recordings.push(recording);
    catalog.scanned_at += 1;
    let reference = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    let _guard = StoreLock::acquire(&state.data_dir).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(&state.data_dir)).unwrap();
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &reference, 1).note = Some("belongs to the new track".into());
    user::save(&data, &user::user_path(&state.data_dir)).unwrap();
    reference
}

#[test]
fn every_personal_write_preserves_notes_when_the_cached_catalog_is_stale() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let old_track = track(&state).await;
        for operation in ["collection", "annotation", "history", "delete"] {
            let added = add_track_on_disk(&state).await;
            if operation == "delete" {
                let path = user::user_path(&state.data_dir);
                let mut data = user::load(&path).unwrap().unwrap();
                data.save_collection(LOCAL_USER, "saved", "loved", 1).unwrap();
                user::save(&data, &path).unwrap();
            }
            match operation {
                "collection" => {
                    let _ = save_collection(State(state.clone()), Ok(Query(NameQuery { name: "saved".into() , ..Default::default() })),
                        request("/api/admin/v1/collection?name=saved", r#"{"expression":"loved"}"#))
                        .await.unwrap();
                }
                "annotation" => {
                    let _ = update_annotation(State(state.clone()), Ok(Query(RefQuery { reference: old_track.clone() })),
                        request("/api/admin/v1/annotation", r#"{"rating":4}"#)).await.unwrap();
                }
                "history" => {
                    let _ = record_history(State(state.clone()), request("/api/admin/v1/history",
                        &format!(r#"{{"track":"{old_track}","at":100,"ms_played":10,"completed":true}}"#)))
                        .await.unwrap();
                }
                _ => {
                    delete_collection(State(state.clone()), Ok(Query(NameQuery { name: "saved".into() , ..Default::default() })),
                        request("/api/admin/v1/collection?name=saved", "")).await.unwrap();
                }
            }
            let saved = user::load(&user::user_path(&state.data_dir)).unwrap().unwrap();
            assert_eq!(saved.find(LOCAL_USER, &added).and_then(|item| item.note.as_deref()),
                Some("belongs to the new track"), "{operation} must not reattach a note to the old track");
        }
        cleanup(&state);
    });
}

#[test]
fn personal_targets_are_resolved_against_the_current_disk_catalog() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let added = add_track_on_disk(&state).await;
        let reference = added.to_token();
        let old_track = track(&state).await;
        let read = annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: old_track,
            })),
            request("/api/admin/v1/annotation", ""),
        )
        .await
        .unwrap();
        assert!(
            read.0.annotation.is_none(),
            "a stale read must not display another track's note"
        );
        let changed = update_annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: reference.clone(),
            })),
            request("/api/admin/v1/annotation", r#"{"rating":5}"#),
        )
        .await
        .unwrap();
        assert_eq!(
            changed.0.annotation.unwrap().note.as_deref(),
            Some("belongs to the new track")
        );
        let _ = record_history(
            State(state.clone()),
            request(
                "/api/admin/v1/history",
                &format!(r#"{{"track":"{reference}","ms_played":10,"completed":true}}"#),
            ),
        )
        .await
        .unwrap();
        // A stale cached entity must also stop being writable once removed on disk.
        store::save_catalog_only(&Catalog::default(), &store::catalog_path(&state.data_dir))
            .unwrap();
        let before = std::fs::read(user::user_path(&state.data_dir)).unwrap();
        let error = update_annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: track(&state).await,
            })),
            request("/api/admin/v1/annotation", r#"{"loved":true}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, "entity_not_found");
        let error = record_history(
            State(state.clone()),
            request(
                "/api/admin/v1/history",
                &format!(
                    r#"{{"track":"{}","ms_played":10,"completed":true}}"#,
                    track(&state).await
                ),
            ),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.code, "entity_not_found");
        assert_eq!(
            std::fs::read(user::user_path(&state.data_dir)).unwrap(),
            before
        );
        cleanup(&state);
    });
}

#[test]
fn personal_updates_refuse_unreadable_catalogs_and_busy_stores_without_changing_notes() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        add_track_on_disk(&state).await;
        let path = user::user_path(&state.data_dir);
        let before = std::fs::read(&path).unwrap();
        let guard = StoreLock::acquire(&state.data_dir).unwrap();
        let error = save_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "saved".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", r#"{"expression":"loved"}"#),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.code, "store_busy");
        drop(guard);
        let catalog_path = store::catalog_path(&state.data_dir);
        std::fs::write(&catalog_path, "invalid JSON").unwrap();
        let error = save_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "saved".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", r#"{"expression":"loved"}"#),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(catalog_path).unwrap();
        let error = save_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "saved".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", r#"{"expression":"loved"}"#),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        cleanup(&state);
    });
}

#[test]
fn personal_history_pages_follow_event_time_including_legacy_out_of_order_events() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let reference = track(&state).await;
        for at in [200, 100, 300] {
            let _ = record_history(
                State(state.clone()),
                request(
                    "/api/admin/v1/history",
                    &format!(
                        r#"{{"track":"{reference}","at":{at},"ms_played":10,"completed":true}}"#
                    ),
                ),
            )
            .await
            .unwrap();
        }
        // Also simulate an existing file saved by the old, arrival-ordered API.
        let path = user::user_path(&state.data_dir);
        let mut saved = user::load(&path).unwrap().unwrap();
        saved.plays.sort_by_key(|play| std::cmp::Reverse(play.at));
        user::save(&saved, &path).unwrap();
        let response = history(
            State(state.clone()),
            Ok(Query(HistoryQuery {
                offset: Some("0".into()),
                limit: Some("2".into()),
                radio: false,
                podcast: false,
                video: false,
            })),
            request("/api/admin/v1/history", ""),
        )
        .await
        .unwrap();
        assert_eq!(response.0.page.total, 3);
        assert_eq!(
            response.0.page.items[0].at, 300,
            "sorting must happen before pagination"
        );
        assert_eq!(response.0.page.items[0].play_count, 3);
        assert_eq!(response.0.page.items[0].last_played, 300);
        cleanup(&state);
    });
}

#[test]
fn sqlite_history_page_uses_a_shared_read_without_hydrating_the_catalogue() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{start_server, test_runtime};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = &state.data_dir;
    let legacy = store::catalog_path(path);
    let mut known = runtime::storage_stamp(&legacy);
    *state.loaded_stamp.blocking_write() = known;
    let accounts = fixture.accounts();
    let owner = &accounts.find("alice").unwrap().id;
    let other = &accounts.find("bob").unwrap().id;
    let (key, performer) = {
        let _writer = StoreLock::try_acquire(path).unwrap();
        let mut guard = state.catalog.blocking_write();
        let catalogue = guard.as_mut().unwrap();
        catalogue.releases[0].title = "Fictional Edition".to_owned();
        let id = catalogue.tracks[0].id;
        catalogue.credits.push(aede_core::model::Credit {
            artist_id: 0,
            entity_kind: EntityKind::Track,
            entity_id: id,
            role: "main".into(),
            credited_as: Some("Credited Performer".into()),
            attributes: vec![],
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        });
        store::save_catalog_only(catalogue, &legacy).unwrap();
        let reference = EntityRef::of(catalogue, EntityKind::Track, 0).unwrap();
        let mut data = UserData::default();
        for (owner, at) in [(owner, 1), (other, 2), (owner, 3)] {
            data.record_play(Play {
                owner: owner.clone(),
                track: reference.clone(),
                at,
                ms_played: 123,
                position_ms: Some(123),
                completed: false,
            });
        }
        data.remember_played_file(catalogue.file(catalogue.track(0).unwrap().file_id).unwrap());
        user::save(&data, &user::user_path(path)).unwrap();
        store::sqlite::migrate(path).unwrap();
        (
            reference.to_token(),
            EntityRef::of(catalogue, EntityKind::Artist, 0)
                .unwrap()
                .to_token(),
        )
    };
    runtime.block_on(runtime::refresh_catalog(
        &legacy, state, &mut known, &mut None,
    ));
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let token = login(address, "alice");
    let _reader = StoreLock::try_read(path).unwrap();
    let (status, page, _) = http(
        address,
        "GET",
        "/api/me/v1/history?limit=1",
        Some(&token),
        "",
    );
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["track"], key);
    assert_eq!(page["items"][0]["at"], 3);
    assert_eq!(page["items"][0]["play_count"], 2);
    assert_eq!(page["tracks"].as_array().unwrap().len(), 1);
    assert_eq!(page["tracks"][0]["track"], key);
    assert_eq!(page["tracks"][0]["album"], "Fictional Edition");
    assert_eq!(page["tracks"][0]["artist"], "Credited Performer");
    assert_eq!(
        page["tracks"][0]["artists"],
        serde_json::json!([{"reference": performer, "name": "Credited Performer"}])
    );
    assert!(page["tracks"][0]["title"].as_str().is_some());
    assert!(
        page["tracks"][0]["release"]
            .as_str()
            .unwrap()
            .starts_with("release:")
    );
    assert!(state.catalog.blocking_read().is_none());
    server.abort();
}

fn request(uri: &str, body: &str) -> Request {
    Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::from(body.to_owned()))
        .unwrap()
}

fn unauthenticated(uri: &str) -> Request {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

async fn release(state: &ApiState) -> String {
    let catalog = state.catalog.read().await;
    EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Release, 0)
        .unwrap()
        .to_token()
}

async fn track(state: &ApiState) -> String {
    let catalog = state.catalog.read().await;
    EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Track, 0)
        .unwrap()
        .to_token()
}

fn cleanup(state: &ApiState) {
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

fn http_request(
    address: std::net::SocketAddr,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, serde_json::Value) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap())
}

#[test]
fn accepted_annotation_aliases_share_one_canonical_record() {
    crate::test_support::test_runtime().block_on(async {
        let state = state();
        let mut catalog = state.catalog.read().await.clone().unwrap();
        catalog.artists[0].mbid = Some("artist-1".into());
        catalog.releases[0].folder = "/music/album".into();
        store::save_catalog_only(&catalog, &store::catalog_path(&state.data_dir)).unwrap();
        for (kind, alias) in [
            (EntityKind::Artist, "artist:mbid:artist-1".to_owned()),
            (
                EntityKind::Recording,
                "recording:local:/music/album/01.flac".to_owned(),
            ),
            (
                EntityKind::Release,
                format!(
                    "{}/CD1",
                    EntityRef::of(&catalog, EntityKind::Release, 0)
                        .unwrap()
                        .to_token()
                ),
            ),
        ] {
            let canonical = EntityRef::of(&catalog, kind, 0).unwrap();
            assert_eq!(
                EntityRef::parse_token(&alias).unwrap().resolve(&catalog),
                Some(0)
            );
            let write = update_annotation(
                State(state.clone()),
                Ok(Query(RefQuery {
                    reference: alias.clone(),
                })),
                request("/api/admin/v1/annotation", r#"{"rating":4}"#),
            )
            .await
            .unwrap();
            for reference in [&alias, &canonical.to_token()] {
                let read = annotation(
                    State(state.clone()),
                    Ok(Query(RefQuery {
                        reference: reference.clone(),
                    })),
                    request("/api/admin/v1/annotation", ""),
                )
                .await
                .unwrap();
                assert_eq!(read.0.annotation.unwrap().rating, Some(4));
            }
            assert_eq!(write.0.reference, canonical.to_token());
            let _ = update_annotation(
                State(state.clone()),
                Ok(Query(RefQuery {
                    reference: canonical.to_token(),
                })),
                request("/api/admin/v1/annotation", r#"{"tags":["shared"]}"#),
            )
            .await
            .unwrap();
            let data = user::load(&user::user_path(&state.data_dir))
                .unwrap()
                .unwrap();
            let rows: Vec<_> = data
                .annotations
                .iter()
                .filter(|row| row.owner == LOCAL_USER && row.target.kind == kind)
                .collect();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].rating, Some(4));
            assert!(rows[0].tags.contains("shared"));
            let cleared = update_annotation(
                State(state.clone()),
                Ok(Query(RefQuery { reference: alias })),
                request("/api/admin/v1/annotation", r#"{"rating":null,"tags":null}"#),
            )
            .await
            .unwrap();
            assert!(cleared.0.annotation.is_none());
        }
        cleanup(&state);
    });
}

#[test]
fn annotation_patch_updates_one_local_owner_and_explicit_null_removes_fields() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let state = state();
        let reference = release(&state).await;
        let response = update_annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: reference.clone(),
            })),
            request(
                "/api/admin/v1/annotation",
                r#"{"loved":true,"rating":5,"note":"great remaster","tags":["vinyl","rare"]}"#,
            ),
        )
        .await
        .unwrap();
        let saved = response.0.annotation.unwrap();
        assert!(saved.loved);
        assert_eq!(saved.rating, Some(5));
        assert_eq!(saved.tags, ["rare", "vinyl"]);
        let response = update_annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: reference.clone(),
            })),
            request(
                "/api/admin/v1/annotation",
                r#"{"loved":false,"rating":null,"note":null,"tags":null}"#,
            ),
        )
        .await
        .unwrap();
        assert!(response.0.annotation.is_none());
        let data = user::load(&user::user_path(&state.data_dir))
            .unwrap()
            .unwrap();
        assert!(
            data.find(LOCAL_USER, &EntityRef::parse_token(&reference).unwrap())
                .is_none()
        );
        cleanup(&state);
    });
}

#[test]
fn personal_writes_validate_before_touching_the_store_and_require_the_token() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let state = state();
        let reference = release(&state).await;
        let error = update_annotation(
            State(state.clone()),
            Ok(Query(RefQuery { reference })),
            request("/api/admin/v1/annotation?ref=release:x", r#"{"rating":6}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, "invalid_parameters");
        let error = annotation(
            State(state.clone()),
            Ok(Query(RefQuery {
                reference: "release:x".into(),
            })),
            unauthenticated("/api/admin/v1/annotation?ref=release:x"),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, "unauthorized");
        assert!(!user::user_path(&state.data_dir).exists());
        cleanup(&state);
    });
}

#[test]
fn history_and_collections_are_owned_by_the_local_profile() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let state = state();
        let track = track(&state).await;
        let history_response = record_history(
            State(state.clone()),
            request(
                "/api/admin/v1/history",
                &format!(
                    r#"{{"track":"{}","at":100,"ms_played":1234,"completed":true}}"#,
                    track
                ),
            ),
        )
        .await
        .unwrap();
        assert_eq!(history_response.0, StatusCode::CREATED);
        assert_eq!(history_response.1.0.play_count, 1);
        let collection = save_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "Metal".into(),
                ..Default::default()
            })),
            request(
                "/api/admin/v1/collection?name=Metal",
                r#"{"expression":"genre:metal loved"}"#,
            ),
        )
        .await
        .unwrap();
        assert_eq!(collection.0.name, "Metal");
        let listed = collections(
            State(state.clone()),
            Ok(Query(CollectionListQuery::default())),
            request("/api/admin/v1/collections", ""),
        )
        .await
        .unwrap();
        assert_eq!(listed.0.page.total, 1);
        let deleted = delete_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "metal".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection?name=metal", ""),
        )
        .await
        .unwrap();
        assert_eq!(deleted, StatusCode::NO_CONTENT);
        cleanup(&state);
    });
}

#[test]
fn cli_and_server_listens_share_one_history_and_count() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let token = track(&state).await;
        let reference = EntityRef::parse_token(&token).unwrap();
        let mut data = UserData::default();
        data.record_play(Play {
            position_ms: None,
            owner: LOCAL_USER.into(),
            track: reference.clone(),
            at: 100,
            ms_played: 1_000,
            completed: true,
        });
        user::save(&data, &user::user_path(&state.data_dir)).unwrap();

        let before = history(
            State(state.clone()),
            Ok(Query(HistoryQuery::default())),
            request("/api/admin/v1/history", ""),
        )
        .await
        .unwrap();
        assert_eq!(before.0.page.items.len(), 1);
        assert_eq!(before.0.page.items[0].track, token);
        assert_eq!(before.0.page.items[0].play_count, 1);

        let added = record_history(
            State(state.clone()),
            request(
                "/api/admin/v1/history",
                &format!(r#"{{"track":"{token}","at":101,"ms_played":2000,"completed":true}}"#),
            ),
        )
        .await
        .unwrap();
        assert_eq!(added.1.0.play_count, 2);
        let saved = user::load(&user::user_path(&state.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(saved.play_count(LOCAL_USER, &reference), 2);
        cleanup(&state);
    });
}

#[test]
fn personal_routes_enforce_authentication_and_strict_query_contracts() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let state = state();
        let reference = release(&state).await;
        let data_dir = state.data_dir.clone();
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, crate::router(state, address)).await;
        });
        let encoded = crate::test_support::encoded(&reference);
        let token = format!("Authorization: Bearer {TOKEN}\r\n");

        let (status, body) = tokio::task::spawn_blocking({
            let token = token.clone();
            let encoded = encoded.clone();
            move || {
                http_request(
                    address,
                    "PUT",
                    &format!("/api/admin/v1/annotation?ref={encoded}"),
                    &token,
                    r#"{"loved":true}"#,
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(status, 200);
        assert_eq!(body["annotation"]["loved"], true);

        let (status, body) = tokio::task::spawn_blocking({
            let token = token.clone();
            let encoded = encoded.clone();
            move || {
                http_request(
                    address,
                    "GET",
                    &format!("/api/admin/v1/annotation?ref={encoded}&extra=true"),
                    &token,
                    "",
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], "invalid_query");

        let (status, body) = tokio::task::spawn_blocking(move || {
            http_request(address, "GET", "/api/admin/v1/collections", "", "")
        })
        .await
        .unwrap();
        assert_eq!(status, 401);
        assert_eq!(body["error"]["code"], "unauthorized");

        let origin = format!("Authorization: Bearer {TOKEN}\r\nOrigin: http://{address}\r\n");
        let (status, body) = tokio::task::spawn_blocking(move || {
            http_request(address, "GET", "/api/admin/v1/collections", &origin, "")
        })
        .await
        .unwrap();
        assert_eq!(status, 401);
        assert_eq!(body["error"]["code"], "unauthorized");

        let (status, body) = tokio::task::spawn_blocking(move || {
            http_request(
                address,
                "POST",
                "/api/admin/v1/history?unexpected=true",
                &token,
                r#"{"track":"track:0","ms_played":1,"completed":true}"#,
            )
        })
        .await
        .unwrap();
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], "invalid_query");

        server.abort();
        let _ = std::fs::remove_dir_all(data_dir);
    });
}

#[test]
fn m2_boundaries_audit_annotation_index_keeps_the_first_exact_record() {
    let state = crate::test_support::sample_state();
    let catalog = state.catalog.blocking_read().clone().unwrap();
    let target = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut data = UserData::default();
    data.entry("alice", &target, 1).note = Some("Current note".into());
    let mut duplicate = data.annotations[0].clone();
    duplicate.loved = true;
    duplicate.note = Some("Retained duplicate".into());
    data.annotations.push(duplicate);
    let rows = own_annotations(&data, &catalog, "alice");
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].loved);
    assert_eq!(rows[0].note.as_deref(), Some("Current note"));
}

#[test]
fn m2_personal_cleanup_audit_clear_preserves_retained_duplicates_until_resolved() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server, test_runtime};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let accounts = fixture.accounts();
    let alice_id = accounts.find("alice").unwrap().id.clone();
    let bob_id = accounts.find("bob").unwrap().id.clone();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let target = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let route = format!("/api/me/v1/annotation?ref={}", encoded(&target.to_token()));
    let path = user::user_path(&fixture.0.data_dir);
    let mut initial = UserData::default();
    initial.entry(&alice_id, &target, 1).note = Some("Current note".into());
    let first = initial.annotations[0].clone();
    let mut retained = first.clone();
    retained.loved = true;
    retained.note = Some("Retained duplicate".into());
    initial.annotations.push(retained.clone());
    initial.entry(&bob_id, &target, 2).note = Some("Other owner's note".into());
    let bob = initial.annotations.last().unwrap().clone();
    let seed = |data: &UserData| {
        let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
        user::save(data, &path).unwrap();
        assert_eq!(
            user::load(&path).unwrap().unwrap().annotations,
            data.annotations
        );
    };
    seed(&initial);
    let before = std::fs::read(&path).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let (status, current, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{current}");
    assert_eq!(current["annotation"]["note"], "Current note");
    assert_eq!(current["annotation"]["loved"], false);

    let mut differences = Vec::new();
    for attempt in 0..2 {
        let (status, reply, _) = http(address, "PUT", &route, Some(&alice), r#"{"note":null}"#);
        let unchanged = std::fs::read(&path).unwrap() == before;
        let (read_status, current, _) = http(address, "GET", &route, Some(&alice), "");
        if status != 409
            || reply["error"]["code"] != "annotation_changed"
            || !unchanged
            || read_status != 200
            || current["annotation"]["note"] != "Current note"
            || current["annotation"]["loved"] != false
            || reply.to_string().contains(&bob_id)
            || reply.to_string().contains("Other owner's note")
        {
            differences.push(format!(
                "clear attempt {attempt}: status={status}, reply={reply}, unchanged={unchanged}, read={read_status}/{current}"
            ));
        }
    }

    seed(&initial);
    let (status, reply, _) = http(
        address,
        "PUT",
        &route,
        Some(&alice),
        r#"{"note":"Updated note"}"#,
    );
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["annotation"]["note"], "Updated note");
    let saved = user::load(&path).unwrap().unwrap();
    assert_eq!(
        saved.annotations[1], retained,
        "the later proof remains intact"
    );
    assert_eq!(saved.annotations[2], bob);
    assert_eq!(
        http(address, "GET", &route, Some(&alice), "").1["annotation"]["note"],
        "Updated note"
    );

    for empty_duplicates in [false, true] {
        let mut data = UserData::default();
        data.annotations.push(first.clone());
        if empty_duplicates {
            data.annotations[0].note = None;
            data.annotations.push(data.annotations[0].clone());
        }
        // The same exact target under another owner never forms a duplicate.
        data.annotations.push(bob.clone());
        seed(&data);
        for attempt in 0..2 {
            let (status, reply, _) = http(address, "PUT", &route, Some(&alice), r#"{"note":null}"#);
            assert_eq!(
                status, 200,
                "empty duplicates={empty_duplicates}, attempt={attempt}: {reply}"
            );
            assert!(reply["annotation"].is_null(), "{reply}");
            let (status, current, _) = http(address, "GET", &route, Some(&alice), "");
            assert_eq!(status, 200, "{current}");
            assert!(current["annotation"].is_null(), "{current}");
            assert_eq!(
                user::load(&path).unwrap().unwrap().annotations,
                vec![bob.clone()]
            );
        }
    }
    server.abort();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn annotation_index_is_owner_private_and_keeps_unknown_targets_out_of_results() {
    let state = crate::test_support::sample_state();
    let catalog = state.catalog.blocking_read().clone().unwrap();
    let target = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut data = UserData::default();
    for owner in ["alice", "bob"] {
        data.annotations.push(Annotation {
            owner: owner.into(),
            target: target.clone(),
            loved: true,
            note: Some(format!("{owner} private note")),
            ..Default::default()
        });
    }
    let rows = own_annotations(&data, &catalog, "alice");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].note.as_deref(), Some("alice private note"));
    assert!(own_annotations(&data, &catalog, "nobody").is_empty());
}

#[test]
fn history_reset_requires_confirmation_and_preserves_other_owners_and_annotations() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let reference = EntityRef::parse_token(&track(&state).await).unwrap();
        let only_history = add_track_on_disk(&state).await;
        let mut data = UserData::default();
        for owner in [LOCAL_USER, "other"] {
            data.record_play(Play {
                position_ms: None,
                owner: owner.into(),
                track: reference.clone(),
                at: 1,
                ms_played: 5,
                completed: false,
            });
            data.entry(owner, &reference, 1).note = Some("preserve".into());
        }
        data.record_play(Play {
            position_ms: None,
            owner: LOCAL_USER.into(),
            track: only_history.clone(),
            at: 1,
            ms_played: 5,
            completed: false,
        });
        let catalogue = store::load(&store::catalog_path(&state.data_dir))
            .unwrap()
            .unwrap();
        user::reconcile(&mut data, &catalogue);
        assert_eq!(data.track_identities.len(), 2);
        let path = user::user_path(&state.data_dir);
        user::save(&data, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(
            reset_history(
                State(state.clone()),
                request("/api/admin/v1/history", r#"{"confirm":false}"#)
            )
            .await
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let answer = reset_history(
            State(state.clone()),
            request("/api/admin/v1/history", r#"{"confirm":true}"#),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(answer.events, 2);
        assert_eq!(answer.counters, 2);
        let saved = user::load(&path).unwrap().unwrap();
        assert_eq!(saved.play_count("other", &reference), 1);
        assert_eq!(saved.play_count(LOCAL_USER, &reference), 0);
        assert_eq!(saved.track_identities.len(), 1);
        assert_eq!(saved.track_identities[0].path, reference.key);
        assert_eq!(
            saved.find(LOCAL_USER, &reference).unwrap().note.as_deref(),
            Some("preserve")
        );
        cleanup(&state);
    });
}

#[test]
fn collection_rename_keeps_rule_and_creation_time_and_refuses_collisions() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let path = user::user_path(&state.data_dir);
        let mut data = UserData::default();
        data.save_collection(LOCAL_USER, "Original", "loved", 10)
            .unwrap();
        data.save_collection(LOCAL_USER, "Taken", "rating>=2", 11)
            .unwrap();
        data.save_collection("other", "Other owner", "loved", 12)
            .unwrap();
        user::save(&data, &path).unwrap();
        let rename = collection_updates::rename(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "Original".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", r#"{"name":"Renamed"}"#),
        )
        .await
        .unwrap();
        assert_eq!(rename.0.name, "Renamed");
        assert_eq!(rename.0.expression, "loved");
        assert_eq!(rename.0.created_at, 10);
        let saved = user::load(&path).unwrap().unwrap();
        assert!(saved.collection(LOCAL_USER, "Original").is_none());
        assert_eq!(saved.collections.len(), 3);
        for (old, new, status) in [
            ("Renamed", "taken", StatusCode::CONFLICT),
            ("Other owner", "Unsafe", StatusCode::NOT_FOUND),
            ("Renamed", " ", StatusCode::BAD_REQUEST),
        ] {
            let failure = collection_updates::rename(
                State(state.clone()),
                Ok(Query(NameQuery {
                    name: old.into(),
                    ..Default::default()
                })),
                request(
                    "/api/admin/v1/collection",
                    &serde_json::json!({"name":new}).to_string(),
                ),
            )
            .await
            .err()
            .unwrap();
            assert_eq!(failure.status, status);
        }
        assert_eq!(
            user::load(&path)
                .unwrap()
                .unwrap()
                .collections
                .iter()
                .map(|c| (&c.name, &c.expression, c.created_at))
                .collect::<Vec<_>>(),
            saved
                .collections
                .iter()
                .map(|c| (&c.name, &c.expression, c.created_at))
                .collect::<Vec<_>>()
        );
        let casing = collection_updates::rename(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "renamed".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", r#"{"name":"RENAMED"}"#),
        )
        .await
        .unwrap();
        assert_eq!(casing.0.name, "RENAMED");
        assert_eq!(casing.0.created_at, 10);
        cleanup(&state);
    });
}

#[test]
fn collection_api_edits_keep_a_later_imported_update_time() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let path = user::user_path(&state.data_dir);
        let imported_at = clock::now_seconds() + 86_400;
        let mut data = UserData::default();
        data.save_collection(LOCAL_USER, "Road", "loved", imported_at - 10)
            .unwrap();
        data.collections[0].updated_at = imported_at;
        let id = data.collections[0].id.clone();
        let mut revision = data.collections[0].revision();
        user::save(&data, &path).unwrap();

        for mut edit in [
            serde_json::json!({"name":"New name"}),
            serde_json::json!({"name":"Final name","expression":"played:>=0","revision":""}),
            serde_json::json!({"action":"freeze","revision":""}),
            serde_json::json!({"favourite":true}),
        ] {
            if edit.get("revision").is_some() {
                edit["revision"] = serde_json::json!(revision);
            }
            let reply = collection_updates::rename(
                State(state.clone()),
                Ok(Query(NameQuery {
                    id: Some(id.clone()),
                    ..Default::default()
                })),
                request("/api/admin/v1/collection", &edit.to_string()),
            )
            .await
            .unwrap();
            assert_eq!(reply.0.updated_at, imported_at, "{edit}");
            revision = reply.0.revision;
        }
        let saved = user::load(&path).unwrap().unwrap();
        let held = saved.collection_by_id(LOCAL_USER, &id).unwrap();
        assert_eq!(held.name, "Final name");
        assert!(held.expression.starts_with(aede_core::collections::PREFIX));
        assert!(held.favourite);
        assert_eq!(held.updated_at, imported_at);
        cleanup(&state);
    });
}

#[test]
fn collection_ids_follow_renames_and_never_select_another_owners_collection() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let state = state();
        let path = user::user_path(&state.data_dir);
        let mut data = UserData::default();
        data.save_collection(LOCAL_USER, "Original", "loved", 10)
            .unwrap();
        data.save_collection("other", "Foreign", "loved", 11)
            .unwrap();
        let id = data.collections[0].id.clone();
        let foreign = data.collections[1].id.clone();
        user::save(&data, &path).unwrap();
        let selector = |id: &str| {
            Ok(Query(NameQuery {
                id: Some(id.into()),
                ..Default::default()
            }))
        };
        let renamed = collection_updates::rename(
            State(state.clone()),
            selector(&id),
            request("/api/admin/v1/collection", r#"{"name":"Renamed"}"#),
        )
        .await
        .unwrap();
        assert_eq!(renamed.0.id, id);
        assert_eq!(renamed.0.name, "Renamed");
        let read = collection(
            State(state.clone()),
            selector(&id),
            request("/api/admin/v1/collection", ""),
        )
        .await
        .unwrap();
        assert_eq!(read.0.id, id);
        assert_eq!(read.0.name, "Renamed");
        assert_eq!(read.0.expression, "loved");
        assert_eq!(read.0.created_at, 10);
        let albums = collection_albums(
            State(state.clone()),
            selector(&id),
            request("/api/admin/v1/collection/albums", ""),
        )
        .await
        .unwrap();
        assert_eq!(albums.0["items"], serde_json::json!([]));
        let before = std::fs::read(&path).unwrap();
        for invalid in [
            NameQuery {
                id: Some("bad".into()),
                ..Default::default()
            },
            NameQuery {
                id: Some(id.clone()),
                name: "Renamed".into(),
            },
        ] {
            assert_eq!(
                collection(
                    State(state.clone()),
                    Ok(Query(invalid)),
                    request("/api/admin/v1/collection", "")
                )
                .await
                .err()
                .unwrap()
                .status,
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            collection(
                State(state.clone()),
                selector(&foreign),
                request("/api/admin/v1/collection", "")
            )
            .await
            .err()
            .unwrap()
            .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            collection_updates::rename(
                State(state.clone()),
                selector(&foreign),
                request("/api/admin/v1/collection", r#"{"name":"Stolen"}"#)
            )
            .await
            .err()
            .unwrap()
            .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            delete_collection(
                State(state.clone()),
                selector(&foreign),
                request("/api/admin/v1/collection", "")
            )
            .await
            .err()
            .unwrap()
            .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            delete_collection(
                State(state.clone()),
                selector(&id),
                request("/api/admin/v1/collection", "")
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        let recreated = save_collection(
            State(state.clone()),
            Ok(Query(NameQuery {
                name: "Renamed".into(),
                ..Default::default()
            })),
            request("/api/admin/v1/collection", r#"{"expression":"loved"}"#),
        )
        .await
        .unwrap();
        assert_ne!(recreated.0.id, id);
        assert_eq!(
            collection(
                State(state.clone()),
                selector(&id),
                request("/api/admin/v1/collection", "")
            )
            .await
            .err()
            .unwrap()
            .status,
            StatusCode::NOT_FOUND
        );
        cleanup(&state);
    });
}

#[test]
fn sqlite_annotation_round_trip_with_two_owners_and_shared_reader() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server, test_runtime};
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let dir = &fixture.0.data_dir;
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let target = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let route = format!("/api/me/v1/annotation?ref={}", encoded(&target.to_token()));
    {
        let _lock = StoreLock::try_acquire(dir).unwrap();
        user::save(&UserData::default(), &user::user_path(dir)).unwrap();
        user::sqlite::migrate(dir).unwrap();
        store::sqlite::migrate(dir).unwrap();
    }
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let (status, result, _) = http(
        address,
        "PUT",
        &route,
        Some(&alice),
        r#"{"loved":true,"rating":4,"note":"Alice"}"#,
    );
    assert_eq!(status, 200, "{result}");
    {
        let _reader = StoreLock::try_read(dir).unwrap();
        let (status, current, _) = http(address, "GET", &route, Some(&alice), "");
        assert_eq!(status, 200, "{current}");
        assert_eq!(result, current);
        let (status, current, _) = http(address, "GET", &route, Some(&bob), "");
        assert_eq!(status, 200, "{current}");
        assert!(current["annotation"].is_null());
        assert_eq!(
            http(address, "PUT", &route, Some(&alice), r#"{"loved":false}"#).0,
            409
        );
    }
    let (status, result, _) = http(address, "PUT", &route, Some(&bob), r#"{"rating":2}"#);
    assert_eq!(status, 200, "{result}");
    assert_eq!(
        http(address, "GET", &route, Some(&alice), "").1["annotation"]["rating"],
        4
    );
    server.abort();
}

#[test]
fn burst_admission_personal_work_drops_cancelled_waiters_and_keeps_followers() {
    crate::test_support::test_runtime().block_on(async {
        let slots = Arc::new(Semaphore::new(1));
        let occupied = slots.clone().acquire_owned().await.unwrap();
        let (sent, mut received) = tokio::sync::oneshot::channel();
        let waiting = spawn_personal(slots.clone(), move || {
            let _ = sent.send(());
            Ok(())
        })
        .unwrap_or_else(|_| panic!("short contention should queue"));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), waiting)
                .await
                .is_err()
        );
        let next =
            spawn_personal(slots.clone(), || Ok(42)).unwrap_or_else(|_| panic!("queued follower"));
        let (result, ()) = tokio::join!(next, async {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            drop(occupied);
        });
        assert_eq!(result.unwrap().ok(), Some(42));
        assert!(matches!(
            received.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
    });
}
