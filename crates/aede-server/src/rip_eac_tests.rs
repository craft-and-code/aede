use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::playback_test_support::install_wav;
use crate::test_support::{encoded, start_server};
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logs_are_conditional_authenticated_and_verification_is_admin_only() {
    let f = Fixture::new();
    let track = install_wav(&f, 44100).await;
    let reference = {
        let mut held = f.0.catalog.write().await;
        let c = held.as_mut().unwrap();
        c.roots = vec![f.0.data_dir.to_str().unwrap().into()];
        c.releases[0].folder = f.0.data_dir.to_str().unwrap().into();
        EntityRef::of(c, EntityKind::Release, 0).unwrap().to_token()
    };
    let (address, server) = start_server(f.0.clone()).await;
    let route = format!("/api/v1/analysis/eac?ref={}", encoded(&reference));
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    let user = login(address, "alice");
    assert_eq!(
        http(address, "GET", &route, Some(&user), "").1["logs"],
        serde_json::json!([])
    );
    let path = track.path.parent().unwrap().join("extraction.log");
    std::fs::write(&path,"Exact Audio Copy V1.8\nNull samples used in CRC calculations : Yes\nTrack 1\n Filename missing.wav\n Test CRC 12345678\n Copy CRC 12345678\n Copy OK\nNo errors occurred\nEnd of status report\n").unwrap();
    let (status, body, _) = http(address, "GET", &route, Some(&user), "");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["logs"].as_array().unwrap().len(), 1);
    let input = serde_json::json!({"ref":reference}).to_string();
    assert_eq!(
        http(
            address,
            "POST",
            "/api/admin/v1/analysis/eac",
            Some(&user),
            &input
        )
        .0,
        403
    );
    let admin = login(address, "operator");
    let (status, body, _) = http(
        address,
        "POST",
        "/api/admin/v1/analysis/eac",
        Some(&admin),
        &input,
    );
    assert_eq!(status, 202, "{body}");
    let task = body["status_url"].as_str().unwrap();
    let mut done = false;
    for _ in 0..100 {
        let (_, body, _) = http(address, "GET", task, Some(&admin), "");
        if body["status"] == "completed" {
            done = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(done);
    let (_, body, _) = http(address, "GET", &route, Some(&user), "");
    assert_eq!(body["current"], true);
    assert_eq!(body["logs"][0]["checks"][0]["audio_crc"], "unsupported");
    assert_eq!(body["logs"][0]["coverage"][0]["status"], "unsupported");
    let original = std::fs::read(&path).unwrap();
    std::fs::write(&path, "ordinary application log").unwrap();
    assert_eq!(
        http(address, "GET", &route, Some(&user), "").1["logs"],
        serde_json::json!([])
    );
    std::fs::write(&path, original).unwrap();
    crate::parental_test_support::save_policy(
        address,
        &admin,
        "alice",
        crate::parental_test_support::policy(vec!["artist:unavailable-artist"]),
    );
    let (status, body, _) = http(address, "GET", &route, Some(&user), "");
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["logs"],
        serde_json::json!([]),
        "raw logs must not expose unprojected artist text to a filtered account"
    );
    assert_eq!(
        http(address, "GET", &route, Some(&admin), "").1["logs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    server.abort();
}
