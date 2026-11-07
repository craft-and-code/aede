use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
use serde_json::json;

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
