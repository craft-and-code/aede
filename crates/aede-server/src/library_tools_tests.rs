use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
const ROOT: &str = "/api/admin/v1/library-tools";

#[test]
fn m2_collection_audit_rules_revision_tracks_the_shared_collection_id_namespace() {
    use aede_core::accounts;

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let mut administrators = fixture.accounts();
    administrators
        .create(
            "reviewer",
            crate::accounts_test_support::PASSWORD,
            accounts::Role::Administrator,
            1,
        )
        .unwrap();
    let reviewer_owner = administrators.find("reviewer").unwrap().id.clone();
    accounts::save(
        &administrators,
        &accounts::accounts_path(&fixture.0.data_dir),
    )
    .unwrap();
    let user_path = user::user_path(&fixture.0.data_dir);
    let stores = [
        user_path.clone(),
        sources::sources_path(&fixture.0.data_dir),
    ];
    user::save(&UserData::default(), &user_path).unwrap();
    // Keep source presence identical across both previews and applications.
    sources::save(&Sources::default(), &stores[1]).unwrap();
    let mut portable = UserData::default();
    portable
        .save_collection("portable", "Incoming selection", "loved", 1)
        .unwrap();
    let id = portable.collections[0].id.clone();
    let document =
        aede_core::portable_rules::to_json(&portable, &Sources::default()).to_string_compact();
    let input = value!({"kind":"rules","document":document});
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let first = login(address, "operator");
    let second = login(address, "reviewer");
    let (status, second_preview, _) = request(address, "documents", &second, input.clone());
    assert_eq!(status, 200, "{second_preview}");
    assert_eq!(second_preview["summary"]["collections"], 1);
    let (status, first_preview, _) = request(address, "documents", &first, input.clone());
    assert_eq!(status, 200, "{first_preview}");
    assert_eq!(first_preview["summary"]["collections"], 1);
    let mut apply = input.clone();
    apply["apply"] = value!(true);
    apply["revision"] = first_preview["revision"].clone();
    apply["document_revision"] = first_preview["document_revision"].clone();
    let (status, imported, _) = request(address, "documents", &first, apply);
    assert_eq!(status, 200, "{imported}");
    assert_eq!(imported["summary"]["collections"], 1);

    let before = stores.each_ref().map(|path| std::fs::read(path).unwrap());
    let mut apply = input.clone();
    apply["apply"] = value!(true);
    apply["revision"] = second_preview["revision"].clone();
    apply["document_revision"] = second_preview["document_revision"].clone();
    let (stale_status, stale, _) = request(address, "documents", &second, apply);
    let stale_preserved = stores.each_ref().map(|path| std::fs::read(path).unwrap()) == before;
    let (status, renewed, _) = request(address, "documents", &second, input.clone());
    assert_eq!(status, 200, "{renewed}");
    assert_eq!(renewed["summary"]["collections"], 0);
    assert_eq!(renewed["summary"]["kept"], 1);

    // Another owner's metadata change reserves no new identity and must not retire this preview.
    let (status, favourite, _) = http(
        address,
        "PATCH",
        &format!("/api/me/v1/collection?id={id}"),
        Some(&first),
        r#"{"favourite":true}"#,
    );
    assert_eq!(status, 200, "{favourite}");
    let (status, after_value_change, _) = request(address, "documents", &second, input.clone());
    assert_eq!(status, 200, "{after_value_change}");
    assert_eq!(after_value_change["revision"], renewed["revision"]);
    let mut apply = input.clone();
    apply["apply"] = value!(true);
    apply["revision"] = renewed["revision"].clone();
    apply["document_revision"] = renewed["document_revision"].clone();
    let (status, retained, _) = request(address, "documents", &second, apply);
    assert_eq!(status, 200, "{retained}");
    assert_eq!(retained["summary"]["collections"], 0);
    assert_eq!(retained["summary"]["kept"], 1);
    let personal = user::load(&user_path).unwrap().unwrap();
    assert!(
        personal
            .collection_by_id(user::LOCAL_USER, &id)
            .unwrap()
            .favourite
    );
    assert!(
        personal
            .collections
            .iter()
            .all(|row| row.owner != reviewer_owner)
    );
    // Releasing the identity must also retire a preview that approved keeping the conflict.
    let (status, deleted, _) = http(
        address,
        "DELETE",
        &format!("/api/me/v1/collection?id={id}"),
        Some(&first),
        "",
    );
    assert_eq!(status, 204, "{deleted}");
    let before_release = stores.each_ref().map(|path| std::fs::read(path).unwrap());
    let mut apply = input;
    apply["apply"] = value!(true);
    apply["revision"] = renewed["revision"].clone();
    apply["document_revision"] = renewed["document_revision"].clone();
    let (release_status, released, _) = request(address, "documents", &second, apply);
    let release_preserved =
        stores.each_ref().map(|path| std::fs::read(path).unwrap()) == before_release;
    server.abort();
    assert!(
        stale_status == 409 && stale_preserved && release_status == 409 && release_preserved,
        "reserved: status={stale_status}, unchanged={stale_preserved}, reply={stale}; released: status={release_status}, unchanged={release_preserved}, reply={released}"
    );
    assert_eq!(stale["error"]["code"], "library_tools_changed");
    assert_eq!(released["error"]["code"], "library_tools_changed");
}

