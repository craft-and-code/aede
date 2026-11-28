use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
#[test]
fn full_backup_export_refuses_unreadable_stores_instead_of_exporting_empty_parts() {
    test_runtime().block_on(async {
        for part in [
            "user",
            "sources",
            "conclusions",
            "catalog",
            "sqlite",
            "parental",
            "accounts",
        ] {
            let fixture = Fixture::new();
            if part == "sqlite" {
                store::sqlite::migrate(&fixture.0.data_dir).unwrap();
            }
            let (address, server) = start_server(fixture.0.clone()).await;
            let path = match part {
                "user" => user::user_path(&fixture.0.data_dir),
                "sources" => aede_core::sources::sources_path(&fixture.0.data_dir),
                "conclusions" => aede_core::conclusions::conclusions_path(&fixture.0.data_dir),
                "catalog" | "sqlite" => store::catalog_path(&fixture.0.data_dir),
                "parental" => aede_core::parental::path(&fixture.0.data_dir),
                "accounts" => aede_core::accounts::accounts_path(&fixture.0.data_dir),
                _ => unreachable!(),
            };
            std::fs::write(&path, b"unreadable original").unwrap();
            let (status, body, _) = http(
                address,
                "GET",
                "/api/admin/v1/library-tools/documents?kind=backup",
                Some(ADMIN_TOKEN),
                "",
            );
            assert_ne!(
                status, 200,
                "{part} was silently omitted from a complete backup"
            );
            assert!(body.get("document").is_none(), "{part}: {body}");
            assert_eq!(std::fs::read(&path).unwrap(), b"unreadable original");
            server.abort();
        }
    });
}

#[test]
fn full_backup_export_refuses_a_missing_private_photo_instead_of_silently_dropping_it() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let owner = fixture.accounts().find("operator").unwrap().id.clone();
        let mut personal = user::UserData::default();
        let id = "1".repeat(64);
        let mut row = aede_core::physical::put(
            &mut personal,
            &owner,
            &id,
            0,
            aede_core::physical::Item {
                title: "Photographed copy".into(),
                format: "cd".into(),
                status: "owned".into(),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        row.photos.push(aede_core::physical::Photo {
            id: "2".repeat(64),
            kind: "cover".into(),
            caption: "Private photo".into(),
            extension: "png".into(),
            source: None,
            credit: String::new(),
        });
        aede_core::physical::replace(&mut personal, row).unwrap();
        user::save(&personal, &user::user_path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let (status, body, _) = http(
            address,
            "GET",
            "/api/admin/v1/library-tools/documents?kind=backup",
            Some(ADMIN_TOKEN),
            "",
        );
        assert_eq!(status, 500, "an incomplete backup must be refused");
        assert!(body.get("document").is_none());
        server.abort();
    });
}
#[test]
fn global_checks_require_admin_retain_candidates_and_expose_exact_file_duplicates() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let music = fixture.0.data_dir.join("music");
        std::fs::create_dir(&music).unwrap();
        let mut files = Vec::new();
        for id in 0..2 {
            let path = music.join(format!("{id}.flac"));
            std::fs::write(&path, b"same physical bytes").unwrap();
            files.push(aede_core::model::AudioFile {
                id,
                path: path.to_string_lossy().into_owned(),
                fingerprint: Some(aede_core::fingerprint::Fingerprint {
                    data: "AQAAcxUmUaEk".into(),
                    seconds: 10,
                }),
                ..Default::default()
            });
        }
        let catalog = Catalog {
            files,
            roots: vec![music.to_string_lossy().into_owned()],
            ..Default::default()
        };
        store::save(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        *fixture.0.catalog.write().await = Some(catalog);
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        assert_eq!(http(address, "GET", ROOT, Some(&user), "").0, 403);
        assert_eq!(
            http(address, "POST", ROOT, Some(&user), "{\"mode\":\"all\"}").0,
            403
        );
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{ROOT}?path=/private/secret"),
                Some(&admin),
                ""
            )
            .0,
            400
        );
        let page = http(address, "GET", ROOT, Some(&admin), "").1;
        assert_eq!(page["library_total"], 2);
        assert_eq!(page["counts"]["pending"], 2);
        let (status, accepted, _) = http(
            address,
            "POST",
            ROOT,
            Some(&admin),
            "{\"mode\":\"missing\",\"audio\":false}",
        );
        assert_eq!(status, 202, "{accepted}");
        let id = accepted["task_id"].as_u64().unwrap();
        let mut finished = false;
        for _ in 0..300 {
            let task = http(
                address,
                "GET",
                &format!("/api/admin/v1/tasks/{id}"),
                Some(&admin),
                "",
            )
            .1;
            if task["status"] == "completed" {
                finished = true;
                break;
            }
            assert_ne!(task["status"], "failed", "{task}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(finished);
        let page = http(address, "GET", ROOT, Some(&admin), "").1;
        assert_eq!(page["counts"]["reference"], 2);
        assert!(page["counts"]["unchanged"].is_null());
        let groups = http(
            address,
            "GET",
            &format!("{ROOT}/duplicates?kind=file"),
            Some(&admin),
            "",
        )
        .1;
        assert_eq!(groups["total"], 1);
        assert_eq!(groups["items"][0]["total"], 2);
        let acoustic = http(
            address,
            "GET",
            &format!("{ROOT}/duplicates?kind=acoustic"),
            Some(&admin),
            "",
        )
        .1;
        assert_eq!(acoustic["total"], 1, "{acoustic}");
        for item in acoustic["items"][0]["items"].as_array().unwrap() {
            assert_eq!(
                item["current"], false,
                "a later file hash cannot date an earlier acoustic fingerprint"
            );
            assert!(item["last"].is_null());
        }
        let backup = http(
            address,
            "GET",
            "/api/admin/v1/library-tools/documents?kind=backup",
            Some(ADMIN_TOKEN),
            "",
        )
        .1;
        let doc = backup["document"].as_str().unwrap();
        assert!(doc.contains("integrity"));
        let saved = integrity_store::load(&fixture.0.data_dir).unwrap().unwrap();
        let restored = aede_core::backup::from_json(&aede_core::json::parse(doc).unwrap()).unwrap();
        let restored = integrity_store::from_json(restored.integrity.held().unwrap()).unwrap();
        assert_eq!(saved.files.len(), restored.files.len());
        server.abort();
    });
}
