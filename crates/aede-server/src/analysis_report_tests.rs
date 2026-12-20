use super::*;
use crate::test_support::{sample_state, start_server, test_runtime};

#[test]
fn report_download_reads_track_and_album_evidence_without_hydrating_sqlite() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::encoded;
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let file = &catalog.files[0];
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        source_version: 1,
        size_bytes: file.size,
        modified_unix: file.mtime,
        result_at_ns: 42,
        source_data: Some(
            aede_core::json::parse(r#"{"path":"/music/album/01.flac","retained":true}"#).unwrap(),
        ),
        ..Default::default()
    });
    let track = reference(&catalog, EntityKind::Track, 0).unwrap();
    let album = reference(&catalog, EntityKind::Release, 0).unwrap();
    let path = store::catalog_path(&state.data_dir);
    let mut stamp = runtime::storage_stamp(&path);
    {
        let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
        aede_core::conclusions::save(
            &aede_core::conclusions::Conclusions::from_catalog(&catalog),
            &aede_core::conclusions::conclusions_path(&state.data_dir),
        )
        .unwrap();
        store::sqlite::migrate(&state.data_dir).unwrap();
    }
    runtime.block_on(runtime::refresh_catalog(
        &path, state, &mut stamp, &mut None,
    ));
    assert!(state.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let alice = login(address, "alice");
    for (reference, kind) in [(track, "track"), (album, "album")] {
        let url = format!("/api/v1/analysis/report?ref={}", encoded(&reference));
        let (status, report, headers) = http(address, "GET", &url, Some(&alice), "");
        assert_eq!(status, 200, "{report}");
        assert!(headers.contains(&format!("flaccompagnon-{kind}.json")));
        assert_eq!(report["report"]["files"][0]["retained"], true);
        assert_eq!(report["report"]["files"][0]["aede_result_at_ns"], "42");
        assert_eq!(http(address, "HEAD", &url, Some(&alice), "").0, 200);
        assert!(state.catalog.blocking_read().is_none());
    }
    server.abort();
}

#[test]
fn report_route_rejects_paths_and_wrong_entity_kinds_and_exports_original_entries() {
    test_runtime().block_on(async {
        let state = sample_state();
        let track_ref;
        {
            let mut held = state.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            track_ref = reference(catalog, EntityKind::Track, 0).unwrap();
            let file = &catalog.files[0];
            catalog.analyses.push(aede_core::analysis::FileAnalysis {
                path: file.path.clone(),
                source: "flaccompagnon".into(),
                source_version: 1,
                size_bytes: file.size,
                modified_unix: file.mtime,
                source_data: Some(
                    aede_core::json::parse(r#"{"path":"/music/album/01.flac","unknown":true}"#)
                        .unwrap(),
                ),
                ..Default::default()
            });
        }
        let (address, server) = start_server(state).await;
        let encoded: String = track_ref
            .bytes()
            .map(|byte| format!("%{byte:02X}"))
            .collect();
        let response = crate::test_support::request(
            address,
            &format!("/api/v1/analysis/report?ref={encoded}"),
        );
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains("attachment; filename=\"flaccompagnon-track.json\""));
        let parsed: serde_json::Value =
            serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(parsed["report"]["files"][0]["unknown"], true);
        for query in [
            "ref=%2Fprivate%2Freport.json",
            "ref=artist%3Aac%2Fdc",
            "ref=track%3Amissing",
            "ref=track%3Amissing&path=%2Fprivate",
        ] {
            let response =
                crate::test_support::request(address, &format!("/api/v1/analysis/report?{query}"));
            assert!(!response.starts_with("HTTP/1.1 200"), "{response}");
        }
        server.abort();
    });
}