#[test]
fn m2_collection_audit_rules_preview_and_apply_report_actual_collection_changes() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let user_path = user::user_path(&fixture.0.data_dir);
    let stores = [
        user_path.clone(),
        sources::sources_path(&fixture.0.data_dir),
    ];
    let mut held = user::load(&user_path).unwrap().unwrap_or_default();
    held.save_collection("other-owner", "Retained elsewhere", "loved", 1)
        .unwrap();
    let foreign = held.collections[0].clone();
    user::save(&held, &user_path).unwrap();
    let mut portable = UserData::default();
    portable
        .save_collection("portable", "Imported rule", "loved", 1)
        .unwrap();
    let id = portable.collections[0].id.clone();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let mut failures = Vec::new();
    for (phase, expression, updated_at, expected) in [
        ("new", "loved", 1, 1),
        ("newer", "played:>=0", 2, 1),
        ("repeat", "played:>=0", 2, 0),
    ] {
        portable.collections[0].expression = expression.into();
        portable.collections[0].updated_at = updated_at;
        let document =
            aede_core::portable_rules::to_json(&portable, &Sources::default()).to_string_compact();
        let mut input = value!({"kind":"rules","document":document});
        let before = stores.each_ref().map(|path| std::fs::read(path).ok());
        let (status, preview, _) = request(address, "documents", &admin, input.clone());
        assert_eq!(status, 200, "{phase}: {preview}");
        assert_eq!(preview["applied"], false);
        assert_eq!(
            stores.each_ref().map(|path| std::fs::read(path).ok()),
            before,
            "{phase}: preview wrote retained stores"
        );
        input["apply"] = value!(true);
        input["revision"] = preview["revision"].clone();
        input["document_revision"] = preview["document_revision"].clone();
        let (status, applied, _) = request(address, "documents", &admin, input);
        assert_eq!(status, 200, "{phase}: {applied}");
        assert_eq!(applied["applied"], true);
        let retained = user::load(&user_path).unwrap().unwrap();
        let own = retained.collection_by_id(user::LOCAL_USER, &id).unwrap();
        assert_eq!(own.expression, expression);
        assert_eq!(own.updated_at, updated_at);
        assert_eq!(retained.collections.len(), 2);
        assert_eq!(
            retained.collection_by_id("other-owner", &foreign.id),
            Some(&foreign)
        );
        if preview["summary"]["collections"].as_u64() != Some(expected)
            || applied["summary"]["collections"].as_u64() != Some(expected)
        {
            failures.push(format!(
                "{phase}: expected {expected} collection changes; preview={}, applied={}",
                preview["summary"], applied["summary"]
            ));
        }
        assert_eq!(
            applied["summary"]["kept"],
            if phase == "repeat" { 1 } else { 0 }
        );
        assert_eq!(applied["summary"]["source_changes"], 0);
    }
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m2_http_object_audit_source_and_rule_uploads_refuse_positional_arrays_before_writing() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for kind in ["sources", "rules"] {
            let fixture = Fixture::new();
            let evidence = standalone_document_sources();
            let document = if kind == "sources" { sources::to_json(&evidence) } else {
                aede_core::portable_rules::to_json(&UserData::default(), &evidence)
            }.to_string_compact();
            let paths = [store::catalog_path(&fixture.0.data_dir), user::user_path(&fixture.0.data_dir), sources::sources_path(&fixture.0.data_dir)];
            let before = paths.each_ref().map(|path| std::fs::read(path).ok());
            let (address, server) = start_server(fixture.0.clone()).await;
            let admin = login(address, "operator");
            let input = value!({"kind":kind,"document":document});
            let (status, preview, _) = request(address, "documents", &admin, input.clone());
            assert_eq!(status, 200, "{preview}");
            let route = format!("{ROOT}/documents");
            let (preview_status, _, _) = http(address, "POST", &route, Some(&admin),
                &value!([kind,document,false,null,null,false]).to_string());
            let (apply_status, applied, _) = http(address, "POST", &route, Some(&admin),
                &value!([kind,document,true,preview["revision"],preview["document_revision"],false]).to_string());
            let unchanged = paths.each_ref().map(|path| std::fs::read(path).ok()) == before;
            if preview_status != 400 || apply_status != 400 || !unchanged {
                failures.push(format!("{kind}: preview={preview_status}, apply={apply_status}, unchanged={unchanged}, {applied}"));
            }
            // A valid object remains admissible after refusing malformed envelopes.
            let (status, preview, _) = request(address, "documents", &admin, input.clone());
            assert_eq!(status, 200, "{preview}");
            let mut input = input;
            input["apply"] = value!(true);
            input["revision"] = preview["revision"].clone();
            input["document_revision"] = preview["document_revision"].clone();
            let (status, applied, _) = request(address, "documents", &admin, input);
            assert_eq!(status, 200, "{applied}");
            server.abort();
        }
        assert!(failures.is_empty(), "{}", failures.join("; "));
    });
}

fn standalone_document_sources() -> Sources {
    let mut held = Sources::default();
    held.set(sources::SourceRecord {
        key: "waiting artist".into(),
        source: "manual".into(),
        source_id: None,
        fetched_at: 42,
        confidence: sources::Confidence::Identified,
        facts: sources::Facts::Artist(sources::ArtistFacts {
            sort_name: Some("Portable artist".into()),
            ..Default::default()
        }),
    });
    held
}

#[test]
fn graph_exports_current_label_profiles_and_source_archives_keep_expired_ones() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let path = sources::sources_path(&fixture.0.data_dir);
        let mut held = standalone_document_sources();
        for (key, provider_id, fetched_at) in [
            ("expired label", "123", 1),
            ("current label", "124", aede_core::clock::now_seconds()),
        ] {
            held.set(sources::SourceRecord {
                key: key.into(),
                source: aede_core::discogs::SOURCE.into(),
                source_id: Some(provider_id.into()),
                fetched_at,
                confidence: sources::Confidence::Identified,
                facts: sources::Facts::Label(sources::LabelFacts::default()),
            });
        }
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let read = |kind| {
            let (status, reply, _) = http(
                address,
                "GET",
                &format!("{ROOT}/documents?kind={kind}"),
                Some(&admin),
                "",
            );
            assert_eq!(status, 200, "{reply}");
            json::parse(reply["document"].as_str().unwrap()).unwrap()
        };

        let graph = read("graph");
        let actual = sources::from_json(graph.get("sources").unwrap()).unwrap();
        let mut current = held.clone();
        current
            .records
            .retain(|record| record.key != "expired label");
        assert_eq!(actual, current);
        assert_eq!(sources::from_json(&read("sources")).unwrap(), held);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        server.abort();
    });
}

#[test]
fn m2_documents_audit_imported_sources_and_rules_export_without_a_catalogue_snapshot() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for storage in ["missing-json", "empty-sqlite", "cold-sqlite"] {
            for kind in ["sources", "rules"] {
                let fixture = Fixture::new();
                let data = &fixture.0.data_dir;
                let scanned_at = fixture.0.catalog.read().await.as_ref().unwrap().scanned_at;
                if storage != "cold-sqlite" {
                    std::fs::remove_file(store::catalog_path(data)).unwrap();
                }
                if storage.ends_with("sqlite") {
                    store::sqlite::migrate(data).unwrap();
                    *fixture.0.sqlite_scan.write().await =
                        (storage == "cold-sqlite").then_some(scanned_at);
                }
                *fixture.0.catalog.write().await = None;
                let selected = store::catalog_path(data);
                *fixture.0.loaded_stamp.write().await = crate::runtime::storage_stamp(&selected);
                let catalogue_before = std::fs::read(&selected).ok();
                let evidence = standalone_document_sources();
                let mut portable = UserData::default();
                portable
                    .save_collection(
                        "portable-owner",
                        "Imported selection",
                        "artist:=Portable",
                        1,
                    )
                    .unwrap();
                let document = if kind == "sources" {
                    sources::to_json(&evidence)
                } else {
                    aede_core::portable_rules::to_json(&portable, &evidence)
                }
                .to_string_compact();
                let (address, server) = start_server(fixture.0.clone()).await;
                let admin = login(address, "operator");
                let mut input = value!({"kind":kind,"document":document});
                let (status, preview, _) = request(address, "documents", &admin, input.clone());
                assert_eq!(status, 200, "{storage}/{kind}: {preview}");
                input["apply"] = value!(true);
                input["revision"] = preview["revision"].clone();
                input["document_revision"] = preview["document_revision"].clone();
                let (status, imported, _) = request(address, "documents", &admin, input);
                assert_eq!(status, 200, "{storage}/{kind}: {imported}");
                let (status, exported, _) = http(
                    address,
                    "GET",
                    &format!("{ROOT}/documents?kind={kind}"),
                    Some(&admin),
                    "",
                );
                let hydrated = fixture.0.catalog.read().await.is_some();
                if status != 200 || hydrated {
                    failures.push(format!(
                        "{storage}/{kind}: {status}, hydrated={hydrated}, {exported}"
                    ));
                } else {
                    let value = json::parse(exported["document"].as_str().unwrap()).unwrap();
                    if kind == "sources" {
                        assert_eq!(value, sources::to_json(&evidence));
                    } else {
                        let (personal, exported_sources) =
                            aede_core::portable_rules::parse(&value).unwrap();
                        assert_eq!(
                            sources::to_json(&exported_sources),
                            sources::to_json(&evidence)
                        );
                        assert_eq!(personal.collections.len(), 1);
                        assert_eq!(personal.collections[0].name, "Imported selection");
                        assert_eq!(personal.collections[0].owner, user::LOCAL_USER);
                    }
                }
                assert_eq!(std::fs::read(&selected).ok(), catalogue_before);
                server.abort();
            }
        }
        assert!(
            failures.is_empty(),
            "standalone document round trips depended on a catalogue: {}",
            failures.join("; ")
        );
    });
}

