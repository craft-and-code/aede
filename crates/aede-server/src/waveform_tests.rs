use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http};
use crate::playback_test_support::install_wav;
use crate::test_support::{encoded, start_server, test_runtime};

#[test]
fn a_decode_budget_refusal_expires_and_applies_only_to_the_same_revision() {
    let delays = RetryDelays::default();
    let now = Instant::now();
    delays.delay(11, now);
    assert!(delays.pending(11, now));
    assert!(!delays.pending(12, now));
    assert!(delays.pending(11, now + RetryDelays::DELAY - Duration::from_millis(1)));
    assert!(!delays.pending(11, now + RetryDelays::DELAY));
}

#[test]
#[cfg(unix)]
fn an_over_budget_revision_temporarily_refuses_the_same_http_request() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16_000).await;
        let reference = EntityRef::parse_token(&track.reference).unwrap();
        let source = {
            let catalog = fixture.0.catalog.read().await;
            source_from_catalog(catalog.as_ref().unwrap(), &reference).unwrap()
        };
        let revision = source_revision(&source).unwrap();
        fixture
            .0
            .waveform_retry_delays
            .delay(version(&source, &revision), Instant::now());
        let (address, server) = start_server(fixture.0.clone()).await;
        let path = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let (status, body, _) = http(address, "GET", &path, Some(ADMIN_TOKEN), "");
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "waveform_unavailable");
        assert!(!fixture.0.data_dir.join("waveforms").exists());
        server.abort();
    });
}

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
#[cfg(unix)]
fn waveform_cache_redecodes_a_replacement_with_the_same_size_and_mtime() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let request = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let get = || http(address, "GET", &request, Some(ADMIN_TOKEN), "");
        let (status, first, _) = get();
        assert_eq!(status, 200, "{first}");
        let cache_dir = fixture.0.data_dir.join("waveforms");
        let cached = fs::read_dir(&cache_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let retained = fs::read(&cached).unwrap();

        let mut bytes = fs::read(&track.path).unwrap();
        bytes[44..].fill(0);
        let metadata = fs::metadata(&track.path).unwrap();
        let replacement = track.path.with_extension("replacement.wav");
        fs::write(&replacement, bytes).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
            .unwrap();
        fs::rename(&replacement, &track.path).unwrap();
        let current = fs::metadata(&track.path).unwrap();
        assert_eq!(current.len(), metadata.len());
        assert_eq!(current.modified().unwrap(), metadata.modified().unwrap());

        let (status, second, _) = get();
        assert_eq!(status, 200, "{second}");
        let second: View = serde_json::from_value(second).unwrap();
        assert_eq!(second.duration_ms, 2_000);
        assert!(valid(&second));
        assert!(second.peaks.iter().all(|&peak| peak == 0.0));
        assert_eq!(fs::read(&cached).unwrap(), retained);
        assert_eq!(fs::read_dir(&cache_dir).unwrap().count(), 2);
        server.abort();
    });
}

#[test]
#[cfg(any(unix, windows))]
fn waveform_cache_redecodes_an_in_place_rewrite_with_restored_mtime() {
    test_runtime().block_on(async {
        use std::io::{Seek, SeekFrom, Write};

        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16_000).await;
        let (address, server) = start_server(fixture.0.clone()).await;
        let request = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let get = || http(address, "GET", &request, Some(ADMIN_TOKEN), "");
        let (status, first, _) = get();
        assert_eq!(status, 200, "{first}");
        let first: View = serde_json::from_value(first).unwrap();
        assert!(first.peaks.iter().any(|&peak| peak > 0.0));

        let original = fs::metadata(&track.path).unwrap();
        let modified = original.modified().unwrap();
        // Allow the Windows clock to advance since the initial write.
        #[cfg(windows)]
        std::thread::sleep(Duration::from_millis(32));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&track.path)
            .unwrap();
        file.seek(SeekFrom::Start(44)).unwrap();
        file.write_all(&[0; 32_000]).unwrap();
        drop(file);
        fs::OpenOptions::new()
            .write(true)
            .open(&track.path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let rewritten = fs::metadata(&track.path).unwrap();
        assert_eq!(rewritten.len(), original.len());
        assert_eq!(rewritten.modified().unwrap(), modified);
        #[cfg(windows)]
        assert_eq!(rewritten.created().unwrap(), original.created().unwrap());

        let (status, second, _) = get();
        assert_eq!(status, 200, "{second}");
        let second: View = serde_json::from_value(second).unwrap();
        assert_eq!(second.duration_ms, first.duration_ms);
        assert!(second.peaks.iter().all(|&peak| peak == 0.0));
        assert_eq!(
            fs::read_dir(fixture.0.data_dir.join("waveforms"))
                .unwrap()
                .count(),
            2
        );
        server.abort();
    });
}

