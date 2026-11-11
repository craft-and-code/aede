use super::*;

#[tokio::test]
async fn published_album_and_artist_m3us_omit_the_requesting_owners_unchecked_tracks() {
    use crate::accounts_test_support::{Fixture, http, login};
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("music");
    let album = music.join("Artist/Album");
    std::fs::create_dir_all(&album).unwrap();
    let mut catalog = fixture.0.catalog.read().await.clone().unwrap();
    catalog.roots = vec![music.to_str().unwrap().into()];
    catalog.releases[0].folder = album.to_str().unwrap().into();
    catalog.files[0].path = album.join("01.flac").to_str().unwrap().into();
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    let mut file = catalog.files[0].clone();
    file.id = 1;
    file.path = album.join("02.flac").to_str().unwrap().into();
    catalog.files.push(file);
    catalog.tracks.push(track);
    catalog.releases[0].track_ids.push(1);
    catalog.recordings[0].track_ids.push(1);
    for file in &catalog.files {
        std::fs::write(&file.path, b"original audio bytes").unwrap();
    }
    let release = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let first = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    let accounts = fixture.accounts();
    let mut data = UserData::default();
    data.entry(&accounts.find("operator").unwrap().id, &first, 1)
        .album_hidden = true;
    data.entry(&accounts.find("bob").unwrap().id, &second, 1)
        .album_hidden = true;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.write().await = Some(catalog.clone());
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "operator");
        let body = serde_json::json!({"release":release,"name":"Album","library":true}).to_string();
        let (status, value, _) = http(address, "POST", "/api/me/v1/m3u", Some(&token), &body);
        assert_eq!(status, 200, "{value}");
        assert!(!value["content"].as_str().unwrap().contains("01.flac"));
        assert!(value["content"].as_str().unwrap().contains("02.flac"));
        let explicit = serde_json::json!({"tracks":[first.to_token(), second.to_token()],"name":"Track selection"}).to_string();
        let (code, exported, _) = http(address, "POST", "/api/me/v1/m3u", Some(&token), &explicit);
        assert_eq!(code, 200, "{exported}");
        assert!(!exported["content"].as_str().unwrap().contains("01.flac"));
        assert!(exported["content"].as_str().unwrap().contains("02.flac"));
        let files = value["library_files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        for path in files {
            let text = std::fs::read_to_string(path.as_str().unwrap()).unwrap();
            assert!(!text.contains("01.flac"), "{text}");
            assert!(text.contains("02.flac"), "{text}");
        }
        for library in [false, true] {
            let forced = serde_json::json!({"release":release,"name":"Full album","library":library,"include_hidden":true}).to_string();
            let (code, exported, _) = http(address, "POST", "/api/me/v1/m3u", Some(&token), &forced);
            assert_eq!(code, 200, "{exported}");
            assert!(exported["content"].as_str().unwrap().contains("01.flac"));
            assert!(exported["content"].as_str().unwrap().contains("02.flac"));
            assert_eq!(exported["library_files"].as_array().map_or(0, Vec::len), if library { 2 } else { 0 });
            for path in exported["library_files"].as_array().into_iter().flatten() {
                let text = std::fs::read_to_string(path.as_str().unwrap()).unwrap();
                assert!(text.contains("01.flac"), "{text}");
                assert!(text.contains("02.flac"), "{text}");
            }
        }
        let saved = user::load(&user::user_path(&fixture.0.data_dir)).unwrap().unwrap();
        assert!(saved.find(&accounts.find("operator").unwrap().id, &first).unwrap().album_hidden);
        for file in &catalog.files {
            assert_eq!(std::fs::read(&file.path).unwrap(), b"original audio bytes");
        }
    })
    .await
    .unwrap();
    server.abort();
}
