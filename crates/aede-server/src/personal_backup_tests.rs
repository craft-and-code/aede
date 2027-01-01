use super::*;
use crate::{
    accounts_test_support::{Fixture, http, login},
    test_support::{start_server, test_runtime},
};
use aede_core::accounts;
const ROUTE: &str = "/api/me/v1/backup";

#[test]
fn account_export_refuses_a_request_body() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let route = format!("{ROUTE}?kind=account");
    for method in ["GET", "HEAD"] {
        let (status, reply, _) = http(address, method, &route, Some(&alice), r#"{"owner":"bob"}"#);
        assert_eq!(status, 400, "{method}: {reply}");
        if method == "GET" {
            assert_eq!(reply["error"]["code"], "invalid_body");
        }
        assert_eq!(http(address, method, &route, Some(&alice), "").0, 200);
    }
    server.abort();
}

#[test]
fn account_restore_preview_binds_the_imported_id_mapping() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let accounts = fixture.accounts();
    let alice_id = &accounts.find("alice").unwrap().id;
    let bob_id = &accounts.find("bob").unwrap().id;
    let path = user::user_path(&state.data_dir);
    let mut data = UserData::default();
    data.save_collection(alice_id, "Archived Jazz", "genre:Jazz", 1)
        .unwrap();
    let mut claimed = data.collections[0].clone();
    user::save(&data, &path).unwrap();
    let archive = account_backup::capture(&state.data_dir, alice_id).unwrap();
    let document = account_backup::to_json(&archive).to_string_compact();
    let original = serde_json::json!({"kind":"account", "document":document});

    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    let preview = || {
        let (status, reply, _) = http(address, "POST", ROUTE, Some(&alice), &original.to_string());
        assert_eq!(status, 200, "{reply}");
        reply
    };
    let apply = |preview: &serde_json::Value| {
        let mut input = original.clone();
        input["apply"] = true.into();
        input["revision"] = preview["revision"].clone();
        input["document_revision"] = preview["document_revision"].clone();
        http(address, "POST", ROUTE, Some(&alice), &input.to_string())
    };

    // The destination no longer contains Alice's collection. The archived ID is free at preview time.
    data.collections.clear();
    user::save(&data, &path).unwrap();
    let first = {
        let _reader = StoreLock::try_read(&state.data_dir).unwrap();
        preview()
    };
    claimed.owner = bob_id.to_owned();
    data.collections.push(claimed.clone());
    user::save(&data, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let (status, reply, _) = apply(&first);
    assert_eq!(status, 409, "{reply}");
    assert_eq!(reply["error"]["code"], "account_backup_changed");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let refreshed = preview();
    data.collections[0].expression = "genre:Rock".into();
    user::save(&data, &path).unwrap();
    let (status, reply, _) = apply(&refreshed);
    assert_eq!(status, 200, "{reply}");
    let restored = user::load(&path).unwrap().unwrap();
    let alice_collection = restored.collection(alice_id, "Archived Jazz").unwrap();
    let bob_collection = restored.collection(bob_id, "Archived Jazz").unwrap();
    assert_ne!(alice_collection.id, claimed.id);
    assert_eq!(bob_collection.id, claimed.id);
    assert_eq!(bob_collection.expression, "genre:Rock");
    server.abort();
}