#[test]
fn m2_documents_audit_exports_read_only_the_stores_required_by_the_selected_kind() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for sqlite in [false, true] {
            for damaged in ["catalog", "conclusions", "user", "sources"] {
                let fixture = Fixture::new();
                let data = &fixture.0.data_dir;
                let scanned_at = fixture.0.catalog.read().await.as_ref().unwrap().scanned_at;
                let evidence = standalone_document_sources();
                sources::save(&evidence, &sources::sources_path(data)).unwrap();
                let mut personal = UserData::default();
                personal.save_collection(user::LOCAL_USER, "Own rules", "artist:=Portable", 1).unwrap();
                personal.save_collection("alice", "Other owner's rules", "artist:=Other", 1).unwrap();
                user::save(&personal, &user::user_path(data)).unwrap();
                if sqlite {
                    store::sqlite::migrate(data).unwrap();
                    *fixture.0.catalog.write().await = None;
                    *fixture.0.sqlite_scan.write().await = Some(scanned_at);
                }
                let selected = store::catalog_path(data);
                *fixture.0.loaded_stamp.write().await = crate::runtime::storage_stamp(&selected);
                let corrupt = match damaged {
                    "catalog" => selected,
                    "conclusions" => aede_core::conclusions::conclusions_path(data),
                    "user" => user::user_path(data),
                    "sources" => sources::sources_path(data),
                    _ => unreachable!(),
                };
                std::fs::write(&corrupt, b"unreadable retained store").unwrap();
                let (address, server) = start_server(fixture.0.clone()).await;
                let admin = login(address, "operator");
                for kind in ["sources", "rules", "catalog", "albums", "tracks", "source_template", "graph"] {
                    if sqlite {
                        *fixture.0.catalog.write().await = None;
                    }
                    let expected = match kind {
                        "sources" => if damaged == "sources" { 500 } else { 200 },
                        "rules" => if matches!(damaged, "user" | "sources") { 500 } else { 200 },
                        "graph" => 500,
                        "catalog" | "source_template" => if damaged == "catalog" { 500 } else { 200 },
                        _ => if matches!(damaged, "catalog" | "conclusions") { 500 } else { 200 },
                    };
                    let (status, reply, _) = http(address, "GET", &format!("{ROOT}/documents?kind={kind}"), Some(&admin), "");
                    let hydrated = sqlite && fixture.0.catalog.read().await.is_some();
                    if status != expected || hydrated {
                        failures.push(format!("sqlite={sqlite} damaged={damaged} kind={kind}: {status} expected={expected}, hydrated={hydrated}, {reply}"));
                    }
                    if status != 200 {
                        assert!(reply.get("document").is_none());
                    } else if kind == "sources" {
                        assert_eq!(json::parse(reply["document"].as_str().unwrap()).unwrap(), sources::to_json(&evidence));
                    } else if kind == "rules" {
                        let value = json::parse(reply["document"].as_str().unwrap()).unwrap();
                        let (rules, _) = aede_core::portable_rules::parse(&value).unwrap();
                        assert_eq!(rules.collections.len(), 1);
                        assert_eq!(rules.collections[0].owner, user::LOCAL_USER);
                        assert_eq!(rules.collections[0].name, "Own rules");
                    } else if kind == "source_template" {
                        let value = json::parse(reply["document"].as_str().unwrap()).unwrap();
                        let template = sources::from_json(&value).unwrap();
                        assert!(template.records.iter().any(|row| matches!(row.facts, sources::Facts::Artist(_))));
                        assert!(template.records.iter().any(|row| matches!(row.facts, sources::Facts::Release(_))));
                    }
                    assert_eq!(std::fs::read(&corrupt).unwrap(), b"unreadable retained store");
                }
                server.abort();
            }
        }
        assert!(failures.is_empty(), "document exports coupled independent stores or hydrated the shared graph: {}", failures.join("; "));
    });
}

#[test]
fn document_downloads_share_the_store_lock_with_readers_but_refuse_a_writer() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let state = &fixture.0;
        let (address, server) = start_server(state.clone()).await;
        let admin = login(address, "operator");
        for (kind, token) in [("sources", admin.as_str()), ("backup", ADMIN_TOKEN)] {
            let route = format!("{ROOT}/documents?kind={kind}");
            let read = StoreLock::try_read(&state.data_dir).unwrap();
            for method in ["GET", "HEAD"] {
                let (status, reply, _) = http(address, method, &route, Some(token), "");
                assert_eq!(status, 200, "{method} {kind}: {reply}");
            }
            drop(read);
            let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
            let (status, reply, _) = http(address, "GET", &route, Some(token), "");
            assert_eq!(status, 409, "{kind}: {reply}");
            assert_eq!(reply["error"]["code"], "store_busy");
        }
        server.abort();
    });
}

fn independent_backup_document(kind: &str, part: json::Json) -> String {
    let mut document = json::Json::obj();
    document.set(
        "format_version",
        aede_core::backup::BACKUP_FORMAT_VERSION.into(),
    );
    document.set("made_at", 42u32.into());
    document.set("made_by", "test".into());
    for name in [
        "catalog",
        "conclusions",
        "user",
        "sources",
        "accounts",
        "parental",
        "integrity",
        "physical_photos",
    ] {
        document.set(name, json::Json::Null);
    }
    document.set(kind, part);
    document.to_string_compact()
}

