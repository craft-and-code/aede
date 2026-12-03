use super::test_support::*;
use super::*;
use crate::accounts_test_support::Fixture;

#[test]
fn shutdown_during_subsonic_authentication_cannot_publish_original_audio() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut published = Vec::new();
        for method in ["stream", "download"] {
            let fixture = Fixture::new();
            crate::playback_test_support::install_wav(&fixture, 400).await;
            let token = key(&fixture, "alice");
            let id = opaque_id(
                fixture.0.catalog.read().await.as_ref().unwrap(),
                EntityKind::Track,
                0,
            )
            .unwrap();
            let parameters = Parameters::from_pairs(&[
                ("apiKey", &token),
                ("v", "1.16.1"),
                ("c", "fixture"),
                ("id", &id),
            ]);
            let _observer = fixture.0.shutdown.subscribe();
            let (release, worker) = crate::test_support::hold_blocking_worker().await;
            let mut transfer = Box::pin(execute(
                fixture.0.clone(),
                method,
                parameters,
                HeaderMap::new(),
            ));
            std::future::poll_fn(|context| {
                assert!(transfer.as_mut().poll(context).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            fixture.0.shutdown.send(()).unwrap();
            drop(release);
            worker.await.unwrap();
            match transfer.await {
                Ok(Answer::Binary(response)) => {
                    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
                        .await
                        .unwrap();
                    published.push((method, bytes.len()));
                }
                Ok(Answer::Protocol(_)) => {
                    panic!("a stream must not return a successful metadata payload")
                }
                Err(_) => {}
            }
            assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
        }
        assert!(
            published.is_empty(),
            "Subsonic admitted audio after shutdown: {published:?}"
        );
    });
}

#[test]
fn discovery_is_public_even_with_bad_credentials_and_authentication_is_protocol_scoped() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let token = key(&fixture, "alice");
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let discovery = json_request(
        address,
        "/rest/getOpenSubsonicExtensions.view?f=json&apiKey=invalid",
    );
    assert_eq!(
        discovery["subsonic-response"]["openSubsonicExtensions"][0]["name"],
        "apiKeyAuthentication"
    );
    for _ in 0..8 {
        let value = json_request(
            address,
            &format!("/rest/ping.view?apiKey={token}&v=1.16.1&c=test&f=json"),
        );
        assert_eq!(value["subsonic-response"]["status"], "ok");
    }
    for (query, code) in [("u=alice&p=x", 42), ("u=alice&t=abc&s=salt", 41)] {
        let value = json_request(
            address,
            &format!("/rest/ping?{query}&v=1.16.1&c=test&f=json"),
        );
        assert_eq!(value["subsonic-response"]["error"]["code"], code);
    }
    let conflict = json_request(
        address,
        &format!("/rest/ping?apiKey={token}&u=alice&v=1.16.1&c=test&f=json"),
    );
    assert_eq!(conflict["subsonic-response"]["error"]["code"], 43);
    let (status, _, _) = request(
        address,
        "GET",
        "/api/v1/library",
        &format!("Authorization: Bearer {token}\r\n"),
        "",
    );
    assert_eq!(status, 401);
    let mut accounts = fixture.accounts();
    accounts
        .revoke_api_key("alice", token.split_once('.').unwrap().0)
        .unwrap();
    aede_core::accounts::save(
        &accounts,
        &aede_core::accounts::accounts_path(&fixture.0.data_dir),
    )
    .unwrap();
    let revoked = json_request(
        address,
        &format!("/rest/ping?apiKey={token}&v=1.16.1&c=test&f=json"),
    );
    assert_eq!(revoked["subsonic-response"]["error"]["code"], 44);
    std::fs::write(
        aede_core::accounts::accounts_path(&fixture.0.data_dir),
        "corrupt",
    )
    .unwrap();
    let public = json_request(address, "/rest/getOpenSubsonicExtensions?f=json");
    assert_eq!(public["subsonic-response"]["status"], "ok");
    server.abort();
}

