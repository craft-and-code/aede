use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};

#[test]
fn m2_nested_object_audit_forgetting_filter_refuses_positional_arrays_before_writing() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let mut held = Sources::default();
        held.set(sources::SourceRecord {
            key: "retained artist".into(),
            source: "nested-guard-test".into(),
            source_id: None,
            fetched_at: 1,
            confidence: sources::Confidence::Identified,
            facts: sources::Facts::Artist(Default::default()),
        });
        let path = sources::sources_path(&fixture.0.data_dir);
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let preview_route = format!("{ROOT}?kind=sources&source=nested-guard-test");
        let (status, preview, _) = http(address, "GET", &preview_route, Some(&admin), "");
        assert_eq!(status, 200, "{preview}");
        let (status, reply, _) = http(
            address,
            "POST",
            ROOT,
            Some(&admin),
            &value!({
                "filter":["sources","nested-guard-test",false],
                "revision":preview["revision"]
            })
            .to_string(),
        );
        let after_rejected = std::fs::read(&path).unwrap();
        // Restore only the fixture so a valid object can exercise the same selection.
        sources::save(&held, &path).unwrap();
        let preview = http(address, "GET", &preview_route, Some(&admin), "").1;
        let (valid, accepted, _) = http(
            address,
            "POST",
            ROOT,
            Some(&admin),
            &value!({
                "filter":{"kind":"sources","source":"nested-guard-test","pending":false},
                "revision":preview["revision"]
            })
            .to_string(),
        );
        server.abort();
        assert_eq!(valid, 200, "{accepted}");
        assert_eq!(status, 400, "positional filter was accepted: {reply}");
        assert_eq!(
            after_rejected, before,
            "a non-object filter removed sources"
        );
    });
}

#[test]
fn m2_http_object_audit_forgetting_refuses_positional_arrays_before_writing() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let mut held = Sources::default();
        held.set(sources::SourceRecord {
            key: "retained artist".into(),
            source: "guard-test".into(),
            source_id: None,
            fetched_at: 1,
            confidence: sources::Confidence::Identified,
            facts: sources::Facts::Artist(Default::default()),
        });
        let path = sources::sources_path(&fixture.0.data_dir);
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let preview_route = format!("{ROOT}?kind=sources&source=guard-test");
        let (status, preview, _) = http(address, "GET", &preview_route, Some(&admin), "");
        assert_eq!(status, 200, "{preview}");
        let filter = value!({"kind":"sources","source":"guard-test","pending":false});
        let (status, reply, _) = http(
            address,
            "POST",
            ROOT,
            Some(&admin),
            &value!([filter, preview["revision"]]).to_string(),
        );
        let after_rejected = std::fs::read(&path).unwrap();
        // Reset only the fixture so the positive object can exercise the same selection.
        sources::save(&held, &path).unwrap();
        let preview = http(address, "GET", &preview_route, Some(&admin), "").1;
        let (valid, accepted, _) = http(
            address,
            "POST",
            ROOT,
            Some(&admin),
            &value!({"filter":filter,"revision":preview["revision"]}).to_string(),
        );
        server.abort();
        assert_eq!(valid, 200, "{accepted}");
        assert_eq!(status, 400, "positional forgetting was accepted: {reply}");
        assert_eq!(after_rejected, before, "a non-object body removed sources");
    });
}

#[cfg(unix)]
use crate::source_read_test_support as source_read;

