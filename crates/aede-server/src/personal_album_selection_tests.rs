use super::*;

#[test]
fn personal_album_expansion_keeps_positions_and_explicit_play_without_changing_public_rows() {
    let state = crate::test_support::sample_state();
    let catalog = state.catalog.blocking_read().clone().unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let track = EntityRef::of(
        &catalog,
        EntityKind::Track,
        catalog.releases[0].track_ids[0],
    )
    .unwrap();
    let mut data = UserData::default();
    data.entry("alice", &track, 1).album_hidden = true;
    let mut query = SelectionQuery {
        reference: album.clone(),
        explicit: None,
    };
    let public = crate::presentation::playback_rows(&catalog, &album).unwrap();
    assert_eq!(
        rows(&catalog, &data, "alice", &query).unwrap().len(),
        public.len() - 1
    );
    assert_eq!(rows(&catalog, &data, "bob", &query).unwrap(), public);
    query.explicit = Some(track.to_token());
    assert_eq!(rows(&catalog, &data, "alice", &query).unwrap(), public);
    query.reference = track.to_token();
    query.explicit = None;
    assert_eq!(rows(&catalog, &data, "alice", &query).unwrap().len(), 1);
    query.reference = album;
    query.explicit = Some("track:/not-in-album.flac".into());
    assert!(rows(&catalog, &data, "alice", &query).is_err());
}

#[tokio::test]
async fn omissions_are_private_role_checked_and_do_not_rewrite_existing_playlists() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::encoded;
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0)
        .unwrap()
        .to_token();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        let route = format!("/api/me/v1/annotation?ref={}", encoded(&track));
        let private = format!("/api/me/v1/presentation/playback?ref={}", encoded(&album));
        let original_list = serde_json::json!({"name":"Existing", "tracks":[track]}).to_string();
        let (status, list, _) = http(
            address,
            "POST",
            "/api/me/v1/m3u",
            Some(&alice),
            &original_list,
        );
        assert_eq!(status, 200, "{list}");
        assert_eq!(
            http(
                address,
                "PUT",
                &route,
                Some(&auditor),
                r#"{"album_hidden":true}"#
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "PUT",
                &route,
                Some(&alice),
                r#"{"album_hidden":null}"#
            )
            .0,
            400
        );
        let (status, saved, _) = http(
            address,
            "PUT",
            &route,
            Some(&alice),
            r#"{"album_hidden":true}"#,
        );
        assert_eq!(status, 200, "{saved}");
        assert_eq!(saved["annotation"]["album_hidden"], true);
        assert_eq!(http(address, "GET", &private, None, "").0, 401);
        let (status, selected, headers) = http(address, "GET", &private, Some(&alice), "");
        assert_eq!(status, 200, "{selected}");
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("cache-control: no-store")
        );
        assert!(selected["items"].as_array().unwrap().is_empty());
        assert_eq!(
            http(address, "GET", &private, Some(&bob), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let explicit = format!("{private}&track={}", encoded(&track));
        assert_eq!(
            http(address, "GET", &explicit, Some(&alice), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let album_list = serde_json::json!({"name":"Omitted", "release":album}).to_string();
        assert_eq!(
            http(address, "POST", "/api/me/v1/m3u", Some(&alice), &album_list).0,
            400
        );
        assert_eq!(
            http(
                address,
                "POST",
                "/api/me/v1/m3u",
                Some(&alice),
                &original_list
            )
            .0,
            200
        );
        let list_route = format!("/api/me/v1/m3u/{}/playback", list["id"].as_str().unwrap());
        assert_eq!(
            http(address, "GET", &list_route, Some(&alice), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let album_annotation = format!("/api/me/v1/annotation?ref={}", encoded(&album));
        assert_eq!(
            http(
                address,
                "PUT",
                &album_annotation,
                Some(&alice),
                r#"{"album_hidden":true}"#
            )
            .0,
            400
        );
        assert_eq!(
            http(
                address,
                "PUT",
                &route,
                Some(&alice),
                r#"{"album_hidden":false}"#
            )
            .0,
            200
        );
        assert_eq!(
            http(address, "GET", &private, Some(&alice), "").1["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    })
    .await
    .unwrap();
    server.abort();
}
