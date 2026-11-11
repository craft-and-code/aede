use super::*;
use crate::accounts_test_support::{Fixture, login};
use crate::playback_test_support::{ServerFrame, upgraded_socket};
use crate::test_support::{start_server, test_runtime};

async fn mixed_album(fixture: &Fixture) -> (Vec<String>, Vec<PathBuf>) {
    let (references, paths) = super::super::normalization_tests::album(fixture).await;
    let mut data = Vec::with_capacity(48_000 * 8);
    for frame in 0..48_000 {
        let sine = (std::f32::consts::TAU * 1000. * frame as f32 / 48_000.).sin();
        // FL/FR cancel FC; each surround pair cancels. LFE is absent from listening stereo.
        for gain in [
            0.04,
            0.04,
            -0.04 * std::f32::consts::SQRT_2,
            0.8,
            0.08,
            -0.08,
            -0.08,
            0.08,
        ] {
            data.push((sine * gain * 32_767.) as i16);
        }
    }
    let mut wave = b"RIFF".to_vec();
    wave.extend((60 + data.len() as u32 * 2).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(40_u32.to_le_bytes());
    wave.extend(0xfffe_u16.to_le_bytes());
    wave.extend(8_u16.to_le_bytes());
    wave.extend(48_000_u32.to_le_bytes());
    wave.extend((48_000_u32 * 16).to_le_bytes());
    wave.extend(16_u16.to_le_bytes());
    wave.extend(16_u16.to_le_bytes());
    wave.extend(22_u16.to_le_bytes());
    wave.extend(16_u16.to_le_bytes());
    wave.extend(0x63f_u32.to_le_bytes());
    wave.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    wave.extend(b"data");
    wave.extend((data.len() as u32 * 2).to_le_bytes());
    wave.extend(data.into_iter().flat_map(i16::to_le_bytes));
    std::fs::write(&paths[1], wave).unwrap();

    let mut guard = fixture.0.catalog.write().await;
    let catalog = guard.as_mut().unwrap();
    for (index, path) in paths.iter().enumerate() {
        let metadata = std::fs::metadata(path).unwrap();
        let file = &mut catalog.files[index];
        file.size = metadata.len();
        file.mtime = clock::mtime_seconds(&metadata);
        file.properties.channels = Some(if index == 0 { 1 } else { 8 });
        file.properties.sample_rate = Some(48_000);
        catalog
            .file_mtime_subseconds
            .insert(file.path.clone(), clock::mtime_subseconds(&metadata));
    }
    catalog.analyses.clear();
    store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    (references, paths)
}

fn request(reference: &str, prepare: bool) -> serde_json::Value {
    let mut value = serde_json::json!({
        "type":"start", "track":reference, "client_dsp":true, "native_channels":true, "interactive":true,
        "normalize":if prepare { "album" } else { "off" }
    });
    if prepare {
        value["prepare_album_normalization"] = serde_json::json!(true);
    }
    value
}

fn receive(
    address: std::net::SocketAddr,
    token: &str,
    start: serde_json::Value,
) -> (serde_json::Value, Vec<f32>) {
    let mut socket = upgraded_socket(address, token);
    socket.send_text(&start.to_string());
    let mut format = None;
    let mut samples = Vec::new();
    let mut eof = false;
    loop {
        match socket.next() {
            ServerFrame::Binary(bytes) => {
                let channels = format
                    .as_ref()
                    .and_then(|f: &serde_json::Value| f["channels"].as_u64())
                    .unwrap();
                assert_eq!(bytes.len() % (channels as usize * 4), 0);
                samples.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|sample| f32::from_le_bytes(*sample)),
                );
                socket.send_text(
                    &serde_json::json!({"type":"ack", "epoch":0, "frames":samples.len() as u64 / channels})
                        .to_string(),
                );
            }
            ServerFrame::Text(frame) => match frame["type"].as_str().unwrap() {
                "preparing" => {
                    assert!(format.is_none());
                    assert_eq!(frame["stage"], "album_normalization");
                }
                "format" => {
                    assert!(format.is_none());
                    format = Some(frame);
                }
                "eof" => {
                    let channels = format.as_ref().unwrap()["channels"].as_u64().unwrap();
                    assert_eq!(frame["frames"], samples.len() as u64 / channels);
                    eof = true;
                }
                "error" => panic!("{frame}"),
                _ => {}
            },
            ServerFrame::Close => break,
        }
    }
    assert!(eof);
    (format.unwrap(), samples)
}

fn gain_db(actual: &[f32], original: &[f32]) -> f32 {
    assert_eq!(actual.len(), original.len());
    let energy = |samples: &[f32]| {
        samples
            .iter()
            .map(|&sample| f64::from(sample).powi(2))
            .sum::<f64>()
    };
    (10. * (energy(actual) / energy(original)).log10()) as f32
}

