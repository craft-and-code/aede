use super::*;

#[test]
fn partial_albums_repetitions_and_first_four_distinct_editions_keep_selection_order() {
    let state = crate::test_support::sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    for id in 1..6 {
        let mut release = catalog.releases[0].clone();
        release.id = id;
        release.title = format!("Edition {id}");
        release.track_ids = vec![id];
        catalog.releases.push(release);
        let mut track = catalog.tracks[0].clone();
        track.id = id;
        track.release_id = Some(id);
        catalog.tracks.push(track);
    }
    for count in 1..=6 {
        let ids: Vec<_> = (0..count).rev().flat_map(|id| [id, id]).collect();
        let result = for_tracks(&catalog, &ids).unwrap();
        assert_eq!(result.album_count, count as usize);
        let expected: Vec<_> = (0..count)
            .rev()
            .take(4)
            .map(|id| {
                EntityRef::of(&catalog, EntityKind::Release, id)
                    .unwrap()
                    .to_token()
            })
            .collect();
        assert_eq!(result.albums, expected);
    }
    assert!(for_tracks(&catalog, &[]).is_none());
    assert!(for_tracks(&catalog, &[0, 999]).is_none());
    catalog.tracks[1].release_id = None;
    assert!(for_tracks(&catalog, &[0, 1]).is_none());
}

#[tokio::test]
async fn opt_in_pages_resolve_real_contents_without_guessing_or_cross_owner_exports() {
    use crate::accounts_test_support::{Fixture, http, login};
    let fixture = Fixture::new();
    let root = fixture.0.data_dir.join("music");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let mut catalog = fixture.0.catalog.read().await.clone().unwrap();
    catalog.roots = vec![root.to_str().unwrap().into()];
    catalog.files[0].path = root.join("one.flac").to_str().unwrap().into();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    std::fs::write(root.join("partial.m3u"), "#EXTM3U\none.flac\none.flac\n").unwrap();
    std::fs::write(
        root.join("wrong-album-name.m3u"),
        "one.flac\nmissing.flac\n",
    )
    .unwrap();
    std::fs::write(
        root.join("radio.m3u"),
        "https://example.invalid/not-fetched\n",
    )
    .unwrap();
    std::fs::write(root.join("invalid.m3u"), [0xff]).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.write().await = Some(catalog);
    let accounts = fixture.accounts();
    let mut data = UserData::default();
    data.create_playlist(
        &accounts.find("alice").unwrap().id,
        "Own",
        vec![track.clone()],
        1,
    )
    .unwrap();
    data.create_playlist(&accounts.find("bob").unwrap().id, "Other", vec![track], 2)
        .unwrap();
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let (status, legacy, _) = http(address, "GET", "/api/me/v1/m3u-files", Some(&token), "");
        assert_eq!(status, 200, "{legacy}");
        assert!(
            legacy["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("artwork").is_none())
        );
        let (status, page, _) = http(
            address,
            "GET",
            "/api/me/v1/m3u-files?artwork=true",
            Some(&token),
            "",
        );
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], 4);
        for row in page["items"].as_array().unwrap() {
            assert!(row["track_count"].is_null());
            if row["name"] == "partial" {
                assert_eq!(row["artwork"]["albums"], serde_json::json!([album]));
                assert_eq!(row["artwork"]["album_count"], 1);
            } else {
                assert!(row.get("artwork").is_none(), "{row}");
            }
        }
        let (status, own, _) = http(
            address,
            "GET",
            "/api/me/v1/m3u?artwork=true",
            Some(&token),
            "",
        );
        assert_eq!(status, 200, "{own}");
        assert_eq!(own["total"], 1);
        assert_eq!(own["items"][0]["name"], "Own");
        assert_eq!(
            own["items"][0]["artwork"]["albums"],
            serde_json::json!([album])
        );
        assert_eq!(
            http(
                address,
                "GET",
                "/api/me/v1/m3u-files?artwork=true&limit=51",
                Some(&token),
                ""
            )
            .0,
            400
        );
    })
    .await
    .unwrap();
    server.abort();
}