#[test]
#[cfg(unix)]
fn relocated_waveform_cache_does_not_receive_new_entries_through_its_link() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16_001).await;
        let relocated = Fixture::new();
        let cache_dir = fixture.0.data_dir.join("waveforms");
        std::os::unix::fs::symlink(&relocated.0.data_dir, &cache_dir).unwrap();
        let before = fs::read_dir(&relocated.0.data_dir).unwrap().count();
        let (address, server) = start_server(fixture.0.clone()).await;
        let request = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let (status, body, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");

        assert_eq!(status, 200, "{body}");
        let view: View = serde_json::from_value(body).unwrap();
        assert_eq!(view.duration_ms, 2_000);
        assert!(valid(&view));
        assert_eq!(fs::read_dir(&relocated.0.data_dir).unwrap().count(), before);
        assert_eq!(fs::read_link(&cache_dir).unwrap(), relocated.0.data_dir);
        server.abort();
    });
}

#[test]
fn an_unavailable_cache_cannot_hide_a_verified_waveform() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16_001).await;
        let original = fs::read(&track.path).unwrap();
        let cache_dir = fixture.0.data_dir.join("waveforms");
        fs::write(&cache_dir, b"retained file").unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let path = format!("/api/v1/waveform?ref={}", encoded(&track.reference));

        let (status, body, _) = http(address, "GET", &path, Some(ADMIN_TOKEN), "");
        assert_eq!(status, 200, "{body}");
        let view: View = serde_json::from_value(body).unwrap();
        assert_eq!(view.reference, track.reference);
        assert_eq!(view.duration_ms, 2_000);
        assert_eq!(view.peaks.len(), 63);
        assert!(valid(&view));
        assert_eq!(fs::read(&cache_dir).unwrap(), b"retained file");
        assert_eq!(fs::read(&track.path).unwrap(), original);

        fs::write(&track.path, [original.as_slice(), &[0]].concat()).unwrap();
        assert_eq!(http(address, "GET", &path, Some(ADMIN_TOKEN), "").0, 409);
        server.abort();
    });
}