#[test]
fn m2_recovery_audit_independent_backup_parts_restore_without_reading_a_damaged_catalogue() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for sqlite in [false, true] {
            for kind in ["sources", "conclusions"] {
                let fixture = Fixture::new();
                let data = &fixture.0.data_dir;
                let retained = fixture.0.catalog.read().await.as_ref().unwrap().clone();
                if sqlite {
                    store::sqlite::migrate(data).unwrap();
                    *fixture.0.sqlite_scan.write().await = Some(retained.scanned_at);
                }
                let catalog_path = store::catalog_path(data);
                *fixture.0.loaded_stamp.write().await =
                    crate::runtime::storage_stamp(&catalog_path);
                let stamp_before = *fixture.0.loaded_stamp.read().await;
                let scan_before = *fixture.0.sqlite_scan.read().await;
                let accounts_before =
                    std::fs::read(aede_core::accounts::accounts_path(data)).unwrap();
                let mut evidence = Sources::default();
                evidence.set(sources::SourceRecord {
                    key: retained.artists[0].key.clone(),
                    source: "manual".into(),
                    source_id: None,
                    fetched_at: 42,
                    confidence: sources::Confidence::Identified,
                    facts: sources::Facts::Artist(sources::ArtistFacts {
                        sort_name: Some("Restored artist evidence".into()),
                        ..Default::default()
                    }),
                });
                let restored_conclusions = aede_core::conclusions::Conclusions::default();
                let document = independent_backup_document(
                    kind,
                    if kind == "sources" {
                        sources::to_json(&evidence)
                    } else {
                        aede_core::conclusions::to_json(&restored_conclusions)
                    },
                );
                let (address, server) = start_server(fixture.0.clone()).await;
                // The process retains its last readable snapshot when the disk is damaged.
                let damaged = b"unreadable selected catalogue";
                std::fs::write(&catalog_path, damaged).unwrap();
                let mut input = value!({"kind":"backup","document":document});
                let (status, preview, _) =
                    request(address, "documents", ADMIN_TOKEN, input.clone());
                assert_eq!(status, 200, "sqlite={sqlite}: {preview}");
                assert_eq!(preview["summary"]["catalog"], "preserve");
                assert_eq!(preview["summary"][kind], "replace");
                input["apply"] = value!(true);
                input["revision"] = preview["revision"].clone();
                input["document_revision"] = preview["document_revision"].clone();
                let mut events = fixture.0.events.subscribe();
                let (status, reply, _) = request(address, "documents", ADMIN_TOKEN, input);
                server.abort();

                assert_eq!(std::fs::read(&catalog_path).unwrap(), damaged);
                if kind == "sources" {
                    assert_eq!(
                        sources::to_json(
                            &sources::load_all(&sources::sources_path(data))
                                .unwrap()
                                .unwrap()
                        ),
                        sources::to_json(&evidence)
                    );
                } else {
                    assert_eq!(
                        aede_core::conclusions::to_json(
                            &aede_core::conclusions::load(
                                &aede_core::conclusions::conclusions_path(data)
                            )
                            .unwrap()
                            .unwrap()
                        ),
                        aede_core::conclusions::to_json(&restored_conclusions)
                    );
                    assert!(
                        sources::load_all(&sources::sources_path(data))
                            .unwrap()
                            .is_none()
                    );
                }
                assert_eq!(
                    store::to_json(fixture.0.catalog.read().await.as_ref().unwrap()),
                    store::to_json(&retained)
                );
                assert_eq!(
                    std::fs::read(aede_core::accounts::accounts_path(data)).unwrap(),
                    accounts_before
                );
                assert_eq!(*fixture.0.loaded_stamp.read().await, stamp_before);
                assert_eq!(*fixture.0.sqlite_scan.read().await, scan_before);
                if status != 200 {
                    failures.push(format!("{kind} sqlite={sqlite}: {status}, {reply}"));
                } else if kind == "sources" {
                    assert_eq!(reply["summary"]["catalog_reload"], "not_needed");
                    assert!(events.try_recv().is_err());
                } else {
                    assert_eq!(reply["summary"]["catalog_reload"], "unavailable");
                    assert!(matches!(
                        events.try_recv(),
                        Ok(CatalogEvent::Error {
                            operation: "catalog_reload",
                            code: "catalog_reload_failed",
                            ..
                        })
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "independent source recovery was reported as failed: {}",
            failures.join("; ")
        );
    });
}

#[test]
fn m2_recovery_audit_catalogue_backup_preserves_unreadable_independent_conclusions() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for sqlite in [false, true] {
            let fixture = Fixture::new();
            let data = &fixture.0.data_dir;
            let mut incoming = fixture.0.catalog.read().await.as_ref().unwrap().clone();
            let retained = incoming.clone();
            if sqlite {
                store::sqlite::migrate(data).unwrap();
                *fixture.0.sqlite_scan.write().await = Some(incoming.scanned_at);
            }
            let selected = store::catalog_path(data);
            *fixture.0.loaded_stamp.write().await = crate::runtime::storage_stamp(&selected);
            let stamp_before = *fixture.0.loaded_stamp.read().await;
            let scan_before = *fixture.0.sqlite_scan.read().await;
            incoming.scanned_at += 1;
            incoming.releases[0].title = "Restored catalogue edition".into();
            let document = independent_backup_document("catalog", store::to_json(&incoming));
            // Full catalogue reads reconstruct local relations from the incoming graph.
            aede_core::model::rebuild_relations(&mut incoming);
            let (address, server) = start_server(fixture.0.clone()).await;
            let conclusions = aede_core::conclusions::conclusions_path(data);
            let damaged = b"unreadable independent conclusions";
            std::fs::write(&conclusions, damaged).unwrap();
            let mut input = value!({"kind":"backup","document":document});
            let (status, preview, _) = request(address, "documents", ADMIN_TOKEN, input.clone());
            assert_eq!(status, 200, "sqlite={sqlite}: {preview}");
            assert_eq!(preview["summary"]["catalog"], "replace");
            assert_eq!(preview["summary"]["conclusions"], "preserve");
            input["apply"] = value!(true);
            input["revision"] = preview["revision"].clone();
            input["document_revision"] = preview["document_revision"].clone();
            let mut events = fixture.0.events.subscribe();
            let (status, reply, _) = request(address, "documents", ADMIN_TOKEN, input);

            assert_eq!(std::fs::read(&conclusions).unwrap(), damaged);
            assert_eq!(
                store::to_json(&store::load_catalog_only(&selected).unwrap().unwrap()),
                store::to_json(&incoming)
            );
            if status != 200 {
                failures.push(format!("sqlite={sqlite}: {status}, {reply}"));
                server.abort();
                continue;
            }
            assert_eq!(reply["summary"]["catalog_reload"], "unavailable");
            assert_eq!(
                store::to_json(fixture.0.catalog.read().await.as_ref().unwrap()),
                store::to_json(&retained)
            );
            assert_eq!(*fixture.0.loaded_stamp.read().await, stamp_before);
            assert_eq!(*fixture.0.sqlite_scan.read().await, scan_before);
            assert!(matches!(
                events.try_recv(),
                Ok(CatalogEvent::Error {
                    operation: "catalog_reload",
                    code: "catalog_reload_failed",
                    ..
                })
            ));

            // Repairing the remaining part makes the stored catalogue loadable
            // without retaining conclusions from the preceding publication.
            let document = independent_backup_document(
                "conclusions",
                aede_core::conclusions::to_json(&aede_core::conclusions::Conclusions::default()),
            );
            let mut input = value!({"kind":"backup","document":document});
            let (status, preview, _) = request(address, "documents", ADMIN_TOKEN, input.clone());
            assert_eq!(status, 200, "sqlite={sqlite}: {preview}");
            input["apply"] = value!(true);
            input["revision"] = preview["revision"].clone();
            input["document_revision"] = preview["document_revision"].clone();
            let (status, reply, _) = request(address, "documents", ADMIN_TOKEN, input);
            server.abort();
            assert_eq!(status, 200, "sqlite={sqlite}: {reply}");
            assert_eq!(reply["summary"]["catalog_reload"], "reloaded");
            assert_eq!(
                store::to_json(fixture.0.catalog.read().await.as_ref().unwrap()),
                store::to_json(&incoming)
            );
            assert_eq!(
                *fixture.0.loaded_stamp.read().await,
                crate::runtime::storage_stamp(&selected)
            );
            assert_eq!(
                *fixture.0.sqlite_scan.read().await,
                sqlite.then_some(incoming.scanned_at)
            );
            assert!(
                matches!(events.try_recv(), Ok(CatalogEvent::CatalogChanged { scanned_at })
                if scanned_at == Some(incoming.scanned_at))
            );
        }
        assert!(
            failures.is_empty(),
            "catalogue recovery was coupled to preserved conclusions: {}",
            failures.join("; ")
        );
    });
}

