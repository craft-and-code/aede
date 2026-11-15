use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use std::io::{Read, Write};

#[tokio::test]
async fn opted_in_export_plans_omit_unchecked_tracks_and_recheck_before_original_download() {
    check_export_visibility(false).await;
}

#[tokio::test]
async fn cold_sqlite_export_plans_keep_explicit_and_filtered_selections_available() {
    check_export_visibility(true).await;
}

async fn check_export_visibility(sqlite: bool) {
    let fixture = Fixture::new();
    crate::playback_test_support::install_wav(&fixture, 400).await;
    let mut catalog = fixture.0.catalog.read().await.clone().unwrap();
    catalog.roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
    let mut file = catalog.files[0].clone();
    file.id = 1;
    file.path = fixture
        .0
        .data_dir
        .join("second.wav")
        .to_str()
        .unwrap()
        .into();
    std::fs::copy(&catalog.files[0].path, &file.path).unwrap();
    let metadata = std::fs::metadata(&file.path).unwrap();
    file.mtime = aede_core::clock::mtime_seconds(&metadata);
    catalog.file_mtime_subseconds.insert(
        file.path.clone(),
        aede_core::clock::mtime_subseconds(&metadata),
    );
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    catalog.files.push(file);
    catalog.tracks.push(track);
    catalog.releases[0].track_ids.push(1);
    catalog.recordings[0].track_ids.push(1);
    let first = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    *fixture.0.catalog.write().await = Some(catalog);
    let accounts = fixture.accounts();
    let alice_id = accounts.find("alice").unwrap().id.clone();
    let bob_id = accounts.find("bob").unwrap().id.clone();
    let mut data = user::UserData::default();
    data.entry(&alice_id, &first, 1).album_hidden = true;
    data.entry(&bob_id, &second, 1).album_hidden = true;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let directory = fixture.0.data_dir.clone();
    if sqlite {
        let legacy = store::catalog_path(&directory);
        let mut publication = runtime::storage_stamp(&legacy);
        *fixture.0.loaded_stamp.write().await = publication;
        assert!(store::sqlite::migrate(&directory).unwrap());
        runtime::refresh_catalog(&legacy, &fixture.0, &mut publication, &mut None).await;
        assert!(fixture.0.catalog.read().await.is_none());
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let refs = vec![first.to_token(), second.to_token()];
        for (token, wanted, omitted) in [(&alice, &refs[1], &refs[0]), (&bob, &refs[0], &refs[1])] {
            let body = json!({"references":refs,"omit_hidden":true,"format":"wav"}).to_string();
            let (status, value, _) = http(
                address,
                "POST",
                "/api/me/v1/exports/plan",
                Some(token),
                &body,
            );
            assert_eq!(status, 200, "{value}");
            assert_eq!(value["items"].as_array().unwrap().len(), 1);
            assert_eq!(value["items"][0]["reference"], *wanted);
            assert_eq!(value["omitted_references"], json!([omitted]));
        }
        // Legacy explicit-original clients keep their advertised response contract.
        let (status, legacy, _) = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&alice),
            &json!({"references":refs}).to_string(),
        );
        assert_eq!(status, 200, "{legacy}");
        assert_eq!(legacy["items"].as_array().unwrap().len(), 2);
        let stamp = legacy["items"][1]["stamp"].as_str().unwrap();
        let visible_path = format!("/api/me/v1/exports/original?ref={}&stamp={}&omit_hidden=true", crate::test_support::encoded(&refs[1]), crate::test_support::encoded(stamp));
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        write!(stream, "GET {visible_path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {alice}\r\nConnection: close\r\n\r\n").unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        assert!(bytes.starts_with(b"HTTP/1.1 200"));
        let body = bytes.windows(4).position(|part| part == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&bytes[body..], std::fs::read(&second.key).unwrap());
        data.entry(&alice_id, &second, 2).album_hidden = true;
        user::save(&data, &user::user_path(&directory)).unwrap();
        let path = format!(
            "/api/me/v1/exports/original?ref={}&stamp={}&omit_hidden=true",
            crate::test_support::encoded(&refs[1]),
            crate::test_support::encoded(stamp)
        );
        let (status, _, _) = http(address, "GET", &path, Some(&alice), "");
        assert_eq!(status, 409, "a preview cannot bypass a later uncheck");
        let (status, empty, _) = http(
            address,
            "POST",
            "/api/me/v1/exports/plan",
            Some(&alice),
            &json!({"references":refs,"omit_hidden":true}).to_string(),
        );
        assert_eq!(status, 200, "{empty}");
        assert_eq!(empty["items"], json!([]));
        assert_eq!(empty["omitted_references"], json!(refs));
    })
    .await
    .unwrap();
    if sqlite {
        assert!(fixture.0.catalog.read().await.is_none());
    }
    server.abort();
}