#[test]
fn cached_cue_waveforms_follow_current_boundaries_even_before_a_rescan() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let music = fixture.0.data_dir.join("cue-music");
        fs::create_dir(&music).unwrap();
        let audio = music.join("programme.ape");
        let original = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
        fs::write(&audio, original).unwrap();
        let cue = music.join("programme.cue");
        let sheet = concat!(
            "TITLE \"Example Edition\"\nPERFORMER \"Example Artist\"\nFILE \"programme.ape\" WAVE\n",
            "TRACK 01 AUDIO\nTITLE \"First\"\nINDEX 01 00:00:00\n",
            "TRACK 02 AUDIO\nTITLE \"Second\"\nINDEX 01 00:01:00\n",
        );
        fs::write(&cue, sheet).unwrap();
        let roots = [music];
        let (catalog, report) =
            aede_core::scan::scan(&roots, None, &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        let track = catalog
            .tracks
            .iter()
            .find(|track| track.image_member.as_deref() == Some("cue-track-01"))
            .unwrap();
        let reference = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
        let second_track = catalog
            .tracks
            .iter()
            .find(|track| track.image_member.as_deref() == Some("cue-track-02"))
            .unwrap();
        let second_reference = EntityRef::of(&catalog, EntityKind::Track, second_track.id)
            .unwrap()
            .to_token();
        let catalogue = store::catalog_path(&fixture.0.data_dir);
        store::save_catalog_only(&catalog, &catalogue).unwrap();
        *fixture.0.catalog.write().await = Some(catalog.clone());
        let (address, server) = start_server(fixture.0.clone()).await;
        let request = format!("/api/v1/waveform?ref={}", encoded(&reference.to_token()));
        let get = || http(address, "GET", &request, Some(ADMIN_TOKEN), "");
        let (status, mut first, _) = get();
        assert_eq!(status, 200, "{first}");
        assert_eq!(first["duration_ms"], 1000);
        let cache_dir = fixture.0.data_dir.join("waveforms");
        let cached = fs::read_dir(&cache_dir).unwrap().next().unwrap().unwrap().path();
        let peaks = first["peaks"].as_array_mut().unwrap();
        let marker = serde_json::json!(0.03125_f32);
        assert!(peaks.iter().any(|peak| peak != &marker));
        peaks.fill(marker);
        let retained = serde_json::to_vec(&first).unwrap();
        fs::write(&cached, &retained).unwrap();

        let retitled = sheet.replace("TITLE \"First\"", "TITLE \"Retitled\"");
        fs::write(&cue, &retitled).unwrap();
        let (status, reused, _) = get();
        assert_eq!(status, 200, "{reused}");
        assert_eq!(reused, first, "a title change must retain the cached envelope");
        fs::remove_file(&cue).unwrap();
        let (status, missing, _) = get();
        assert_eq!(status, 409, "{missing}");
        let moved = retitled.replace("INDEX 01 00:01:00", "INDEX 01 00:01:01");
        fs::write(&cue, &moved).unwrap();
        let (status, unavailable, _) = get();
        assert_eq!(status, 409, "{unavailable}");
        assert_eq!(unavailable["error"]["code"], "waveform_unavailable");
        let (status, uncached, _) = http(
            address,
            "GET",
            &format!("/api/v1/waveform?ref={}", encoded(&second_reference)),
            Some(ADMIN_TOKEN),
            "",
        );
        assert_eq!(status, 409, "{uncached}");
        assert_eq!(
            uncached["error"]["message"],
            "CUE source changed or unavailable; rescan first"
        );
        assert_eq!(fs::read(&cached).unwrap(), retained);

        let (rescanned, report) =
            aede_core::scan::scan(&roots, Some(&catalog), &Default::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{report:?}");
        assert!(reference.resolve(&rescanned).is_some());
        store::save_catalog_only(&rescanned, &catalogue).unwrap();
        *fixture.0.catalog.write().await = Some(rescanned);
        let (status, rebuilt, _) = get();
        assert_eq!(status, 200, "{rebuilt}");
        assert_eq!(rebuilt["duration_ms"], 1013);
        assert_eq!(fs::read(&cached).unwrap(), retained);
        assert_eq!(fs::read(&audio).unwrap(), original.as_slice());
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
        ("zero source clock", view(1, 0, 1, 1), false),
        ("zero bucket width", view(2000, 8000, 0, 63), false),
        ("no source buckets", view(2000, 8000, 256, 0), false),
    ] {
        if valid(&value) != expected {
            failures.push(format!("{name}: expected cache admissibility={expected}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn waveform_cache_reuses_all_positive_admitted_source_clocks() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for rate in [4_000_u32, 1_000_000] {
            let fixture = Fixture::new();
            let mut wav = crate::playback_test_support::wav_bytes(4_000);
            wav[24..28].copy_from_slice(&rate.to_le_bytes());
            wav[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
            let original = fixture.0.data_dir.join("input.wav");
            fs::write(&original, &wav).unwrap();
            let (source, references) = crate::playback_test_support::install_native_fixture(
                &fixture,
                original.clone(),
                "source.wav",
            )
            .await;
            assert_eq!(references.len(), 1, "the real source must scan at {rate} Hz");
            let conclusions = aede_core::conclusions::conclusions_path(&fixture.0.data_dir);
            aede_core::conclusions::save(&Default::default(), &conclusions).unwrap();
            let personal = aede_core::user::user_path(&fixture.0.data_dir);
            aede_core::user::save(&Default::default(), &personal).unwrap();
            let (address, server) = start_server(fixture.0.clone()).await;
            let request = format!("/api/v1/waveform?ref={}", encoded(&references[0]));
            let (status, fresh, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");
            assert_eq!(status, 200, "the real source must decode at {rate} Hz: {fresh}");
            assert_eq!(fresh["sample_rate"], rate);
            assert_eq!(fresh["duration_ms"], 4_000_000 / u64::from(rate));
            let decoded: View = serde_json::from_value(fresh.clone()).unwrap();
            if !valid(&decoded) {
                failures.push(format!("{rate} Hz: the fresh waveform rejects its own cache geometry"));
            }
            let caches = fs::read_dir(fixture.0.data_dir.join("waveforms"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect::<Vec<_>>();
            assert_eq!(caches.len(), 1);
            let cache = &caches[0];
            let mut marked = fresh.clone();
            let count = decoded.peaks.len();
            assert!(count > 0);
            marked["peaks"] = serde_json::json!(vec![0.03125_f32; count]);
            assert_ne!(marked["peaks"], fresh["peaks"], "the marker must distinguish a hit from decoding");
            let retained = serde_json::to_vec(&marked).unwrap();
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
                let catalogue = store::catalog_path(&fixture.0.data_dir);
                let protected = [&original, &source, &conclusions, &personal, &catalogue]
                    .map(|path| (path.clone(), fs::read(path).unwrap()));
                fs::write(cache, &retained).unwrap();
                let (status, cached, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");
                assert_eq!(status, 200, "{rate} Hz, sqlite={sqlite}: {cached}");
                if cached != marked {
                    failures.push(format!("{rate} Hz, sqlite={sqlite}: discarded a complete current cache instead of returning its retained peaks"));
                }
                assert_eq!(fs::read(cache).unwrap(), retained);
                // A zero clock is still invalid: re-decode rather than publish it.
                let mut zero = marked.clone();
                zero["sample_rate"] = 0.into();
                let zero_view: View = serde_json::from_value(zero.clone()).unwrap();
                assert!(!valid(&zero_view));
                let zero_bytes = serde_json::to_vec(&zero).unwrap();
                fs::write(cache, &zero_bytes).unwrap();
                let (status, recomputed, _) = http(address, "GET", &request, Some(ADMIN_TOKEN), "");
                assert_eq!(status, 200, "{rate} Hz, sqlite={sqlite}: {recomputed}");
                assert_eq!(recomputed, fresh, "a zero-clock cache must not be published");
                assert_eq!(fs::read(cache).unwrap(), zero_bytes, "invalid artifacts remain retained");
                for (path, before) in protected {
                    assert_eq!(fs::read(path).unwrap(), before, "waveform reads preserve sources and stores");
                }
                if sqlite {
                    assert!(fixture.0.catalog.read().await.is_none());
                }
            }
            server.abort();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn burst_admission_decodes_without_catalogue_workers() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let track = install_wav(&fixture, 16000).await;
        let _busy = fixture.0.inspection_slots.try_acquire_many(2).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let path = format!("/api/v1/waveform?ref={}", encoded(&track.reference));
        let result = http(address, "GET", &path, Some(ADMIN_TOKEN), "");
        assert_eq!(result.0, 200, "{}", result.1);
        assert_eq!(result.1["duration_ms"], 2000);
        server.abort();
    });
}