#[test]
fn large_library_document_imports_reserve_capacity_before_reading_the_body() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let slots = fixture.0.inspection_slots.clone();
        let permits = slots
            .clone()
            .try_acquire_many_owned(slots.available_permits() as u32)
            .unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let route = format!("{ROOT}/documents");
        let refused = http(address, "POST", &route, Some(&admin), "not JSON").0;
        drop(permits);
        let invalid = http(address, "POST", &route, Some(&admin), "not JSON").0;
        server.abort();
        assert_eq!(
            refused, 429,
            "a saturated server must refuse before parsing a large upload"
        );
        assert_eq!(
            invalid, 400,
            "refusing an upload must not retain its admission"
        );
    });
}

#[test]
fn document_imports_refuse_administrator_preservation_outside_backup_restore() {
    let fixture = Fixture::new();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let accounts_before =
        std::fs::read(aede_core::accounts::accounts_path(&fixture.0.data_dir)).unwrap();
    let documents = [
        (
            "sources",
            sources::to_json(&Sources::default()).to_string_compact(),
        ),
        (
            "rules",
            aede_core::portable_rules::to_json(&UserData::default(), &Sources::default())
                .to_string_compact(),
        ),
    ];
    let mut failures = Vec::new();
    for (kind, document) in documents {
        for token in [admin.as_str(), ADMIN_TOKEN] {
            let mut input = value!({"kind":kind,"document":document,"preserve_local_admin":false});
            let (status, preview, _) = request(address, "documents", token, input.clone());
            assert_eq!(status, 200, "{preview}");
            input["preserve_local_admin"] = value!(true);
            let (status, refusal, _) = request(address, "documents", token, input);
            if status != 400 || refusal["error"]["code"] != "library_tools_refused" {
                failures.push(format!("{kind}: {status}, {refusal}"));
            }
        }
    }
    assert_eq!(
        std::fs::read(aede_core::accounts::accounts_path(&fixture.0.data_dir)).unwrap(),
        accounts_before
    );
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn backup_restore_preserves_the_personalized_original_administrators_credentials() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let old = login(address, "operator");
        let document = http(
            address,
            "GET",
            &format!("{ROOT}/documents?kind=backup"),
            Some(ADMIN_TOKEN),
            "",
        )
        .1["document"]
            .clone();
        let secret = "a personalized administrator passphrase";
        assert_eq!(
            http(
                address,
                "PATCH",
                "/api/admin/v1/accounts/operator",
                Some(&old),
                &value!({"username":"personal-admin","password":secret}).to_string()
            )
            .0,
            200
        );
        let reply = http(
            address,
            "POST",
            "/api/auth/v1/session",
            None,
            &value!({"username":"personal-admin","password":secret}).to_string(),
        )
        .1;
        let token = reply["token"].as_str().unwrap();
        let mut input = value!({"kind":"backup","document":document,"preserve_local_admin":true});
        let (status, preview, _) = request(address, "documents", token, input.clone());
        assert_eq!(status, 200, "{preview}");
        input["apply"] = value!(true);
        input["revision"] = preview["revision"].clone();
        input["document_revision"] = preview["document_revision"].clone();
        let (status, reply, _) = request(address, "documents", token, input);
        assert_eq!(status, 200, "{reply}");
        let accounts = fixture.accounts();
        assert_eq!(
            accounts.authenticate("personal-admin", secret).unwrap().id,
            "local"
        );
        assert!(accounts.find("operator").is_none());
        server.abort();
    });
}
fn request(address: SocketAddr, path: &str, token: &str, body: Value) -> (u16, Value, String) {
    // Full installation restore belongs to the operator, never a named account session.
    let token = if path == "documents" && body["kind"] == "backup" {
        ADMIN_TOKEN
    } else {
        token
    };
    http(
        address,
        "POST",
        &format!("{ROOT}/{path}"),
        Some(token),
        &body.to_string(),
    )
}
#[test]
fn credit_and_artist_filing_lists_share_the_store_lock_with_other_readers() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let recording = {
        let held = fixture.0.catalog.try_read().unwrap();
        let catalog = held.as_ref().unwrap();
        EntityRef::of(catalog, EntityKind::Recording, catalog.recordings[0].id)
            .unwrap()
            .to_token()
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    for route in [
        format!("{ROOT}/credits?ref={}", encoded(&recording)),
        format!("{ROOT}/artist-merges"),
    ] {
        let reader = StoreLock::try_read(&fixture.0.data_dir).unwrap();
        let (status, page, _) = http(address, "GET", &route, Some(&admin), "");
        assert_eq!(status, 200, "{route}: {page}");
        assert!(page["revision"].as_str().is_some());
        drop(reader);

        let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
        let (status, body, _) = http(address, "GET", &route, Some(&admin), "");
        assert_eq!(status, 409, "{route}: {body}");
        assert_eq!(body["error"]["code"], "store_busy");
    }
    server.abort();
}

#[test]
fn credit_lists_distinguish_missing_and_ambiguous_scopes_from_known_empty_scopes() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let duplicated = "beefcafe-1234-4567-89ab-0123456789ab";
    let (recording, edition) = {
        let mut held = fixture.0.catalog.try_write().unwrap();
        let catalog = held.as_mut().unwrap();
        catalog.recordings[0].mbid = Some(duplicated.into());
        let mut file = catalog.files[0].clone();
        file.id = 1;
        file.path = "/music/album/02.flac".into();
        catalog.files.push(file);
        let mut track = catalog.tracks[0].clone();
        track.id = 1;
        track.file_id = 1;
        track.recording_id = 1;
        catalog.tracks.push(track);
        catalog.releases[0].track_ids.push(1);
        let mut other = catalog.recordings[0].clone();
        other.id = 1;
        other.mbid = Some(duplicated.to_ascii_uppercase());
        other.track_ids = vec![1];
        catalog.recordings.push(other);
        catalog.works[0].recording_ids.push(1);
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        (
            EntityRef::of(catalog, EntityKind::Recording, 0)
                .unwrap()
                .to_token(),
            EntityRef::of(catalog, EntityKind::Release, 0)
                .unwrap()
                .to_token(),
        )
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let read = |reference: &str| {
        let route = format!("{ROOT}/credits?ref={}", encoded(reference));
        http(address, "GET", &route, Some(&admin), "")
    };
    for reference in [&recording, &edition] {
        let (status, page, _) = read(reference);
        assert_eq!(status, 200, "{reference}: {page}");
        assert_eq!(page["total"], 0);
    }
    for reference in ["recording:local:/music/missing.flac", "release:unknown"] {
        let (status, reply, _) = read(reference);
        assert_eq!(status, 404, "{reference}: {reply}");
        assert_eq!(reply["error"]["code"], "credit_scope_not_found");
    }
    let (status, reply, _) = read(&format!("recording:{duplicated}"));
    assert_eq!(status, 409, "{reply}");
    assert_eq!(reply["error"]["code"], "ambiguous_entity");
    server.abort();
}