#[test]
fn form_post_xml_json_and_unsupported_operations_obey_the_adapter_contract() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let token = key(&fixture, "alice");
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let body = format!("apiKey={token}&v=1.16.1&c=test&f=json&query=&songCount=1");
    let (status, _, body) = request(
        address,
        "POST",
        "/rest/search3.view",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        &body,
    );
    assert_eq!(status, 200);
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        value["subsonic-response"]["searchResult3"]["song"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{value}"
    );
    let path = format!(
        "/rest/getSong?apiKey={token}&v=1.16.1&c=test&id={}",
        opaque_id(
            fixture.0.catalog.try_read().unwrap().as_ref().unwrap(),
            EntityKind::Track,
            0
        )
        .unwrap()
    );
    let (_, headers, xml) = request(address, "GET", &path, "", "");
    let xml = String::from_utf8(xml).unwrap();
    assert!(headers.to_ascii_lowercase().contains("application/xml"));
    assert!(xml.contains("<song "));
    assert!(!xml.contains("/music/"));
    for endpoint in ["scrobble", "createUser", "startScan", "getCoverArt"] {
        let value = json_request(
            address,
            &format!("/rest/{endpoint}?apiKey={token}&v=1.16.1&c=test&f=json"),
        );
        assert_eq!(value["subsonic-response"]["status"], "failed");
    }
    let other = json_request(
        address,
        &format!("/rest/getUser?apiKey={token}&v=1.16.1&c=test&f=json&username=bob"),
    );
    assert_eq!(other["subsonic-response"]["error"]["code"], 50);
    let protected = format!("/rest/ping?apiKey={token}&v=1.16.1&c=test&f=json");
    for header in [
        "Origin: http://foreign.invalid\r\n",
        "Host: foreign.invalid\r\n",
    ] {
        let (status, _, _) = request(address, "GET", &protected, header, "");
        assert_eq!(status, 403);
    }
    let permit = fixture
        .0
        .inspection_slots
        .clone()
        .try_acquire_many_owned(2)
        .unwrap();
    let busy = json_request(
        address,
        &format!("/rest/getArtists?apiKey={token}&v=1.16.1&c=test&f=json"),
    );
    assert_eq!(busy["subsonic-response"]["status"], "failed");
    let cheap = json_request(address, &protected);
    assert_eq!(cheap["subsonic-response"]["status"], "ok");
    drop(permit);
    server.abort();
}

#[test]
fn original_audio_ranges_and_auditor_rules_preserve_bytes_without_recording_a_play() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let installed = runtime.block_on(crate::playback_test_support::install_wav(&fixture, 800));
    let original = std::fs::read(&installed.path).unwrap();
    let token = key(&fixture, "alice");
    let auditor = key(&fixture, "auditor");
    let id = opaque_id(
        fixture.0.catalog.try_read().unwrap().as_ref().unwrap(),
        EntityKind::Track,
        0,
    )
    .unwrap();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let path = format!("/rest/stream?apiKey={token}&v=1.16.1&c=test&id={id}&format=raw");
    let automatic = path.replace("&format=raw", "");
    let (status, _, bytes) = request(address, "GET", &automatic, "", "");
    assert_eq!(status, 200);
    assert_eq!(
        bytes, original,
        "Without DSP must bypass rendition preparation"
    );
    let (status, _, wav) = request(address, "GET", &format!("{automatic}&format=wav"), "", "");
    assert_eq!(status, 200);
    assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 24);
    assert_ne!(wav, original);

    let (status, headers, bytes) = request(address, "GET", &path, "", "");
    assert_eq!(status, 200);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-type: audio/wav")
    );
    assert_eq!(bytes, original);
    let (status, headers, bytes) = request(address, "GET", &path, "Range: bytes=7-35\r\n", "");
    assert_eq!(status, 206);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-range: bytes 7-35/1644")
    );
    assert_eq!(bytes, original[7..36]);
    let form = format!("apiKey={token}&v=1.16.1&c=test&id={id}");
    let (status, headers, bytes) = request(
        address,
        "POST",
        "/rest/download.view",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        &form,
    );
    assert_eq!(status, 200);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-disposition: attachment; filename=\"audio.wav\"")
    );
    assert_eq!(bytes, original);
    let (status, _, bytes) = request(
        address,
        "GET",
        &path,
        "Range: bytes=7-35\r\nIf-Range: \"unknown\"\r\n",
        "",
    );
    assert_eq!(status, 200);
    assert_eq!(bytes, original);
    let (status, headers, bytes) = request(address, "GET", &path, "Range: bytes=99999-\r\n", "");
    assert_eq!(status, 416);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-range: bytes */1644")
    );
    assert!(bytes.is_empty());
    let response = json_request(
        address,
        &format!("/rest/stream?apiKey={auditor}&v=1.16.1&c=test&id={id}&f=json"),
    );
    assert_eq!(response["subsonic-response"]["error"]["code"], 50);
    let unsupported = json_request(address, &format!("{path}&maxBitRate=128&f=json"));
    assert_eq!(unsupported["subsonic-response"]["status"], "failed");
    assert_eq!(std::fs::read(&installed.path).unwrap(), original);
    assert!(
        aede_core::user::load(&aede_core::user::user_path(&fixture.0.data_dir))
            .unwrap()
            .is_none()
    );
    server.abort();
}

