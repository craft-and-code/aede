use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::encoded;
#[tokio::test]
async fn album_profiles_are_private_revision_bound_and_do_not_replace_other_annotations() {
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let mut profile = aede_audio::playback::PlaybackProfile::neutral();
    profile.preamp = -3.;
    let document = user::AlbumProfile::from_profile(&profile)
        .unwrap()
        .document();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        let route = format!("/api/me/v1/annotation?ref={}", encoded(&reference));
        let patch = serde_json::json!({
            "album_dsp": document,
            "expected_album_dsp": null,
            "note": "Keep this note"
        })
        .to_string();
        assert_eq!(http(address, "PUT", &route, Some(&auditor), &patch).0, 403);
        let (status, saved, headers) = http(address, "PUT", &route, Some(&alice), &patch);
        assert_eq!(status, 200, "{saved}");
        assert!(headers.contains("no-store"));
        assert_eq!(saved["annotation"]["album_dsp"], document);
        let revision = saved["annotation"]["album_dsp_revision"].as_str().unwrap();
        assert_eq!(
            http(address, "GET", &route, Some(&bob), "").1["annotation"],
            serde_json::Value::Null
        );
        assert_eq!(http(address, "PUT", &route, Some(&alice), &patch).0, 409);
        assert_eq!(
            http(address, "PUT", &route, Some(&alice), r#"{"loved":true}"#).0,
            200
        );
        let read = http(address, "GET", &route, Some(&alice), "").1;
        assert_eq!(read["annotation"]["album_dsp_revision"], revision);
        let bad = serde_json::json!({
            "album_dsp": "{\"version\":1,\"impulse\":null}",
            "expected_album_dsp": revision
        })
        .to_string();
        assert_eq!(http(address, "PUT", &route, Some(&alice), &bad).0, 400);
        let track_route = format!("/api/me/v1/annotation?ref={}", encoded(&track));
        assert_eq!(
            http(address, "PUT", &track_route, Some(&alice), &patch).0,
            400
        );
        let clear = serde_json::json!({
            "album_dsp": null,
            "expected_album_dsp": revision
        })
        .to_string();
        let (status, cleared, _) = http(address, "PUT", &route, Some(&alice), &clear);
        assert_eq!(status, 200, "{cleared}");
        assert_eq!(cleared["annotation"]["note"], "Keep this note");
        assert_eq!(cleared["annotation"]["loved"], true);
        assert!(cleared["annotation"].get("album_dsp").is_none());
    })
    .await
    .unwrap();
    server.abort();
}