async fn install_proof(
    fixture: &Fixture,
    paths: &[PathBuf],
    proof: &serde_json::Value,
    raw_peaks: bool,
) {
    let mut guard = fixture.0.catalog.write().await;
    let catalog = guard.as_mut().unwrap();
    catalog.analyses = paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let identity = aede_core::playback::loudness::identity(path).unwrap();
            let mut source = aede_core::json::Json::obj();
            source.set("format", "WAV".into());
            source.set("channels", (if index == 0 { 1_u64 } else { 8_u64 }).into());
            source.set("declared_bits", 16_u64.into());
            source.set(
                "decoder_provenance",
                aede_core::PCM_DECODER_PROVENANCE.into(),
            );
            if index == 0 {
                source.set(
                    "album_loudness",
                    aede_core::json::parse(&proof.to_string()).unwrap(),
                );
            }
            let peak = if index == 0 { 0.025_f64 } else { 0.8_f64 };
            aede_core::analysis::FileAnalysis {
                path: identity.path,
                source: "flaccompagnon".into(),
                size_bytes: identity.size,
                modified_unix: identity.mtime,
                peak_dbfs: raw_peaks.then_some(20. * peak.log10()),
                true_peak_dbtp: raw_peaks.then_some(20. * peak.log10()),
                source_data: Some(source),
                ..Default::default()
            }
        })
        .collect();
    store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
}

#[test]
fn mixed_album_uses_listening_loudness_and_separate_complete_native_peak_evidence() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = mixed_album(&fixture).await;
        let programme = aede_audio::loudness::ProgrammeCache::default().measure(&paths, || Ok(())).unwrap();
        let measurement = programme.measurement().unwrap();
        let requested_gain = -18. - measurement.integrated_lufs;
        assert!(requested_gain > 6.);
        assert!(measurement.true_peak.unwrap() < 0.03, "the listening downmix cannot establish the 0.8 native LFE peak");
        let proof = programme.report(aede_core::PCM_DECODER_PROVENANCE, || Ok(())).unwrap();
        let cache_path = aede_core::conclusions::conclusions_path(&fixture.0.data_dir);
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let originals: Vec<_> = references.iter().map(|reference| receive(address, &token, request(reference, false)).1).collect();

        for (index, reference) in references.iter().enumerate() {
            let (format, pcm) = receive(address, &token, request(reference, true));
            assert_eq!(format["channels"], if index == 0 { 1 } else { 8 });
            if index == 1 { assert_eq!(format["channel_mask"], 0x63f); }
            assert!(format["pcm_peak"].is_null());
            assert_eq!(format["album_normalization"]["reference"], "listening_stereo");
            assert_eq!(format["album_normalization"]["peak_scope"], "unknown_original_programme");
            assert_eq!(format["album_normalization"]["peak_measured"], false);
            assert!(format["album_normalization"]["applied_gain_db"].as_f64().unwrap().abs() < 0.001);
            assert!(gain_db(&pcm, &originals[index]).abs() < 0.001, "unknown native peak bounds both members' common boost");
        }
        let cache = aede_core::conclusions::load(&cache_path).unwrap().unwrap();
        assert_eq!(cache.loudness_programmes.len(), 1);
        let cached = cache.loudness_programmes[0].measurement.unwrap();
        assert!((cached.integrated_lufs - measurement.integrated_lufs).abs() < 0.001);
        assert!((cached.true_peak.unwrap() - measurement.true_peak.unwrap()).abs() < 0.0001);

        std::fs::remove_file(&cache_path).unwrap();
        install_proof(&fixture, &paths, &proof, false).await;
        let (format, pcm) = receive(address, &token, request(&references[1], true));
        assert_eq!(format["album_normalization"]["source"], "FlacCompagnon album");
        assert_eq!(format["album_normalization"]["peak_scope"], "unknown_original_programme");
        assert!(format["pcm_peak"].is_null());
        assert!(gain_db(&pcm, &originals[1]).abs() < 0.001);
        assert!(!cache_path.exists(), "current complete FC proof precedes fallback measurement even with a multichannel member");

        install_proof(&fixture, &paths, &proof, true).await;
        let expected_gain = aede_dsp::gain_with_headroom_db(requested_gain, Some(0.8)).unwrap();
        assert!(expected_gain > 0. && expected_gain < requested_gain);
        for (index, reference) in references.iter().enumerate() {
            let (format, pcm) = receive(address, &token, request(reference, true));
            assert_eq!(format["album_normalization"]["peak_scope"], "original_programme");
            assert_eq!(format["album_normalization"]["peak_measured"], true);
            assert!((format["album_normalization"]["applied_gain_db"].as_f64().unwrap() - f64::from(expected_gain)).abs() < 0.001);
            assert!((format["pcm_peak"].as_f64().unwrap() - 1.).abs() < 0.001, "native format must use the raw 0.8 programme peak after its bounded gain");
            assert!((gain_db(&pcm, &originals[index]) - expected_gain).abs() < 0.001, "both layouts retain the same native album gain");
        }
        assert!(!cache_path.exists());
        server.abort();
    });
}