#[test]
fn revocation_stops_an_unconsumed_original_transfer_and_discards_buffered_bytes() {
    let runtime = crate::test_support::test_runtime();
    runtime.block_on(async {
        let fixture = Fixture::new();
        let installed = crate::playback_test_support::install_wav(&fixture, 100_000).await;
        let token = key(&fixture, "alice");
        let params = Parameters::from_pairs(&[("apiKey", &token)]);
        let identity = authentication::authenticate(&fixture.0, &params)
            .await
            .unwrap();
        let track = EntityRef::parse_token(&installed.reference).unwrap();
        let response = media::response(fixture.0.clone(), identity, track, HeaderMap::new(), false)
            .await
            .unwrap();
        let mut accounts = fixture.accounts();
        accounts
            .revoke_api_key("alice", token.split_once('.').unwrap().0)
            .unwrap();
        aede_core::accounts::save(
            &accounts,
            &aede_core::accounts::accounts_path(&fixture.0.data_dir),
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(to_bytes(response.into_body(), usize::MAX).await.is_err());
        assert!(
            aede_core::user::load(&aede_core::user::user_path(&fixture.0.data_dir))
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn default_subsonic_stream_uses_only_its_accounts_dsp_and_ranges_the_rendered_wav() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let installed = runtime.block_on(crate::playback_test_support::install_wav_at_rate(
        &fixture, 800, 1, 44100,
    ));
    let original = std::fs::read(&installed.path).unwrap();
    let token = key(&fixture, "alice");
    let accounts = fixture.accounts();
    let mut personal = aede_core::user::UserData::default();
    for (name, preamp) in [("alice", -6), ("operator", -12)] {
        personal.client_preferences.push(aede_core::user::ClientPreference {
            owner:accounts.find(name).unwrap().id.clone(),
            key:"phemios.audio.v1".into(),
            value:serde_json::json!({"policy":"dsp","dsp":{"normalize":"off","bass":0,"treble":0,"preamp":preamp}}).to_string(),
        });
    }
    aede_core::user::save(&personal, &aede_core::user::user_path(&fixture.0.data_dir)).unwrap();
    let id = opaque_id(
        fixture.0.catalog.try_read().unwrap().as_ref().unwrap(),
        EntityKind::Track,
        0,
    )
    .unwrap();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let path = format!("/rest/stream?apiKey={token}&v=1.16.1&c=test&id={id}");
    let (status, headers, bytes) = request(address, "GET", &path, "", "");
    let encoded = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("x-aede-audio-chain")
                .then(|| value.trim())
        })
        .expect("stream must expose actual preparation evidence");
    let evidence: serde_json::Value = serde_json::from_str(encoded).unwrap();
    assert_eq!(evidence["precision"], 64);
    assert_eq!(evidence["scope"], "prepared_pcm");
    assert_eq!(evidence["input"]["rate"], 44100);
    assert_eq!(
        evidence["effects"],
        serde_json::json!(["gain", "channel_mapping"])
    );
    assert!(evidence.get("live").is_none());
    assert_eq!(
        status,
        200,
        "{headers}: {}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-type: audio/wav")
    );
    assert_ne!(bytes, original);
    assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 24);
    let frame = 100;
    let from = 44 + frame * 2;
    let input = i16::from_le_bytes(original[from..from + 2].try_into().unwrap()) as f64 / 32768.;
    let at = 44 + frame * 6;
    let output =
        i32::from_le_bytes([0, bytes[at], bytes[at + 1], bytes[at + 2]]) as f64 / 2147483648.;
    assert!((output - input * 10f64.powf(-6. / 20.)).abs() < 2e-7);
    let (status, headers, part) = request(address, "GET", &path, "Range: bytes=44-85\r\n", "");
    assert_eq!(status, 206);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains(&format!("content-range: bytes 44-85/{}", bytes.len()))
    );
    assert_eq!(part, bytes[44..86]);
    let (_, _, raw) = request(address, "GET", &format!("{path}&format=raw"), "", "");
    assert_eq!(raw, original);
    let (_, _, download) = request(
        address,
        "GET",
        &path.replace("/stream?", "/download?"),
        "",
        "",
    );
    assert_eq!(download, original);
    assert_eq!(std::fs::read(&installed.path).unwrap(), original);
    server.abort();
}
