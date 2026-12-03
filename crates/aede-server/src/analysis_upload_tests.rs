use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
use serde_json::json;

#[test]
fn m2_http_object_audit_analysis_upload_refuses_positional_arrays_before_writing() {
    let fixture = Fixture::new();
    let file = fixture.0.catalog.blocking_read().as_ref().unwrap().files[0].clone();
    let report = json!({"format":analysis::FLACCOMPAGNON_FORMAT,"version":1,
        "report":{"files":[{"path":file.path,"size_bytes":file.size,"modified_unix":file.mtime}]}})
    .to_string();
    let path = conclusions::conclusions_path(&fixture.0.data_dir);
    let before = std::fs::read(&path).ok();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let route = "/api/admin/v1/analysis/import";
    let (status, reply, _) = http(
        address,
        "POST",
        route,
        Some(&admin),
        &json!([report, null]).to_string(),
    );
    let after_rejected = std::fs::read(&path).ok();
    let (valid, accepted, _) = http(
        address,
        "POST",
        route,
        Some(&admin),
        &json!({"report":report}).to_string(),
    );
    server.abort();
    assert_eq!(valid, 200, "{accepted}");
    assert_eq!(
        status, 400,
        "positional report upload was accepted: {reply}"
    );
    assert_eq!(
        after_rejected, before,
        "a non-object body changed conclusions"
    );
}

#[test]
fn analysis_upload_is_admin_only_and_visible_without_rescanning() {
    let fixture = Fixture::new();
    let (reference, file) = {
        let guard = fixture.0.catalog.blocking_read();
        let catalog = guard.as_ref().unwrap();
        let track = catalog.track(0).unwrap();
        (
            EntityRef::of(catalog, EntityKind::Track, 0)
                .unwrap()
                .to_token(),
            catalog.file(track.file_id).unwrap().clone(),
        )
    };
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let user = login(address, "alice");
    let path = "/api/admin/v1/analysis/import";
    let report = json!({
        "format":aede_core::analysis::FLACCOMPAGNON_FORMAT,
        "version":1,
        "report":{"files":[{
            "path":file.path,"size_bytes":file.size,"modified_unix":file.mtime,
            "detections":{},"clipping":{},"flac_md5":{}
        }]}
    });
    let upload = json!({"report":report.to_string()}).to_string();
    assert_eq!(http(address, "POST", path, Some(&user), &upload).0, 403);
    assert_eq!(
        http(address, "POST", path, Some(&admin), r#"{"report":"{}"}"#).0,
        400
    );
    let empty = json!({"report":json!({
        "format":aede_core::analysis::FLACCOMPAGNON_FORMAT,
        "version":1,"report":{"files":[{}]}
    }).to_string()});
    assert_eq!(
        http(address, "POST", path, Some(&admin), &empty.to_string()).0,
        400
    );
    let (status, result, _) = http(address, "POST", path, Some(&admin), &upload);
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["matched"], 1);
    let (_, track, _) = http(
        address,
        "GET",
        &format!("/api/v1/track?ref={}", encoded(&reference)),
        Some(&user),
        "",
    );
    assert!(!track["analyses"].as_array().unwrap().is_empty());
    server.abort();
}

#[test]
fn track_analysis_resolves_only_the_selected_catalogue_file() {
    let mut fixture = Fixture::new();
    let (reference, path) = {
        let guard = fixture.0.catalog.blocking_read();
        let catalogue = guard.as_ref().unwrap();
        let track = catalogue.track(0).unwrap();
        (
            EntityRef::of(catalogue, EntityKind::Track, track.id)
                .unwrap()
                .to_token(),
            catalogue.file(track.file_id).unwrap().path.clone(),
        )
    };
    let (send, receive) = std::sync::mpsc::channel();
    fixture.0.admin.as_mut().unwrap().job = Arc::new(move |request, _| {
        if let JobRequest::Analyze(media) = request {
            send.send(media).unwrap();
        }
        Ok(JobOutput::default())
    });
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let selection = json!({"track":reference}).to_string();
    assert_eq!(
        http(
            address,
            "POST",
            "/api/admin/v1/spectrum",
            Some(&admin),
            &selection
        )
        .0,
        400
    );
    assert_eq!(
        http(
            address,
            "POST",
            "/api/admin/v1/analyze",
            Some(&admin),
            &selection
        )
        .0,
        202
    );
    let job = receive.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(job.track.as_deref(), Some(reference.as_str()));
    assert_eq!(job.targets, [path]);
    server.abort();
}

#[test]
fn scoped_upload_archives_once_and_refuses_a_foreign_scope_before_importing() {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("music");
    let album = music.join("Artist/Album");
    std::fs::create_dir_all(&album).unwrap();
    let (reference, report) = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.roots = vec![music.to_string_lossy().into_owned()];
        catalog.releases[0].folder = album.to_string_lossy().into_owned();
        catalog.files[0].path = album.join("track.flac").to_string_lossy().into_owned();
        catalog.tracks[0].release_id = Some(0);
        let file = &catalog.files[0];
        let report = json!({"format":"flaccompagnon-report","version":1,"report":{"files":[{"path":file.path,"size_bytes":file.size,"modified_unix":file.mtime,"future_measure":42}]}}).to_string();
        let reference = EntityRef::of(catalog, EntityKind::Release, 0)
            .unwrap()
            .to_token();
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        (reference, report)
    };
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let user = login(address, "alice");
    let endpoint = "/api/admin/v1/analysis/import";
    let availability = format!("{endpoint}?ref={}", encoded(&reference));
    assert_eq!(http(address, "GET", &availability, Some(&user), "").0, 403);
    let (status, current, _) = http(address, "GET", &availability, Some(&admin), "");
    assert_eq!(status, 200, "{current}");
    assert_eq!(current["report_present"], false);
    let upload = json!({"report":report,"archive_for":reference}).to_string();
    assert_eq!(http(address, "POST", endpoint, Some(&user), &upload).0, 403);
    let foreign = json!({"report":report,"archive_for":"release:not-in-catalog"}).to_string();
    assert_eq!(
        http(address, "POST", endpoint, Some(&admin), &foreign).0,
        400
    );
    assert!(
        fixture
            .0
            .catalog
            .blocking_read()
            .as_ref()
            .unwrap()
            .analyses
            .is_empty()
    );
    let collision = album.join("FlacCompagnon-import.json");
    std::fs::write(&collision, "unrelated document").unwrap();
    let (status, failure, _) = http(address, "POST", endpoint, Some(&admin), &upload);
    assert_eq!(status, 409);
    assert_eq!(failure["error"]["code"], "analysis_archive_failed");
    assert_eq!(
        std::fs::read_to_string(&collision).unwrap(),
        "unrelated document"
    );
    assert!(
        fixture
            .0
            .catalog
            .blocking_read()
            .as_ref()
            .unwrap()
            .analyses
            .is_empty()
    );
    std::fs::remove_file(collision).unwrap();
    let (status, value, _) = http(address, "POST", endpoint, Some(&admin), &upload);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["archived"], true);
    assert_eq!(
        http(address, "GET", &availability, Some(&admin), "").1["report_present"],
        true
    );
    let saved = album.join("FlacCompagnon-import.json");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), report);
    let (status, value, _) = http(address, "POST", endpoint, Some(&admin), &upload);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["archived"], false);
    assert_eq!(std::fs::read_to_string(saved).unwrap(), report);
    server.abort();
}
