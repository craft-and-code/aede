use super::*;
use crate::accounts_test_support::{Fixture, http, login};

#[tokio::test]
async fn queued_playlist_play_waits_for_preparation_capacity_and_refuses_retired_owners() {
    for library_playlist in [true, false] {
        for revoke in [false, true] {
            let fixture = Fixture::new();
            let music = fixture.0.data_dir.join("music");
            std::fs::create_dir_all(&music).unwrap();
            let music = music.canonicalize().unwrap();
            std::fs::write(music.join("Example.m3u"), "one.flac\n").unwrap();
            let track = {
                let mut guard = fixture.0.catalog.write().await;
                let catalog = guard.as_mut().unwrap();
                catalog.roots = vec![music.to_str().unwrap().into()];
                catalog.files[0].path = music.join("one.flac").to_str().unwrap().into();
                let track = EntityRef::of(catalog, EntityKind::Track, 0).unwrap();
                store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir))
                    .unwrap();
                track
            };
            let mut accounts = fixture.accounts();
            let (principal, _) =
                auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap())
                    .unwrap();
            let mut data = UserData::default();
            let private_id = data
                .create_playlist(&principal.owner, "Private", vec![track], 1)
                .unwrap();
            user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
            let library_id =
                aede_core::playlist::files::discover(&[music.to_str().unwrap().into()], &[])
                    .unwrap()
                    .files()[0]
                    .id
                    .clone();
            let id = if library_playlist {
                library_id
            } else {
                private_id
            };
            let path = format!(
                "/api/me/v1/{}/{id}/playback",
                if library_playlist { "m3u-files" } else { "m3u" }
            );
            let mut request = Request::builder()
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap();
            request.extensions_mut().insert(principal);
            let capacity = fixture.0.playback_preparation_slots.available_permits();
            let held = fixture
                .0
                .playback_preparation_slots
                .clone()
                .acquire_many_owned(capacity.try_into().unwrap())
                .await
                .unwrap();
            let mut pending = Box::pin(async {
                if library_playlist {
                    library(State(fixture.0.clone()), axum::extract::Path(id), request).await
                } else {
                    private(State(fixture.0.clone()), axum::extract::Path(id), request).await
                }
            });
            std::future::poll_fn(|cx| {
                assert!(pending.as_mut().poll(cx).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            if revoke {
                accounts.revoke("alice", 20).unwrap();
                aede_core::accounts::save(
                    &accounts,
                    &aede_core::accounts::accounts_path(&fixture.0.data_dir),
                )
                .unwrap();
            }
            drop(held);
            let result = pending.await;
            if revoke {
                assert_eq!(result.unwrap_err().code, "unauthorized");
            } else {
                assert_eq!(result.unwrap().0["items"].as_array().unwrap().len(), 1);
            }
            assert_eq!(
                fixture.0.playback_preparation_slots.available_permits(),
                capacity
            );
        }
    }
}

#[tokio::test]
async fn playlist_playback_resolves_shared_files_and_private_occurrences_without_cross_owner_access()
 {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("music");
    std::fs::create_dir_all(&music).unwrap();
    let music = music.canonicalize().unwrap();
    let list = music.join("Example.m3u");
    std::fs::write(&list, "#EXTM3U\none.flac\none.flac\n").unwrap();
    let mut catalog = fixture.0.catalog.write().await;
    let c = catalog.as_mut().unwrap();
    c.roots = vec![music.to_str().unwrap().into()];
    c.files[0].path = music.join("one.flac").to_str().unwrap().into();
    let track = EntityRef::of(c, EntityKind::Track, 0).unwrap();
    store::save_catalog_only(c, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    drop(catalog);
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let mut data = UserData::default();
    let id = data
        .create_playlist(&owner, "Private", vec![track.clone(), track.clone()], 1)
        .unwrap();
    let path = user::user_path(&fixture.0.data_dir);
    user::save(&data, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    let changed = list.clone();
    let directory = fixture.0.data_dir.clone();
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let _reader = StoreLock::try_read(&directory).unwrap();
        let route = format!("/api/me/v1/m3u/{id}/playback");
        assert_eq!(http(address, "GET", &route, None, "").0, 401);
        assert_eq!(http(address, "GET", &route, Some(&bob), "").0, 404);
        let (status, selection, _) = http(address, "GET", &route, Some(&alice), "");
        assert_eq!(status, 200, "{selection}");
        assert_eq!(selection["items"].as_array().unwrap().len(), 2);
        assert_eq!(selection["items"][0]["reference"], track.to_token());
        let (_, page, _) = http(address, "GET", "/api/me/v1/m3u-files", Some(&alice), "");
        let id = page["items"][0]["id"].as_str().unwrap();
        let route = format!("/api/me/v1/m3u-files/{id}/playback");
        let (status, selection, _) = http(address, "GET", &route, Some(&bob), "");
        assert_eq!(status, 200, "{selection}");
        assert_eq!(selection["items"].as_array().unwrap().len(), 2);
        std::fs::write(&changed, "one.flac\nhttps://example.invalid/unknown.flac\n").unwrap();
        assert_eq!(http(address, "GET", &route, Some(&alice), "").0, 409);
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    server.abort();
}

#[test]
fn private_playlist_selection_refuses_an_ambiguous_catalogued_file() {
    let fixture = Fixture::new();
    let mut held = fixture.0.catalog.blocking_write();
    let catalog = held.as_mut().unwrap();
    let target = EntityRef::of(catalog, EntityKind::Track, 0).unwrap();
    let mut duplicate = catalog.tracks[0].clone();
    duplicate.id = catalog.tracks.len() as aede_core::model::Id;
    catalog.tracks.push(duplicate);
    assert!(rows(catalog, vec![target]).is_err());
}