#[test]
fn credits_share_scope_exclusion_and_revision_guards_without_changing_tags() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (scope, alias) = {
            let mut held = fixture.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.recordings[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            let track = catalog.track(catalog.recordings[0].track_ids[0]).unwrap();
            let file = catalog.file(track.file_id).unwrap();
            let alias = EntityRef::new(EntityKind::Recording, format!("local:{}", track.source_key(&file.path))).to_token();
            (EntityRef::of(catalog, EntityKind::Recording, 0).unwrap().to_token(), alias)
        };
        let before = std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let url = format!("{ROOT}/credits?ref={}", encoded(&scope));
        assert_eq!(http(address,"GET",&url,Some(&user),"").0,403);
        let page = http(address,"GET",&url,Some(&admin),"").1;
        let add = value!({"action":"add","reference":scope,"artist":"Example Musician","role":"instrument","instrument":"Guitar","revision":page["revision"]});
        let (status,saved,_) = request(address,"credits",&admin,add.clone());
        assert_eq!(status,200,"{saved}");
        assert_eq!(request(address,"credits",&admin,add).0,409);
        let alias_page = http(address,"GET",&format!("{ROOT}/credits?ref={}",encoded(&alias)),Some(&admin),"").1;
        assert!(alias_page["items"].as_array().unwrap().iter().any(|r|r["id"]==saved["id"]));
        let after = http(address,"GET",&url,Some(&admin),"").1;
        let edit = value!({"action":"exclude","id":saved["id"],"excluded":true,"revision":after["revision"]});
        assert_eq!(request(address,"credits",&admin,edit).0,200);
        let after = http(address,"GET",&url,Some(&admin),"").1;
        assert!(after["items"].as_array().unwrap().iter().any(|r|r["id"]==saved["id"]&&r["excluded"]==true));
        assert_eq!(request(address,"credits",&admin,value!({"action":"exclude","id":saved["id"],"excluded":false,"revision":after["revision"]})).0,200);
        let after = http(address,"GET",&url,Some(&admin),"").1;
        assert!(after["items"].as_array().unwrap().iter().any(|r| r["id"] == saved["id"] && r["removable"] == true));
        let invalid = value!({"action":"add","reference":scope,"artist":"Other Musician","artist_mbid":"not-an-id","role":"producer","revision":after["revision"]});
        let (status, failure, _) = request(address,"credits",&admin,invalid);
        assert_eq!(status,400);
        assert_eq!(failure["error"]["code"],"credit_artist_mbid_invalid");
        let remove = value!({"action":"remove","id":saved["id"],"revision":after["revision"]});
        assert_eq!(request(address,"credits",&admin,remove.clone()).0,200);
        assert_eq!(request(address,"credits",&admin,remove).0,409);
        let after = http(address,"GET",&url,Some(&admin),"").1;
        assert!(!after["items"].as_array().unwrap().iter().any(|r| r["id"] == saved["id"]));
        let (status, _, _) = request(address,"credits",&admin,value!({"action":"add","reference":scope,"artist":"Other Musician","artist_mbid":"https://musicbrainz.org/artist/92bb085a-2924-4479-b627-181a1835d2f5","role":"producer","revision":after["revision"]}));
        assert_eq!(status,200);
        assert_eq!(std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap(),before);
        server.abort();
    });
}

#[test]
fn credit_lists_use_the_same_edition_selector_and_find_source_only_work_uuid_variants() {
    use aede_core::sources::{Confidence, Facts, SourceRecord, TrackFacts, WorkLink};

    let edition = "abcdabcd-cdef-4abc-8def-abcdefabcdef";
    let work = "bcdebcde-cdef-4abc-8def-abcdefabcdef";
    let recording = "cdefcdef-cdef-4abc-8def-abcdefabcdef";
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let expected = {
            let mut catalog = fixture.0.catalog.write().await;
            let catalog = catalog.as_mut().unwrap();
            catalog.releases[0].mbid = Some(edition.into());
            catalog.recordings[0].mbid = Some(recording.into());
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            let track = EntityRef::of(catalog, EntityKind::Track, 0).unwrap();
            let mut held = Sources::default();
            held.set(SourceRecord {
                key: track.key,
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(recording.into()),
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Track(TrackFacts {
                    recording: Some(recording.into()),
                    works: vec![WorkLink {
                        mbid: work.into(),
                        title: "A sourced-only composition".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            });
            let expected = [
                ("release", edition, "Producer", "producer"),
                ("work", work, "Composer", "composer"),
            ]
            .map(|(kind, id, artist, role)| {
                let saved = aede_core::credit_edit::add(
                    catalog,
                    &mut held,
                    &format!("{kind}:{id}"),
                    artist,
                    "",
                    role,
                    None,
                )
                .unwrap();
                (kind, id, saved)
            });
            sources::save(&held, &sources::sources_path(&fixture.0.data_dir)).unwrap();
            expected
        };
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        for (kind, id, saved) in expected {
            for spelling in [id.to_owned(), id.to_ascii_uppercase()] {
                let reference = format!("{kind}:{spelling}");
                let url = format!("{ROOT}/credits?ref={}", encoded(&reference));
                let (status, page, _) = http(address, "GET", &url, Some(&admin), "");
                assert_eq!(status, 200, "{page}");
                assert_eq!(page["total"], 1, "{reference}: {page}");
                assert_eq!(page["items"][0]["id"], saved);
            }
        }
        server.abort();
    });
}

#[test]
fn artist_filing_rules_are_shared_installation_choices_and_take_effect_only_after_scan() {
    test_runtime().block_on(async{
    let fixture=Fixture::new();let(address,server)=start_server(fixture.0.clone()).await;let admin=login(address,"operator");
    let url=format!("{ROOT}/artist-merges");let page=http(address,"GET",&url,Some(&admin),"").1;
    let(status,result,_)=request(address,"artist-merges",&admin,value!({"action":"set","spelling":"Example spelling","filed_as":"AC/DC","revision":page["revision"]}));assert_eq!(status,200,"{result}");assert_eq!(result["scan_required"],true);
    let held=user::load(&user::user_path(&fixture.0.data_dir)).unwrap().unwrap();assert!(held.same_artist.iter().any(|r|r.owner==user::LOCAL_USER&&r.spelling=="example spelling"));
    let page=http(address,"GET",&url,Some(&admin),"").1;assert_eq!(request(address,"artist-merges",&admin,value!({"action":"remove","spelling":"Example spelling","revision":page["revision"]})).0,200);server.abort();
});
}
#[test]
fn documents_require_admin_and_preview_consent_before_merging_sources() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let path = format!("{ROOT}/documents?kind=backup");
        assert_eq!(http(address, "GET", &path, Some(&user), "").0, 403);
        for kind in [
            "backup",
            "catalog",
            "graph",
            "albums",
            "tracks",
            "sources",
            "rules",
            "source_template",
        ] {
            let (status, reply, _) = http(
                address,
                "GET",
                &format!("{ROOT}/documents?kind={kind}"),
                Some(if kind == "backup" {
                    ADMIN_TOKEN
                } else {
                    &admin
                }),
                "",
            );
            assert_eq!(status, 200, "{kind}: {reply}");
            assert!(reply["document"].is_string());
        }
        let template = http(
            address,
            "GET",
            &format!("{ROOT}/documents?kind=source_template"),
            Some(&admin),
            "",
        )
        .1["document"]
            .as_str()
            .unwrap()
            .to_owned();
        let input = value!({"kind":"sources","document":template});
        let (status, preview, _) = request(address, "documents", &admin, input.clone());
        assert_eq!(status, 200, "{preview}");
        assert_eq!(preview["applied"], false);
        assert!(
            sources::load_all(&sources::sources_path(&fixture.0.data_dir))
                .unwrap()
                .is_none()
        );
        let mut apply = input.clone();
        apply["apply"] = value!(true);
        assert_eq!(request(address, "documents", &admin, apply.clone()).0, 409);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        let (status, applied, _) = request(address, "documents", &admin, apply);
        assert_eq!(status, 200, "{applied}");
        assert_eq!(applied["summary"]["added"], 0);
        assert_eq!(applied["summary"]["updated"], 0);
        assert_eq!(applied["summary"]["decisions"], 0);
        let source_path = sources::sources_path(&fixture.0.data_dir);
        assert!(!source_path.exists());

        let evidence = standalone_document_sources();
        let document = sources::to_json(&evidence).to_string_compact();
        let mut apply = value!({"kind":"sources","document":document});
        let (status, preview, _) = request(address, "documents", &admin, apply.clone());
        assert_eq!(status, 200, "{preview}");
        apply["apply"] = value!(true);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        let (status, applied, _) = request(address, "documents", &admin, apply.clone());
        assert_eq!(status, 200, "{applied}");
        assert_eq!(applied["summary"]["added"], 1);
        assert_eq!(
            sources::load_all(&source_path).unwrap().unwrap().records,
            evidence.records
        );
        assert_eq!(request(address, "documents", &admin, apply).0, 409);
        server.abort();
    });
}
#[test]
fn backup_restore_refuses_active_playback_and_revokes_restored_sessions() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let document = http(
            address,
            "GET",
            &format!("{ROOT}/documents?kind=backup"),
            Some(ADMIN_TOKEN),
            "",
        )
        .1["document"]
            .as_str()
            .unwrap()
            .to_owned();
        std::fs::write(
            user::user_path(&fixture.0.data_dir),
            b"damaged personal store",
        )
        .unwrap();
        let input = value!({"kind":"backup","document":document});
        let (status, preview, _) = request(address, "documents", &admin, input.clone());
        assert_eq!(status, 200, "{preview}");
        let mut apply = input;
        apply["apply"] = value!(true);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        let playing = fixture.0.playback_slots.try_acquire().unwrap();
        assert_eq!(request(address, "documents", &admin, apply.clone()).0, 409);
        drop(playing);
        let (status, reply, _) = request(address, "documents", &admin, apply);
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["reconnect_required"], true);
        assert_eq!(
            http(address, "GET", "/api/auth/v1/session", Some(&admin), "").0,
            401
        );
        server.abort();
    });
}

