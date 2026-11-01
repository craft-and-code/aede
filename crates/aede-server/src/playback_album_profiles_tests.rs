use super::*;
#[tokio::test]
async fn source_corrections_follow_the_current_owner_and_explicit_processing_intent() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let accounts = fixture.accounts();
    let (alice, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("alice").unwrap()).unwrap();
    let (bob, _) =
        auth::start_session(&fixture.0, &accounts, accounts.find("bob").unwrap()).unwrap();
    {
        let mut held = fixture.0.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        let paths: Vec<_> = catalog.files.iter().map(|file| file.path.clone()).collect();
        for path in paths {
            catalog.file_mtime_subseconds.insert(path, 0);
        }
    }
    let catalog = fixture.0.catalog.read().await.clone().unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut base = aede_audio::playback::PlaybackProfile::neutral();
    base.preamp = -3.;
    let mut data = UserData::default();
    data.entry(&alice.owner, &album, 1).album_dsp =
        Some(Arc::new(user::AlbumProfile::from_profile(&base).unwrap()));
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let start=Start::parse(&serde_json::json!({"type":"start","track":reference.to_token(),"interactive":true,"normalize":"off","album_dsp":"client"}).to_string()).unwrap();
    let (captured, _) = sources(&fixture.0, std::slice::from_ref(&reference), &alice, &start)
        .await
        .unwrap();
    assert_eq!(captured[0].album_dsp.as_ref().unwrap().preamp_db(), -3.);
    let (other, _) = sources(&fixture.0, std::slice::from_ref(&reference), &bob, &start)
        .await
        .unwrap();
    assert!(other[0].album_dsp.is_none());
    let bypass=Start::parse(&serde_json::json!({"type":"start","track":reference.to_token(),"interactive":true,"normalize":"off"}).to_string()).unwrap();
    assert!(
        sources(
            &fixture.0,
            std::slice::from_ref(&reference),
            &alice,
            &bypass
        )
        .await
        .unwrap()
        .0[0]
            .album_dsp
            .is_none()
    );
    data.entry(&alice.owner, &album, 2).album_dsp = None;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    assert!(
        sources(&fixture.0, std::slice::from_ref(&reference), &alice, &start)
            .await
            .unwrap()
            .0[0]
            .album_dsp
            .is_none()
    );
    assert!(captured[0].album_dsp.is_some());
}

#[tokio::test]
async fn client_delivery_preserves_wire_pcm_and_server_delivery_applies_album_gain_once() {
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = crate::playback_test_support::install_stereo_wav(&fixture, 4000).await;
    let original = std::fs::read(&installed.path).unwrap();
    let reference = EntityRef::parse_token(&installed.reference).unwrap();
    let (sources, catalog) = current_sources(&fixture.0, std::slice::from_ref(&reference))
        .await
        .unwrap();
    let mut profile = aede_audio::playback::PlaybackProfile::neutral();
    profile.preamp = -6.;
    let album = Arc::new(user::AlbumProfile::from_profile(&profile).unwrap());
    let render = |delivery: &str, correction: bool, target: f32| {
        let mut sources = sources.clone();
        if correction {
            sources[0].album_dsp = Some(album.clone());
        }
        let start=Start::parse(&serde_json::json!({"type":"start","track":installed.reference,"normalize":"off","interactive":true,"album_dsp":delivery}).to_string()).unwrap();
        let mut config = settings(catalog.clone(), fixture.0.data_dir.clone(), &start);
        config.target_lufs = target;
        configure(&mut config, &sources);
        let (mut receiver, worker) =
            spawn_producer(sources, config, Arc::new(AtomicBool::new(false)));
        async move {
            let mut samples = Vec::new();
            let mut format = None;
            while let Some(event) = receiver.recv().await {
                match event {
                    ProducerEvent::Format(value) => format = Some(value),
                    ProducerEvent::Audio { bytes, .. } => samples.extend(
                        bytes
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b)),
                    ),
                    ProducerEvent::Error(failure) => panic!("{failure:?}"),
                    _ => {}
                }
            }
            worker.await.unwrap();
            (format.unwrap(), samples)
        }
    };
    let (legacy, baseline) = render("off", false, -18.).await;
    let (empty, unchanged) = render("client", false, -18.).await;
    assert_eq!(baseline, unchanged);
    assert!(legacy.client_dsp.is_none());
    assert!(empty.client_dsp.is_none());
    let (client, wire) = render("client", true, -18.).await;
    assert_eq!(wire, baseline);
    assert_eq!(client.client_dsp, Some(true));
    assert_eq!(client.album_dsp, Some(album.document()));
    let (server, processed) = render("server", true, -18.).await;
    assert!(server.album_dsp.is_none());
    assert!(server.client_dsp.is_none());
    assert_eq!(processed.len(), baseline.len());
    let scale = 10_f32.powf(-6. / 20.);
    assert!(
        processed
            .iter()
            .zip(&baseline)
            .all(|(actual, raw)| (*actual - *raw * scale).abs() < 0.000001)
    );
    let (_, without_measurement) = render("server", true, -23.).await;
    assert_eq!(
        without_measurement, processed,
        "an album offset is not loudness evidence"
    );
    assert_eq!(std::fs::read(&installed.path).unwrap(), original);
}

#[test]
fn original_dsd_and_integer_routes_refuse_album_correction_intent() {
    for route in [
        serde_json::json!({"dsd_output":"dop"}),
        serde_json::json!({"pcm_encoding":"s32le_v1"}),
    ] {
        let mut value = serde_json::json!({"type":"start","track":"track:/music/source.flac","interactive":true,"normalize":"off","album_dsp":"server"});
        value
            .as_object_mut()
            .unwrap()
            .extend(route.as_object().unwrap().clone());
        assert!(Start::parse(&value.to_string()).is_err());
    }
}