#[cfg(unix)]
#[test]
fn m2_auth_audit_logout_during_forgetting_preparation_keeps_sources_and_analyses() {
    let mut failures = Vec::new();
    for kind in ["sources", "analyses"] {
        let fixture = Fixture::new();
        {
            let mut guard = fixture.0.catalog.blocking_write();
            let catalog = guard.as_mut().unwrap();
            catalog.analyses.push(aede_core::analysis::FileAnalysis {
                path: "/music/retained-analysis.flac".into(),
                source: "selected-provider".into(),
                ..Default::default()
            });
            store::save(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        let mut held = Sources::default();
        held.set(sources::SourceRecord {
            key: "retained artist".into(),
            source: "selected-provider".into(),
            source_id: Some("retained-identity".into()),
            fetched_at: 20,
            confidence: sources::Confidence::Identified,
            facts: sources::Facts::Artist(Default::default()),
        });
        let path = sources::sources_path(&fixture.0.data_dir);
        sources::save(&held, &path).unwrap();
        let preserved = [
            path.clone(),
            store::catalog_path(&fixture.0.data_dir),
            aede_core::conclusions::conclusions_path(&fixture.0.data_dir),
        ];
        let before = preserved
            .each_ref()
            .map(|path| std::fs::read(path).unwrap());
        let runtime = test_runtime();
        let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
        let admin = login(address, "operator");
        let (status, preview, _) = http(
            address,
            "GET",
            &format!("{ROOT}?kind={kind}&source=selected-provider"),
            Some(&admin),
            "",
        );
        assert_eq!(status, 200, "{preview}");
        assert_eq!(preview["total"], 1);
        let body = value!({
            "filter":{"kind":kind,"source":"selected-provider","pending":false},
            "revision":preview["revision"]
        })
        .to_string();
        let response = source_read::logout_during_source_read(
            address,
            &admin,
            "POST",
            ROOT,
            body.clone(),
            &fixture.0,
        );
        let unchanged = preserved
            .each_ref()
            .map(|path| std::fs::read(path).unwrap())
            == before;
        if response.0 != 401 || !unchanged {
            failures.push(format!(
                "{kind}: revoked session returned {response:?}, retained bytes unchanged={unchanged}"
            ));
            server.abort();
            continue;
        }
        let fresh = login(address, "operator");
        let (status, reply, _) = http(address, "POST", ROOT, Some(&fresh), &body);
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["removed"], 1);
        server.abort();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn forgetting_requires_admin_exact_preview_and_preserves_other_evidence() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        {
            let mut guard = fixture.0.catalog.write().await;
            let c = guard.as_mut().unwrap();
            c.analyses = vec![
                aede_core::analysis::FileAnalysis {
                    path: "/music/waiting.flac".into(),
                    source: "example".into(),
                    ..Default::default()
                },
                aede_core::analysis::FileAnalysis {
                    path: "/music/other.flac".into(),
                    source: "other".into(),
                    ..Default::default()
                },
            ];
            store::save(c, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        aede_core::integrity_store::save(&Default::default(), &fixture.0.data_dir).unwrap();
        let integrity =
            std::fs::read(aede_core::integrity_store::path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let path = format!("{ROOT}?kind=analyses&pending=true&source=example&offset=0");
        assert_eq!(http(address, "GET", &path, Some(&user), "").0, 403);
        let reader = StoreLock::try_read(&fixture.0.data_dir).unwrap();
        assert_eq!(http(address, "HEAD", &path, Some(&admin), "").0, 200);
        let (status, preview, _) = http(address, "GET", &path, Some(&admin), "");
        assert_eq!(status, 200, "{preview}");
        assert_eq!(preview["total"], 1);
        assert_eq!(preview["items"][0]["subject"], "/music/waiting.flac");
        let filter = value!({"kind":"analyses","source":"example","pending":true});
        let apply = value!({"filter":filter,"revision":preview["revision"]});
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &apply.to_string()).0,
            409
        );
        drop(reader);
        assert_eq!(
            http(address, "POST", ROOT, Some(&user), &apply.to_string()).0,
            403
        );
        let mut wrong = apply.clone();
        wrong["filter"]["source"] = value!("other");
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &wrong.to_string()).0,
            409
        );
        let work = fixture.0.jobs.reserve_maintenance().unwrap();
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &apply.to_string()).0,
            409
        );
        drop(work);
        let (status, reply, _) = http(address, "POST", ROOT, Some(&admin), &apply.to_string());
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["removed"], 1);
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &apply.to_string()).0,
            409
        );
        let c = store::load(&store::catalog_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(c.analyses.len(), 1);
        assert_eq!(c.analyses[0].source, "other");
        assert_eq!(
            fixture
                .0
                .catalog
                .read()
                .await
                .as_ref()
                .unwrap()
                .analyses
                .len(),
            1
        );
        assert_eq!(
            std::fs::read(aede_core::integrity_store::path(&fixture.0.data_dir)).unwrap(),
            integrity
        );
        let url = format!("{ROOT}?kind=sources&pending=false&offset=0");
        let (status, page, _) = http(address, "GET", &url, Some(&admin), "");
        assert_eq!(status, 200, "{page}");
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{ROOT}?kind=sources&pending=true"),
                Some(&admin),
                ""
            )
            .0,
            400
        );
        server.abort();
    });
}