#[cfg(unix)]
#[test]
fn account_restore_stages_the_personal_file_before_publishing_originals() {
    use aede_core::physical;

    let runtime = test_runtime();
    let source = Fixture::new();
    let source = &source.0.data_dir;
    let fixture = Fixture::new();
    let mut archived = UserData::default();
    let item = "1".repeat(64);
    physical::put(
        &mut archived,
        "portable-source",
        &item,
        0,
        physical::Item {
            title: "Test copy".into(),
            format: "cd".into(),
            status: "owned".into(),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    let photo = physical::Photo {
        id: "2".repeat(64),
        kind: "cover".into(),
        caption: "Test cover".into(),
        extension: "png".into(),
        source: None,
        credit: String::new(),
    };
    archived.physical_items[0].photos.push(photo.clone());
    user::save(&archived, &user::user_path(source)).unwrap();
    physical::assets::save(
        source,
        "portable-source",
        &item,
        &photo,
        include_bytes!("../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    let archive = account_backup::capture(source, "portable-source").unwrap();
    let mut input = serde_json::json!({
        "kind": "account",
        "document": account_backup::to_json(&archive).to_string_compact(),
    });

    let destination = &fixture.0.data_dir;
    let path = user::user_path(destination);
    user::save(&UserData::default(), &path).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let (status, preview, _) = http(address, "POST", ROUTE, Some(&alice), &input.to_string());
    assert_eq!(status, 200, "{preview}");
    let retained = destination.join("retained-user.json");
    std::fs::rename(&path, &retained).unwrap();
    std::os::unix::fs::symlink(&retained, &path).unwrap();
    let before = std::fs::read(&retained).unwrap();
    input["apply"] = true.into();
    input["revision"] = preview["revision"].clone();
    input["document_revision"] = preview["document_revision"].clone();
    let (status, rejected, _) = http(address, "POST", ROUTE, Some(&alice), &input.to_string());
    assert_eq!(status, 500, "{rejected}");
    assert_eq!(rejected["error"]["code"], "account_backup_unavailable");
    assert_eq!(std::fs::read(&retained).unwrap(), before);
    assert!(!destination.join(physical::assets::DIRECTORY).exists());
    server.abort();
}

#[test]
fn m2_private_store_audit_cold_catalogue_cannot_block_account_transfers_or_manual_inventory() {
    use aede_core::{physical, store_lock::StoreLock};

    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for damaged in ["none", "catalog", "conclusions"] {
            let fixture = Fixture::new();
            let held_accounts = fixture.accounts();
            let alice_id = held_accounts.find("alice").unwrap().id.clone();
            let bob_id = held_accounts.find("bob").unwrap().id.clone();
            let auditor_id = held_accounts.find("auditor").unwrap().id.clone();
            let target = EntityRef::new(EntityKind::Release, "portable album");
            let mut data = UserData::default();
            for (owner, note) in [
                (&alice_id, "Archived note"),
                (&bob_id, "Bob private note"),
                (&auditor_id, "Auditor private note"),
            ] {
                data.entry(owner, &target, 1).note = Some(note.into());
            }
            let item = "1".repeat(64);
            let photo = physical::Photo {
                id: "2".repeat(64),
                kind: "cover".into(),
                caption: "Private original".into(),
                extension: "png".into(),
                source: None,
                credit: String::new(),
            };
            physical::put(
                &mut data,
                &alice_id,
                &item,
                0,
                physical::Item {
                    title: "Private copy".into(),
                    format: "cd".into(),
                    status: "owned".into(),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            data.physical_items[0].photos.push(photo.clone());
            let png = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
            physical::assets::save(&fixture.0.data_dir, &alice_id, &item, &photo, png).unwrap();
            let personal_path = user::user_path(&fixture.0.data_dir);
            user::save(&data, &personal_path).unwrap();
            let document = aede_core::account_backup::to_json(
                &aede_core::account_backup::capture(&fixture.0.data_dir, &alice_id).unwrap(),
            )
            .to_string_compact();
            data.entry(&alice_id, &target, 2).note = Some("Current note".into());
            user::save(&data, &personal_path).unwrap();
            let (address, server) = start_server(fixture.0.clone()).await;
            let alice = login(address, "alice");
            let auditor = login(address, "auditor");
            let input = serde_json::json!({"kind":"account","document":document});
            let (status, warm_preview, _) =
                http(address, "POST", ROUTE, Some(&alice), &input.to_string());
            assert_eq!(status, 200, "{warm_preview}");

            let scan = fixture.0.catalog.read().await.as_ref().unwrap().scanned_at;
            {
                let _lock = StoreLock::acquire(&fixture.0.data_dir).unwrap();
                assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
            }
            let path = store::catalog_path(&fixture.0.data_dir);
            let conclusions = aede_core::conclusions::conclusions_path(&fixture.0.data_dir);
            match damaged {
                "catalog" => std::fs::write(&path, b"unreadable unrelated catalogue").unwrap(),
                "conclusions" => {
                    std::fs::write(&conclusions, b"unreadable unrelated conclusions").unwrap()
                }
                _ => {}
            }
            *fixture.0.catalog.write().await = None;
            *fixture.0.sqlite_scan.write().await = Some(scan);
            *fixture.0.loaded_stamp.write().await = crate::runtime::storage_stamp(&path);
            let protected = [
                path,
                conclusions,
                aede_core::sources::sources_path(&fixture.0.data_dir),
                accounts::accounts_path(&fixture.0.data_dir),
                aede_core::parental::path(&fixture.0.data_dir),
            ];
            let before = protected.each_ref().map(|path| std::fs::read(path).ok());
            let user_before = std::fs::read(&personal_path).unwrap();
            for (who, token) in [("alice", &alice), ("auditor", &auditor)] {
                for method in ["GET", "HEAD"] {
                    *fixture.0.catalog.write().await = None;
                    let (status, exported, _) = http(
                        address,
                        method,
                        &format!("{ROUTE}?kind=account"),
                        Some(token),
                        "",
                    );
                    let hydrated = fixture.0.catalog.read().await.is_some();
                    if status != 200 || hydrated {
                        failures.push(format!(
                            "{damaged}/{who}/{method}: {status}, hydrated={hydrated}, {exported}"
                        ));
                    } else if method == "GET" {
                        let text = exported["document"].as_str().unwrap();
                        assert!(!text.contains("Bob private note"));
                        assert!(!text.contains("password_hash"));
                        let archive = aede_core::account_backup::from_json(
                            &aede_core::json::parse(text).unwrap(),
                        )
                        .unwrap();
                        assert_eq!(archive.photo_count(), usize::from(who == "alice"));
                        assert!(text.contains(if who == "alice" {
                            "Current note"
                        } else {
                            "Auditor private note"
                        }));
                    } else {
                        assert!(exported.is_null());
                    }
                }
            }
            *fixture.0.catalog.write().await = None;
            let (status, preview, _) =
                http(address, "POST", ROUTE, Some(&alice), &input.to_string());
            let hydrated = fixture.0.catalog.read().await.is_some();
            if status != 200 || hydrated {
                failures.push(format!(
                    "{damaged}/preview: {status}, hydrated={hydrated}, {preview}"
                ));
            }
            assert_eq!(std::fs::read(&personal_path).unwrap(), user_before);
            for (who, token) in [("alice", &alice), ("auditor", &auditor)] {
                for method in ["GET", "HEAD"] {
                    *fixture.0.catalog.write().await = None;
                    let (status, inventory, _) = http(address, method, "/api/me/v1/physical-items", Some(token), "");
                    let hydrated = fixture.0.catalog.read().await.is_some();
                    if status != 200 || hydrated {
                        failures.push(format!("{damaged}/{who}/{method}/inventory: {status}, hydrated={hydrated}, {inventory}"));
                    } else if method == "GET" {
                        assert_eq!(inventory["total"], usize::from(who == "alice"));
                    } else {
                        assert!(inventory.is_null());
                    }
                    *fixture.0.catalog.write().await = None;
                    let route = format!("/api/me/v1/physical-photo?item={item}&id={}", photo.id);
                    let (status, picture, _) = http(address, method, &route, Some(token), "");
                    let expected = if who == "alice" { 200 } else { 404 };
                    let hydrated = fixture.0.catalog.read().await.is_some();
                    if status != expected || hydrated {
                        failures.push(format!("{damaged}/{who}/{method}/photo: {status}, hydrated={hydrated}, {picture}"));
                    } else if method == "HEAD" {
                        assert!(picture.is_null());
                    } else if who == "alice" {
                        assert_eq!(picture["extension"], "png");
                        assert!(picture["hex"].as_str().unwrap().starts_with("89504e47"));
                    }
                }
            }
            assert_eq!(std::fs::read(&personal_path).unwrap(), user_before);
            let mut apply = input;
            apply["apply"] = true.into();
            apply["revision"] = warm_preview["revision"].clone();
            apply["document_revision"] = warm_preview["document_revision"].clone();
            *fixture.0.catalog.write().await = None;
            let (status, applied, _) =
                http(address, "POST", ROUTE, Some(&alice), &apply.to_string());
            let hydrated = fixture.0.catalog.read().await.is_some();
            if status != 200 || hydrated {
                failures.push(format!(
                    "{damaged}/apply: {status}, hydrated={hydrated}, {applied}"
                ));
            }
            let restored = user::load(&personal_path).unwrap().unwrap();
            if status == 200 {
                assert_eq!(
                    restored.find(&alice_id, &target).unwrap().note.as_deref(),
                    Some("Archived note")
                );
                assert_eq!(applied["reconnect_required"], false);
            } else {
                assert_eq!(std::fs::read(&personal_path).unwrap(), user_before);
            }
            let before_edit = std::fs::read(&personal_path).unwrap();
            let edit = serde_json::json!({"action":"save","id":item,"expected":1,"item":{"title":"Edited private copy","format":"cd","status":"owned"}});
            *fixture.0.catalog.write().await = None;
            let (edit_status, edited, _) = http(address, "POST", "/api/me/v1/physical-items", Some(&alice), &edit.to_string());
            let hydrated = fixture.0.catalog.read().await.is_some();
            if edit_status != 200 || hydrated {
                failures.push(format!("{damaged}/inventory-save: {edit_status}, hydrated={hydrated}, {edited}"));
            }
            if edit_status == 200 {
                assert_eq!(edited["item"]["item"]["title"], "Edited private copy");
                assert_eq!(edited["item"]["photos"].as_array().unwrap().len(), 1);
            } else {
                assert_eq!(std::fs::read(&personal_path).unwrap(), before_edit);
            }
            let restored = user::load(&personal_path).unwrap().unwrap();
            for owner in [&bob_id, &auditor_id] {
                assert_eq!(
                    user::to_json(&aede_core::account_backup::for_owner(&restored, owner)),
                    user::to_json(&aede_core::account_backup::for_owner(&data, owner))
                );
            }
            assert_eq!(
                physical::assets::read(&fixture.0.data_dir, &alice_id, &item, &photo).unwrap(),
                png
            );
            assert_eq!(
                protected.each_ref().map(|path| std::fs::read(path).ok()),
                before
            );
            server.abort();
        }
        assert!(
            failures.is_empty(),
            "account-only transfers depended on unrelated catalogue state: {}",
            failures.join("; ")
        );
    });
}

fn account_import_document_with_older_note(fixture: &Fixture) -> String {
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let target = EntityRef::new(EntityKind::Release, "portable album");
    let path = user::user_path(&fixture.0.data_dir);
    let mut data = UserData::default();
    data.entry(&owner, &target, 1).note = Some("Archived note".into());
    user::save(&data, &path).unwrap();
    let document = aede_core::account_backup::to_json(
        &aede_core::account_backup::capture(&fixture.0.data_dir, &owner).unwrap(),
    )
    .to_string_compact();
    data.entry(&owner, &target, 2).note = Some("Current note".into());
    user::save(&data, &path).unwrap();
    document
}

#[test]
fn account_restore_rejects_repeated_fields_in_the_archive_document() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let document = account_import_document_with_older_note(&fixture);
    let duplicate = document.replacen("\"made_at\":", "\"made_at\":0,\"made_at\":", 1);
    assert_ne!(duplicate, document);
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let path = user::user_path(&fixture.0.data_dir);
    let before = std::fs::read(&path).unwrap();
    let input = |document| serde_json::json!({"kind":"account","document":document}).to_string();
    assert_eq!(
        http(address, "POST", ROUTE, Some(&alice), &input(document)).0,
        200
    );
    let (status, refusal, _) = http(address, "POST", ROUTE, Some(&alice), &input(duplicate));
    assert_eq!(status, 400, "{refusal}");
    assert_eq!(refusal["error"]["code"], "account_backup_refused");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    server.abort();
}

#[test]
fn m2_http_object_audit_account_upload_refuses_positional_arrays_before_writing() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let document = account_import_document_with_older_note(&fixture);
        let path = user::user_path(&fixture.0.data_dir);
        let before = std::fs::read(&path).unwrap();
        let credentials = std::fs::read(accounts::accounts_path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        let input = serde_json::json!({"kind":"account","document":document});
        let (valid, preview, _) = http(address, "POST", ROUTE, Some(&alice), &input.to_string());
        assert_eq!(valid, 200, "{preview}");
        let (preview_status, _, _) = http(address, "POST", ROUTE, Some(&alice),
            &serde_json::json!(["account",document,false,null,null,false]).to_string());
        let (apply_status, reply, _) = http(address, "POST", ROUTE, Some(&alice),
            &serde_json::json!(["account",document,true,preview["revision"],preview["document_revision"],false]).to_string());
        let unchanged = std::fs::read(&path).unwrap() == before;
        assert_eq!(std::fs::read(accounts::accounts_path(&fixture.0.data_dir)).unwrap(), credentials);
        let (_, preview, _) = http(address, "POST", ROUTE, Some(&alice), &input.to_string());
        let mut object = input;
        object["apply"] = true.into();
        object["revision"] = preview["revision"].clone();
        object["document_revision"] = preview["document_revision"].clone();
        let (valid, accepted, _) = http(address, "POST", ROUTE, Some(&alice), &object.to_string());
        server.abort();
        assert_eq!(valid, 200, "{accepted}");
        assert!(preview_status == 400 && apply_status == 400 && unchanged,
            "non-object account upload: preview={preview_status}, apply={apply_status}, unchanged={unchanged}, {reply}");
    });
}

#[test]
fn m2_http_query_audit_account_upload_refuses_query_before_preview_or_apply() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let document = account_import_document_with_older_note(&fixture);
        let path = user::user_path(&fixture.0.data_dir);
        let before = std::fs::read(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        let input = serde_json::json!({"kind":"account","document":document});
        let (valid, preview, _) = http(address, "POST", ROUTE, Some(&alice), &input.to_string());
        assert_eq!(valid, 200, "{preview}");
        let route = format!("{ROUTE}?ignored=1");
        let (preview_status, _, _) = http(address, "POST", &route, Some(&alice), &input.to_string());
        let mut object = input.clone();
        object["apply"] = true.into();
        object["revision"] = preview["revision"].clone();
        object["document_revision"] = preview["document_revision"].clone();
        let (apply_status, reply, _) = http(address, "POST", &route, Some(&alice), &object.to_string());
        let unchanged = std::fs::read(&path).unwrap() == before;
        let (malformed_status, malformed, _) = http(address, "POST", &route, Some(&alice), "not JSON");
        let (_, preview, _) = http(address, "POST", ROUTE, Some(&alice), &input.to_string());
        object["revision"] = preview["revision"].clone();
        object["document_revision"] = preview["document_revision"].clone();
        let (valid, accepted, _) = http(address, "POST", ROUTE, Some(&alice), &object.to_string());
        server.abort();
        assert_eq!(valid, 200, "{accepted}");
        assert!(preview_status == 400 && apply_status == 400 && unchanged,
            "query was ignored: preview={preview_status}, apply={apply_status}, unchanged={unchanged}, {reply}");
        assert_eq!(malformed_status, 400);
        assert_eq!(malformed["error"]["code"], "invalid_query", "query validation must precede body parsing");
    });
}