#[test]
fn source_previews_ignore_listening_changes_but_full_restore_previews_protect_all_stores() {
    test_runtime().block_on(async {
        let fixture=Fixture::new();
        let(address,server)=start_server(fixture.0.clone()).await;
        let admin=login(address,"operator");
        let exported=http(address,"GET",&format!("{ROOT}/documents?kind=backup"),Some(ADMIN_TOKEN),"").1;
        let backup=value!({"kind":"backup","document":exported["document"]});
        let prior=request(address,"documents",&admin,backup.clone()).1;
        let source=value!({"kind":"sources","document":sources::to_json(&Sources::default()).to_string_compact()});
        let preview=request(address,"documents",&admin,source.clone()).1;
        let c=fixture.0.catalog.read().await;let target=EntityRef::of(c.as_ref().unwrap(),EntityKind::Release,0).unwrap();drop(c);
        let mut personal=UserData::default();personal.entry(user::LOCAL_USER,&target,1).note=Some("A new private note".into());
        user::save(&personal,&user::user_path(&fixture.0.data_dir)).unwrap();
        let mut apply=source;apply["apply"]=value!(true);apply["revision"]=preview["revision"].clone();apply["document_revision"]=preview["document_revision"].clone();
        assert_eq!(request(address,"documents",&admin,apply).0,200);
        let mut apply=backup;apply["apply"]=value!(true);apply["revision"]=prior["revision"].clone();apply["document_revision"]=prior["document_revision"].clone();
        assert_eq!(request(address,"documents",&admin,apply).0,409);
        server.abort();
    });
}

#[test]
fn maintenance_excludes_jobs_and_releases_admission_on_scope_exit() {
    let registry = Arc::new(crate::jobs::JobRegistry::default());
    let scan = registry.reserve_synchronous_scan().unwrap();
    assert!(registry.reserve_maintenance().is_err());
    drop(scan);
    let maintenance = registry.reserve_maintenance().unwrap();
    assert!(registry.reserve_synchronous_scan().is_err());
    assert!(registry.reserve_maintenance().is_err());
    drop(maintenance);
    assert!(registry.reserve_synchronous_scan().is_ok());
}

#[test]
fn document_consent_is_bound_to_the_reviewed_preservation_option() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "operator");
        let input = value!({"kind":"sources","document":sources::to_json(&Sources::default()).to_string_compact()});
        let (status, preview, _) = request(address, "documents", &token, input.clone());
        assert_eq!(status, 200);
        let mut apply = input;
        apply["apply"] = value!(true);
        apply["preserve_local_admin"] = value!(true);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        assert_eq!(request(address, "documents", &token, apply).0, 409);
        assert!(!sources::sources_path(&fixture.0.data_dir).exists());
        server.abort();
    });
}

#[test]
fn transfer_preview_cannot_mix_two_library_documents() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let first = value!({"kind":"sources","document":sources::to_json(&Sources::default()).to_string_compact()});
        let mut next = value!({"kind":"sources","document":sources::to_json(&standalone_document_sources()).to_string_compact()});
        let (status, a, _) = request(address, "documents", &admin, first);
        assert_eq!(status, 200, "{a}");
        let (status, b, _) = request(address, "documents", &admin, next.clone());
        assert_eq!(status, 200, "{b}");
        assert_ne!(a["document_revision"], b["document_revision"]);
        next["apply"] = value!(true);
        next["revision"] = a["revision"].clone();
        next["document_revision"] = b["document_revision"].clone();
        assert_eq!(request(address, "documents", &admin, next.clone()).0, 409);
        next["revision"] = b["revision"].clone();
        assert_eq!(request(address, "documents", &admin, next).0, 200);
        server.abort();
    });
}

