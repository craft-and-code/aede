use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http};
use crate::playback_test_support::install_wav;
use crate::test_support::{encoded, start_server, test_runtime};
#[test]
fn legacy_decoder_waveform_is_recomputed_without_deleting_the_old_artifact() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16000).await;
        let reference = EntityRef::parse_token(&track.reference).unwrap();
        let source = {
            let catalog = fixture.0.catalog.read().await;
            source_from_catalog(catalog.as_ref().unwrap(), &reference).unwrap()
        };
        // Reproduce the persisted pre-correction key, independently of the current key.
        let mut hash = DefaultHasher::new();
        (
            source.reference.to_token(),
            &source.path,
            source.file.size,
            source.file.mtime,
            source.mtime_subseconds,
        )
            .hash(&mut hash);
        let legacy = fixture
            .0
            .data_dir
            .join("waveforms")
            .join(format!("v1-{:016x}.json", hash.finish()));
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let bytes = serde_json::to_vec(&View {
            reference: track.reference.clone(),
            duration_ms: 1,
            sample_rate: 16000,
            bucket_frames: 256,
            peaks: vec![0.5],
        })
        .unwrap();
        fs::write(&legacy, &bytes).unwrap();
        let previous = legacy.parent().unwrap().join(format!(
            "v1-{}-{:016x}.json",
            aede_core::PCM_DECODER_PROVENANCE,
            hash.finish()
        ));
        fs::write(&previous, &bytes).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let result = http(
            address,
            "GET",
            &format!("/api/v1/waveform?ref={}", encoded(&track.reference)),
            Some(ADMIN_TOKEN),
            "",
        );
        assert_eq!(result.0, 200);
        assert_eq!(result.1["duration_ms"], 2000);
        assert_eq!(fs::read(legacy).unwrap(), bytes);
        assert_eq!(fs::read(previous).unwrap(), bytes);
        server.abort();
    });
}
#[test]
fn waveform_cache_reuses_complete_source_data_and_refuses_changed_audio() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16000).await;
        let original = fs::read(&track.path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let path = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let first = http(address, "GET", &path, Some(ADMIN_TOKEN), "");
        assert_eq!(first.0, 200);
        let first: View = serde_json::from_value(first.1).unwrap();
        assert_eq!(first.duration_ms, 2000);
        assert!(valid(&first));
        let cache = fs::read_dir(fixture.0.data_dir.join("waveforms"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let before = fs::metadata(&cache).unwrap().modified().unwrap();
        let legacy = store::catalog_path(&fixture.0.data_dir);
        let mut known = runtime::storage_stamp(&legacy);
        {
            let _lock = StoreLock::acquire(&fixture.0.data_dir).unwrap();
            assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
        }
        runtime::refresh_catalog(&legacy, &fixture.0, &mut known, &mut None).await;
        assert!(fixture.0.catalog.read().await.is_none());
        let second = http(address, "GET", &path, Some(ADMIN_TOKEN), "");
        assert_eq!(second.0, 200, "{}", second.1);
        assert!(fixture.0.catalog.read().await.is_none());
        assert_eq!(second.1["duration_ms"], 2000);
        assert_eq!(fs::metadata(&cache).unwrap().modified().unwrap(), before);
        assert_eq!(fs::read(&track.path).unwrap(), original);
        fs::write(&track.path, [original.as_slice(), &[0]].concat()).unwrap();
        assert_eq!(http(address, "GET", &path, Some(ADMIN_TOKEN), "").0, 409);
        assert_eq!(
            http(
                address,
                "GET",
                "/api/v1/waveform?ref=release:one",
                Some(ADMIN_TOKEN),
                ""
            )
            .0,
            400
        );
        server.abort();
    });
}
#[test]
fn waveform_cache_rejects_truncated_peak_coverage_without_replacing_the_artifact() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16_001).await;
        let original = fs::read(&track.path).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let request = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let (status, complete, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");
        assert_eq!(status, 200, "{complete}");
        assert_eq!(complete["duration_ms"], 2000);
        assert_eq!(complete["sample_rate"], 8000);
        assert_eq!(complete["bucket_frames"], 256);
        assert_eq!(complete["peaks"].as_array().unwrap().len(), 63);
        let cache = fs::read_dir(fixture.0.data_dir.join("waveforms"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut truncated = complete.clone();
        truncated["peaks"].as_array_mut().unwrap().truncate(1);
        let retained = serde_json::to_vec(&truncated).unwrap();
        fs::write(&cache, &retained).unwrap();
        let mut failures = Vec::new();
        for sqlite in [false, true] {
            if sqlite {
                let legacy = store::catalog_path(&fixture.0.data_dir);
                let mut known = runtime::storage_stamp(&legacy);
                {
                    let _lock = StoreLock::acquire(&fixture.0.data_dir).unwrap();
                    assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
                }
                runtime::refresh_catalog(&legacy, &fixture.0, &mut known, &mut None).await;
                assert!(fixture.0.catalog.read().await.is_none());
            }
            let (status, actual, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");
            assert_eq!(status, 200, "sqlite={sqlite}: {actual}");
            if actual != complete {
                failures.push(format!(
                    "sqlite={sqlite}: {} peaks for {}ms, expected the complete {} buckets",
                    actual["peaks"].as_array().unwrap().len(),
                    actual["duration_ms"],
                    complete["peaks"].as_array().unwrap().len()
                ));
            }
            assert_eq!(
                fs::read(&cache).unwrap(),
                retained,
                "the corrupted artifact remains retained rather than overwritten"
            );
            assert_eq!(fs::read(&track.path).unwrap(), original);
            if sqlite {
                assert!(fixture.0.catalog.read().await.is_none());
            }
        }
        server.abort();
        let micro = Fixture::new();
        let track = install_wav(&micro, 1).await;
        let original = fs::read(&track.path).unwrap();
        let (address, server) = start_server(micro.0.clone()).await;
        let (status, body, _) = http(
            address,
            "GET",
            &format!("/api/v1/waveform?ref={}", encoded(&track.reference)),
            Some(ADMIN_TOKEN),
            "",
        );
        assert_eq!(status, 200, "{body}");
        let view: View = serde_json::from_value(body).unwrap();
        assert_eq!(view.duration_ms, 0);
        assert_eq!(view.sample_rate, 8000);
        assert_eq!(view.peaks.len(), 1);
        if !valid(&view) {
            failures.push(
                "the real nonempty submillisecond waveform must remain admissible in its cache"
                    .into(),
            );
        }
        assert_eq!(fs::read(&track.path).unwrap(), original);
        server.abort();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn waveform_cache_geometry_preserves_rounded_durations_and_the_source_frame_limit() {
    let view = |duration_ms, sample_rate, bucket_frames, count| View {
        reference: "track:geometry".into(),
        duration_ms,
        sample_rate,
        bucket_frames,
        peaks: vec![0.5; count],
    };
    let mut failures = Vec::new();
    for (name, value, expected) in [
        (
            "complete partial final bucket",
            view(2000, 8000, 256, 63),
            true,
        ),
        ("truncated coverage", view(2000, 8000, 256, 1), false),
        (
            "nonempty submillisecond source",
            view(0, 8000, 256, 1),
            true,
        ),
        (
            "fractional millisecond lower bound",
            view(1, 44100, 1, 45),
            true,
        ),
        ("frame below rounded duration", view(1, 44100, 1, 44), false),
        (
            "before bucket coalescence",
            view(65_535, 8000, 256, 2048),
            true,
        ),
        ("at bucket coalescence", view(65_536, 8000, 512, 1024), true),
        (
            "partial bucket after coalescence",
            view(65_536, 8000, 512, 1025),
            true,
        ),
        (
            "exact one day",
            view(86_400_000, 8000, 1_000_000, 692),
            true,
        ),
        (
            "over one day hidden by rounding",
            view(86_400_000, 8000, 691_200_000, 2),
            false,
        ),
        (
            "duration beyond one day",
            view(86_400_001, 8000, 1_000_000, 692),
            false,
        ),
        (
            "bucket product exceeds u64",
            view(2000, 8000, u64::MAX, 2048),
            false,
        ),
        ("zero bucket width", view(2000, 8000, 0, 63), false),
        ("no source buckets", view(2000, 8000, 256, 0), false),
    ] {
        if valid(&value) != expected {
            failures.push(format!("{name}: expected cache admissibility={expected}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