#[test]
fn large_account_imports_reserve_capacity_before_reading_or_parsing_the_body() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let slots = fixture.0.inspection_slots.clone();
        let permits = slots
            .clone()
            .try_acquire_many_owned(slots.available_permits() as u32)
            .unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        assert_eq!(
            http(address, "POST", ROUTE, Some(&alice), "not JSON").0,
            503
        );
        drop(permits);
        assert_eq!(
            http(address, "POST", ROUTE, Some(&alice), "not JSON").0,
            400
        );
        server.abort();
    });
}

#[test]
fn a_named_administrator_cannot_export_or_import_other_accounts_credentials_and_private_data() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let global = "/api/admin/v1/library-tools/documents";
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{global}?kind=backup"),
                Some(&admin),
                ""
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "POST",
                global,
                Some(&admin),
                r#"{"kind":"backup","document":"{}"}"#
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{ROUTE}?kind=account"),
                Some(&admin),
                ""
            )
            .0,
            200
        );
        server.abort();
    });
}

#[test]
fn ordinary_accounts_export_only_themselves_and_restore_without_touching_other_accounts_or_credentials()
 {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let alice_id = accounts.find("alice").unwrap().id.clone();
        let bob_id = accounts.find("bob").unwrap().id.clone();
        let mut data = UserData::default();
        let target = EntityRef::new(EntityKind::Release, "album");
        data.entry(&alice_id, &target, 1).note = Some("Alice private note".into());
        data.entry(&bob_id, &target, 1).note = Some("Bob private note".into());
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
        let credentials = std::fs::read(accounts::accounts_path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        assert_eq!(
            http(address, "GET", &format!("{ROUTE}?kind=account"), None, "").0,
            401
        );
        let (status, exported, _) = http(
            address,
            "GET",
            &format!("{ROUTE}?kind=account"),
            Some(&alice),
            "",
        );
        assert_eq!(status, 200, "{exported}");
        let text = exported["document"].as_str().unwrap();
        assert!(text.contains("Alice private note"));
        assert!(!text.contains("Bob private note") && !text.contains("password_hash"));
        let mut upload = serde_json::json!({"kind":"account", "document":text});
        assert_eq!(
            http(address, "POST", ROUTE, Some(&auditor), &upload.to_string()).0,
            403
        );
        let (status, preview, _) = http(address, "POST", ROUTE, Some(&alice), &upload.to_string());
        assert_eq!(status, 200, "{preview}");
        upload["apply"] = true.into();
        upload["revision"] = preview["revision"].clone();
        upload["document_revision"] = preview["document_revision"].clone();
        assert_eq!(
            http(address, "POST", ROUTE, Some(&bob), &upload.to_string()).0,
            409
        );
        // Unrelated Bob activity does not invalidate Alice's captured personal snapshot.
        data.entry(&bob_id, &target, 2).note = Some("Bob updated note".into());
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
        let (status, applied, _) = http(address, "POST", ROUTE, Some(&alice), &upload.to_string());
        assert_eq!(status, 200, "{applied}");
        assert_eq!(applied["reconnect_required"], false);
        let restored = user::load(&user::user_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(
            restored.find(&bob_id, &target).unwrap().note.as_deref(),
            Some("Bob updated note")
        );
        assert_eq!(
            std::fs::read(accounts::accounts_path(&fixture.0.data_dir)).unwrap(),
            credentials
        );
        server.abort();
    });
}

#[test]
fn transfer_preview_cannot_mix_two_personal_documents() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let document = account_import_document_with_older_note(&fixture);
        let path = user::user_path(&fixture.0.data_dir);
        let before = std::fs::read(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        let first = serde_json::json!({"kind":"account","document":document});
        let mut next = serde_json::json!({"kind":"account","document":format!("{document}\n")});
        let post = |input: &serde_json::Value| {
            http(address, "POST", ROUTE, Some(&alice), &input.to_string())
        };
        let (status, a, _) = post(&first);
        assert_eq!(status, 200, "{a}");
        let (status, b, _) = post(&next);
        assert_eq!(status, 200, "{b}");
        assert_ne!(a["document_revision"], b["document_revision"]);
        next["apply"] = true.into();
        next["revision"] = a["revision"].clone();
        next["document_revision"] = b["document_revision"].clone();
        assert_eq!(post(&next).0, 409);
        assert_eq!(std::fs::read(path).unwrap(), before);
        next["revision"] = b["revision"].clone();
        assert_eq!(post(&next).0, 200);
        server.abort();
    });
}