#[test]
fn disc_names_are_an_administrators_statement_about_disc_tracks_only() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (disc, track, ordinary, tracks) = {
        let image = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-audio/tests/fixtures/sacd/raw-stereo.iso");
        let scanned = |path: String, tags| aede_core::model::ScannedFile {
            path,
            size: 1,
            mtime: 0,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        };
        let mut song = aede_core::tags::RawTags::default();
        for (key, value) in [
            ("title", "Song"),
            ("artist", "Alice"),
            ("album", "Ordinary"),
        ] {
            song.insert(key, value);
        }
        let catalog = aede_core::model::build(
            vec![
                scanned(
                    image.to_string_lossy().into_owned(),
                    aede_core::tags::read(&image).unwrap(),
                ),
                scanned("/zz/song.flac".into(), song),
            ],
            Vec::new(),
            1,
            &[],
        );
        store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        let token = |kind, id| EntityRef::of(&catalog, kind, id).unwrap().to_token();
        // Catalogue order follows path spelling, which starts with a drive letter on Windows.
        let ordinary = catalog
            .releases
            .iter()
            .position(|release| release.title == "Ordinary")
            .unwrap();
        let disc = 1 - ordinary;
        let tracks: Vec<_> = catalog.releases[disc]
            .track_ids
            .iter()
            .map(|&id| token(EntityKind::Track, id))
            .collect();
        (
            token(EntityKind::Release, disc as u32),
            tracks[0].clone(),
            token(EntityKind::Release, ordinary as u32),
            tracks,
        )
    };
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let read = |token: &str, reference: &str| {
        let path = format!("{ROOT}/disc-names?ref={}", encoded(reference));
        http(address, "GET", &path, Some(token), "")
    };
    let admin = login(address, "operator");
    let listener = login(address, "alice");
    assert_eq!(read(&listener, &disc).0, 403);
    let (status, refusal, _) = read(&admin, &ordinary);
    assert_eq!(status, 409, "{refusal}");
    assert_eq!(refusal["error"]["code"], "disc_names_unsupported");
    let (status, form, _) = read(&admin, &disc);
    assert_eq!(status, 200, "{form}");
    assert_eq!(form["items"].as_array().unwrap().len(), tracks.len());
    assert_eq!(form["items"][0]["reference"], track);
    assert!(form["album"].is_null() && form["items"][0]["title"].is_null());

    let change = |album: &str, title: &str| {
        value!({"reference":disc,"album":album,"artist":" Northern Ensemble ","year":" 1998 ",
            "titles":tracks.iter().enumerate().map(|(at, reference)| {
                value!({"reference":reference,"title":if at == 0 { title } else { "" }})
            }).collect::<Vec<_>>()})
    };
    let user_path = user::user_path(&fixture.0.data_dir);
    let entered = change("Evening Concert", "Overture");
    assert_eq!(
        request(address, "disc-names", &listener, entered.clone()).0,
        403
    );
    let mut incomplete = entered.clone();
    incomplete["titles"] = value!([]);
    assert_eq!(request(address, "disc-names", &admin, incomplete).0, 409);
    assert_eq!(
        request(address, "disc-names", &admin, change("Bad\u{7}name", "")).0,
        400
    );
    for year in ["98", "19980", "MCMX", "0998"] {
        let mut wrong = entered.clone();
        wrong["year"] = value!(year);
        assert_eq!(request(address, "disc-names", &admin, wrong).0, 400);
    }
    assert!(!user_path.exists(), "refused edits write nothing");

    let (status, saved, _) = request(address, "disc-names", &admin, entered.clone());
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved, value!({"saved":true,"scan_required":true}));
    assert_eq!(
        request(address, "disc-names", &admin, entered).1,
        value!({"saved":false,"scan_required":false})
    );
    let (_, form, _) = read(&admin, &disc);
    assert_eq!(form["album"], "Evening Concert");
    assert_eq!(form["artist"], "Northern Ensemble");
    assert_eq!(form["year"], "1998");
    assert_eq!(form["items"][0]["title"], "Overture");

    let mut cleared = change("", "");
    cleared["artist"] = value!("");
    cleared["year"] = value!("");
    assert_eq!(
        request(address, "disc-names", &admin, cleared).1["saved"],
        true
    );
    let personal = user::load(&user_path).unwrap().unwrap();
    assert!(personal.disc_names.is_empty());
    server.abort();
}

#[cfg(feature = "experimental-ac3")]
#[test]
fn dividing_a_film_is_an_administrators_choice_about_one_film() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let folder = fixture.0.data_dir.with_extension("films");
    std::fs::create_dir_all(&folder).unwrap();
    let film = folder.canonicalize().unwrap().join("concert.mkv");
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/film/concert.mkv");
    std::fs::copy(source, &film).unwrap();
    let path = film.to_str().unwrap().to_owned();
    let scan = |split_films: Vec<String>| {
        let options = aede_core::scan::ScanOptions {
            split_films,
            ..Default::default()
        };
        let roots = [film.parent().unwrap().to_path_buf()];
        aede_core::scan::scan(&roots, None, &options, |_| {})
            .unwrap()
            .0
    };
    let catalog_path = store::catalog_path(&fixture.0.data_dir);
    let publish = |catalog: &Catalog| {
        store::save_catalog_only(catalog, &catalog_path).unwrap();
        *runtime.block_on(fixture.0.catalog.write()) = Some(catalog.clone());
    };
    let whole = scan(Vec::new());
    publish(&whole);
    let long = EntityRef::of(&whole, EntityKind::Track, 0).unwrap();
    let mut personal = UserData::default();
    personal.entry(user::LOCAL_USER, &long, 1).loved = true;
    let user_path = user::user_path(&fixture.0.data_dir);
    user::save(&personal, &user_path).unwrap();

    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let listener = login(address, "alice");
    let read = |token: &str, reference: &str| {
        let path = format!("{ROOT}/film-chapters?ref={}", encoded(reference));
        http(address, "GET", &path, Some(token), "")
    };
    let long = long.to_token();
    assert_eq!(read(&listener, &long).0, 403);
    assert_eq!(read(&admin, "artist:nobody").0, 404);
    let (status, form, _) = read(&admin, &long);
    assert_eq!(status, 200, "{form}");
    let expected = value!([{"reference":long,"name":"concert.mkv","chapters":3,"named":2,
        "split":false,"listed":false,"personal":true}]);
    assert_eq!(form["items"], expected);

    let choose = |token: &str, reference: &str, split: bool| {
        let input = value!({"reference":reference,"split":split});
        request(address, "film-chapters", token, input)
    };
    assert_eq!(choose(&listener, &long, true).0, 403);
    let (status, saved, _) = choose(&admin, &long, true);
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved, value!({"saved":true,"scan_required":true}));
    assert_eq!(choose(&admin, &long, true).1["saved"], false);
    let stored = user::load(&user_path).unwrap().unwrap();
    assert_eq!(stored.split_films, std::slice::from_ref(&path));
    assert_eq!(stored.annotations.len(), 1, "the rating is kept");

    let divided = scan(stored.split_films);
    publish(&divided);
    let album = EntityRef::of(&divided, EntityKind::Release, 0).unwrap();
    let (status, form, _) = read(&admin, &album.to_token());
    assert_eq!(status, 200, "{form}");
    let row = &form["items"][0];
    assert_eq!(
        (&row["split"], &row["listed"], &row["personal"]),
        (&value!(true), &value!(true), &value!(false))
    );
    // The film can still be watched, but does not follow its own chapters.
    let path = format!(
        "/api/v1/album-videos?formats=all&ref={}",
        encoded(&album.to_token())
    );
    let (status, videos, _) = http(address, "GET", &path, Some(&admin), "");
    assert_eq!(status, 200, "{videos}");
    assert_eq!(videos["items"][0]["name"], "concert.mkv");
    assert_eq!(videos["items"][0]["listed_as_tracks"], true);
    // The choice can be taken back even when the drive is absent.
    std::fs::remove_file(&film).unwrap();
    let (_, form, _) = read(&admin, &album.to_token());
    assert_eq!(form["items"][0]["chapters"], 0);
    let chapter = form["items"][0]["reference"].as_str().unwrap().to_owned();
    assert_eq!(choose(&admin, &chapter, false).1["saved"], true);
    let (status, refusal, _) = choose(&admin, &chapter, true);
    assert_eq!(status, 409, "{refusal}");
    assert_eq!(refusal["error"]["code"], "film_chapters_unsupported");
    server.abort();
    std::fs::remove_dir_all(folder).unwrap();
}
