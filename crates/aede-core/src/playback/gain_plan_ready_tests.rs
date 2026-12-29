use super::*;
use crate::analysis::FileAnalysis;
use std::sync::atomic::{AtomicU64, Ordering};

#[test]
fn explicit_album_cache_publication_can_cancel_while_another_writer_is_held() {
    use std::sync::{atomic::AtomicBool, mpsc};
    use std::time::Duration;
    let directory = root();
    let path = fixture(&directory, "source.flac");
    let update = LoudnessUpdate {
        track: None,
        programme: Some(CachedProgramme {
            listening_stereo: false,
            files: vec![loudness::identity(&path).unwrap()],
            measurement: None,
        }),
        legacy_seed: None,
    };
    let held = StoreLock::acquire(&directory).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let for_worker = cancelled.clone();
    let data_dir = directory.clone();
    let (entered, ready) = mpsc::sync_channel(1);
    let (sent, result) = mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        let announced = std::cell::Cell::new(false);
        let saved = update
            .save_prepared(
                &data_dir,
                &|| {
                    if !announced.replace(true) {
                        entered.send(()).unwrap();
                    }
                    if for_worker.load(Ordering::Acquire) {
                        Err("cancelled cache publication".into())
                    } else {
                        Ok(())
                    }
                },
                &|| Ok(()),
            )
            .map_err(|error| error.to_string());
        sent.send(saved).unwrap();
    });
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    cancelled.store(true, Ordering::Release);
    let early = result.recv_timeout(Duration::from_millis(200));
    drop(held);
    let completed_before_unlock = early.is_ok();
    let saved = early.unwrap_or_else(|_| result.recv_timeout(Duration::from_secs(2)).unwrap());
    worker.join().unwrap();
    assert!(
        completed_before_unlock,
        "cancellation must not wait for the unrelated writer"
    );
    assert!(saved.unwrap_err().contains("cancelled"));
    assert!(!conclusions::conclusions_path(&directory).exists());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn explicit_album_preparation_measures_complete_sources_and_reuses_its_cache() {
    let directory = root();
    let paths = vec![fixture(&directory, "a.flac"), fixture(&directory, "b.flac")];
    let original = paths
        .iter()
        .map(std::fs::read)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let expected =
        loudness::measure_programme(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>())
            .unwrap();
    let mut ready =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    let plan = ready
        .prepare_album_gain(&directory, || Ok(()), || {}, || Ok(()))
        .unwrap();
    assert_eq!(
        plan.map(|value| value.gain_db),
        expected.map(|value| normalization::DEFAULT_TARGET_LUFS - value.integrated_lufs)
    );
    let held = conclusions::load(&conclusions::conclusions_path(&directory))
        .unwrap()
        .unwrap();
    assert_eq!(held.loudness_programmes.len(), 1);
    assert_eq!(held.loudness_programmes[0].files.len(), 2);
    assert!(held.loudness_programmes[0].listening_stereo);
    let mut later =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    assert_eq!(
        later
            .prepare_album_gain(&directory, || Ok(()), || {}, || Ok(()))
            .unwrap()
            .map(|value| value.gain_db),
        plan.map(|value| value.gain_db)
    );
    assert_eq!(
        paths
            .iter()
            .map(std::fs::read)
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
        original
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn explicit_album_preparation_cancellation_does_not_publish_a_partial_programme() {
    let directory = root();
    let paths = vec![fixture(&directory, "a.flac"), fixture(&directory, "b.flac")];
    let mut ready =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    let calls = std::cell::Cell::new(0);
    let failure = ready
        .prepare_album_gain(
            &directory,
            || {
                calls.set(calls.get() + 1);
                if calls.get() >= 4 {
                    Err("cancelled during preparation".into())
                } else {
                    Ok(())
                }
            },
            || {},
            || Ok(()),
        )
        .err()
        .unwrap();
    assert!(failure.to_string().contains("cancelled"));
    assert!(
        conclusions::load(&conclusions::conclusions_path(&directory))
            .unwrap()
            .is_none()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn explicit_album_preparation_refused_publication_leaves_no_cache() {
    let directory = root();
    let paths = vec![fixture(&directory, "source.flac")];
    let mut ready =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    let failure = ready
        .prepare_album_gain(
            &directory,
            || Ok(()),
            || {},
            || Err("publication authorization revoked".into()),
        )
        .err()
        .unwrap();
    assert!(failure.to_string().contains("revoked"));
    assert!(!conclusions::conclusions_path(&directory).exists());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn listening_album_cache_stays_separate_from_original_source_programmes() {
    let directory = root();
    let paths = vec![fixture(&directory, "source.flac")];
    let files = vec![loudness::identity(&paths[0]).unwrap()];
    let make = |listening_stereo, integrated_lufs| CachedProgramme {
        listening_stereo,
        files: files.clone(),
        measurement: Some(loudness::Measurement {
            integrated_lufs,
            true_peak: Some(0.1),
        }),
    };
    conclusions::save(
        &Conclusions {
            loudness_programmes: vec![make(false, -30.), make(true, -25.)],
            ..Default::default()
        },
        &conclusions::conclusions_path(&directory),
    )
    .unwrap();
    let mut original =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .unwrap()
            .without_capture();
    assert_eq!(original.prepare(0).unwrap().unwrap().gain_db, 12.);
    let mut listening =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    assert_eq!(
        listening
            .prepare_album_gain(&directory, || Ok(()), || {}, || Ok(()))
            .unwrap()
            .unwrap()
            .gain_db,
        7.
    );
    let update = LoudnessUpdate {
        track: None,
        programme: Some(make(true, -24.)),
        legacy_seed: None,
    };
    update.save(&directory).unwrap();
    let held = conclusions::load(&conclusions::conclusions_path(&directory))
        .unwrap()
        .unwrap();
    assert_eq!(held.loudness_programmes.len(), 2);
    assert!(
        held.loudness_programmes
            .iter()
            .any(|p| !p.listening_stereo && p.measurement.unwrap().integrated_lufs == -30.)
    );
    assert!(
        held.loudness_programmes
            .iter()
            .any(|p| p.listening_stereo && p.measurement.unwrap().integrated_lufs == -24.)
    );
    std::fs::remove_dir_all(directory).unwrap();
}

fn root() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "aede_ready_gain_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).expect("directory");
    root
}

fn fixture(root: &Path, name: &str) -> PathBuf {
    fixture_from(root, name, "playback-stereo.flac")
}

fn fixture_from(root: &Path, name: &str, source_name: &str) -> PathBuf {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(if source_name.starts_with("playback") {
            "tests/playback_fixtures/flac"
        } else {
            "tests/fixtures"
        })
        .join(source_name);
    let target = root.join(name);
    std::fs::copy(source, &target).expect("fixture copy");
    target
}

fn surround_fixture(directory: &Path) -> PathBuf {
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/channel_fixtures/surround-5_1.wav");
    let target = directory.join("surround.wav");
    std::fs::copy(source, &target).expect("surround fixture copy");
    target
}

fn observe_unsupported_file(session: &mut ReadyNormalization<'_>, path: &Path) {
    let mut decoder = crate::playback::decoder::FileDecoder::open(path).expect("decoder");
    let format = PcmFormat::new(decoder.sample_rate(), decoder.channels()).expect("format");
    let mut samples = vec![0.0; 4096 * usize::from(format.channels())];
    let frames = decoder.read_frames(&mut samples).expect("decode");
    let samples = &samples[..frames * usize::from(format.channels())];
    assert!(!samples.is_empty());
    assert!(session.observe_source(format, samples).is_err());
    assert!(!session.is_measuring());
    session
        .observe_source(format, samples)
        .expect("no repeated warning");
}

fn fresh_analysis(path: &Path) -> FileAnalysis {
    let file = loudness::identity(path).expect("file identity");
    let mut source = crate::json::Json::obj();
    source.set("format", "WAV".into());
    FileAnalysis {
        path: file.path,
        source: "flaccompagnon".into(),
        size_bytes: file.size,
        modified_unix: file.mtime,
        integrated_lufs: Some(-16.0),
        source_data: Some(source),
        true_peak_dbtp: Some(-3.0),
        ..Default::default()
    }
}

fn save_analysis(directory: &Path, analysis: FileAnalysis) {
    let cache = Conclusions {
        analyses: vec![analysis],
        ..Default::default()
    };
    conclusions::save(&cache, &conclusions::conclusions_path(directory)).expect("analysis cache");
}

fn append_source_byte(path: &Path) {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("open source copy")
        .write_all(&[0])
        .expect("change source size");
}

fn set_subsecond_identity(path: &Path, nanos: u32) {
    let modified = std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, nanos);
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("source")
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .expect("precise source timestamp");
}

fn change_source_inside_the_same_second(path: &Path) {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("source");
    file.seek(SeekFrom::End(-1)).expect("last audio byte");
    let mut byte = [0_u8];
    file.read_exact(&mut byte).expect("audio byte");
    file.seek(SeekFrom::End(-1)).expect("replace audio byte");
    file.write_all(&[byte[0] ^ 1])
        .expect("same-size source change");
    drop(file);
    set_subsecond_identity(path, 900_000_000);
}

#[test]
fn subsecond_source_change_invalidates_track_and_album_capture_before_finish() {
    for mode in [NormalizationMode::Track, NormalizationMode::Album] {
        let directory = root();
        let path = fixture(&directory, "first.flac");
        set_subsecond_identity(&path, 100_000_000);
        let paths = vec![path.clone()];
        let mut session =
            ReadyNormalization::new(&paths, false, None, &directory, mode).expect("session");
        session.prepare(0).expect("prepare");
        observe_file(&mut session, &path);
        change_source_inside_the_same_second(&path);
        assert!(
            session.finish_track(0, true).is_err(),
            "same-size subsecond changes invalidate captured PCM"
        );
        assert!(!conclusions::conclusions_path(&directory).exists());
        std::fs::remove_dir_all(directory).expect("cleanup");
    }
}

#[test]
fn subsecond_source_change_invalidates_track_and_album_update_before_save() {
    for mode in [NormalizationMode::Track, NormalizationMode::Album] {
        let directory = root();
        let path = fixture(&directory, "first.flac");
        set_subsecond_identity(&path, 100_000_000);
        let paths = vec![path.clone()];
        let mut session =
            ReadyNormalization::new(&paths, false, None, &directory, mode).expect("session");
        session.prepare(0).expect("prepare");
        observe_file(&mut session, &path);
        let update = session
            .finish_track(0, true)
            .expect("finish")
            .expect("update");
        change_source_inside_the_same_second(&path);
        assert!(
            update.save(&directory).is_err(),
            "asynchronous publication must recheck precise timestamps"
        );
        assert!(!conclusions::conclusions_path(&directory).exists());
        std::fs::remove_dir_all(directory).expect("cleanup");
    }
}

#[test]
fn subsecond_source_change_invalidates_cached_track_and_album_gain_before_reuse() {
    for mode in [NormalizationMode::Track, NormalizationMode::Album] {
        let directory = root();
        let path = fixture(&directory, "first.flac");
        set_subsecond_identity(&path, 100_000_000);
        let paths = vec![path.clone()];
        let mut session =
            ReadyNormalization::new(&paths, false, None, &directory, mode).expect("session");
        session.prepare(0).expect("prepare");
        observe_file(&mut session, &path);
        session
            .finish_track(0, true)
            .expect("finish")
            .expect("update")
            .save(&directory)
            .expect("publish current measurement");
        change_source_inside_the_same_second(&path);
        let mut next =
            ReadyNormalization::new(&paths, false, None, &directory, mode).expect("later session");
        assert!(
            next.prepare(0).expect("prepare changed source").is_none(),
            "a stored gain cannot apply to a different subsecond identity"
        );
        assert!(next.is_measuring());
        std::fs::remove_dir_all(directory).expect("cleanup");
    }
}

#[test]
fn gain_reuse_only_never_captures_or_publishes_unknown_track_or_album_loudness() {
    let directory = root();
    let path = fixture(&directory, "unknown.flac");
    let paths = vec![path.clone()];
    for mode in [NormalizationMode::Track, NormalizationMode::Album] {
        let mut session = ReadyNormalization::new(&paths, false, None, &directory, mode)
            .expect("session")
            .without_capture();
        assert!(session.prepare(0).expect("unknown gain").is_none());
        assert!(!session.is_measuring());
        observe_file(&mut session, &path);
        assert!(
            session
                .finish_track(0, true)
                .expect("complete source")
                .is_none()
        );
        assert!(!conclusions::conclusions_path(&directory).exists());
    }
    let tagged = vec![replaygain_fixture(&directory)];
    let mut session =
        ReadyNormalization::new(&tagged, false, None, &directory, NormalizationMode::Track)
            .expect("known gain session")
            .without_capture();
    let gain = session
        .prepare(0)
        .expect("tag gain")
        .expect("known metadata gain");
    assert_eq!(gain.label, "ReplayGain track");
    assert_eq!(gain.gain_db, -4.0);
    assert!(!session.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn prepared_album_gain_refuses_a_changed_successor_before_reusing_its_measurement() {
    let mut failures = Vec::new();
    for tagged in [false, true] {
        for changed in [None, Some(0_usize), Some(1)] {
            let directory = root();
            let names = ["first.flac", "second.flac"];
            let paths = vec![fixture(&directory, names[0]), fixture(&directory, names[1])];
            if tagged {
                let source = replaygain_fixture(&directory);
                for path in &paths {
                    std::fs::copy(&source, path).unwrap();
                }
            }
            for path in &paths {
                set_subsecond_identity(path, 100_000_000);
            }
            let files = paths
                .iter()
                .map(|path| loudness::identity(path).unwrap())
                .collect::<Vec<_>>();
            let cache_path = conclusions::conclusions_path(&directory);
            conclusions::save(
                &Conclusions {
                    loudness_programmes: vec![CachedProgramme {
                        listening_stereo: false,
                        files: files.clone(),
                        measurement: Some(loudness::Measurement {
                            integrated_lufs: -24.,
                            true_peak: Some(0.1),
                        }),
                    }],
                    ..Default::default()
                },
                &cache_path,
            )
            .unwrap();
            let original_cache = std::fs::read(&cache_path).unwrap();
            let original_first = std::fs::read(&paths[0]).unwrap();
            let mut session =
                ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
                    .unwrap();
            let first = session.prepare(0).unwrap().unwrap();
            assert_eq!(
                first.label,
                if tagged {
                    "ReplayGain album"
                } else {
                    "measured album"
                }
            );
            assert_eq!(first.gain_db, if tagged { -6. } else { 6. });
            assert_eq!(first.source_peak, Some(if tagged { 0.9 } else { 0.1 }));
            assert!(!session.is_measuring());

            if let Some(index) = changed {
                let original = std::fs::read(&paths[index]).unwrap();
                fixture_from(&directory, names[index], "playback-dualmono.flac");
                set_subsecond_identity(&paths[index], 900_000_000);
                assert_ne!(std::fs::read(&paths[index]).unwrap(), original);
                assert_ne!(loudness::identity(&paths[index]).unwrap(), files[index]);
                // The replacement remains valid audio, so opening the source alone
                // cannot reject the stale loudness decision prepared for its predecessor.
                let mut decoder =
                    crate::playback::decoder::FileDecoder::open(&paths[index]).unwrap();
                let mut samples = vec![0.; 4096 * usize::from(decoder.channels())];
                assert!(decoder.read_frames(&mut samples).unwrap() > 0);
            }
            let sources_before_prepare = paths
                .iter()
                .map(|path| std::fs::read(path).unwrap())
                .collect::<Vec<_>>();

            let second = session.prepare(1);
            if changed.is_some() {
                if let Ok(plan) = second {
                    failures.push(format!(
                        "tagged={tagged}, changed={changed:?}: reused a prepared album decision: {:?}",
                        plan.map(|plan| (plan.label, plan.gain_db, plan.source_peak))
                    ));
                }
            } else {
                let second = second.unwrap().unwrap();
                assert_eq!(second.label, first.label);
                assert_eq!(second.gain_db, first.gain_db);
                assert_eq!(second.source_peak, first.source_peak);
            }
            assert_eq!(std::fs::read(&cache_path).unwrap(), original_cache);
            if changed != Some(0) {
                assert_eq!(std::fs::read(&paths[0]).unwrap(), original_first);
            }
            for (path, expected) in paths.iter().zip(sources_before_prepare) {
                assert_eq!(std::fs::read(path).unwrap(), expected);
            }
            std::fs::remove_dir_all(directory).unwrap();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn invalid_track_only_gain_does_not_block_album_preparation_or_offline_planning() {
    let directory = root();
    let path = tagged_flac_fixture(&directory, &["REPLAYGAIN_TRACK_GAIN=malformed"]);
    let paths = [path];
    let original = std::fs::read(&paths[0]).unwrap();
    let mut lazy =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    assert!(lazy.prepare(0).unwrap().is_none());
    assert!(lazy.is_measuring());
    let reuse =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album).unwrap();
    assert!(reuse.reuse_album_gain().unwrap().is_none());
    assert!(!conclusions::conclusions_path(&directory).exists());
    let plans =
        super::super::plan_normalization(&paths, false, None, &directory, NormalizationMode::Album)
            .unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].unwrap().label, "measured album");
    let mut track =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track).unwrap();
    assert!(
        matches!(track.prepare(0), Err(error) if error.to_string().contains("replaygain_track_gain"))
    );
    assert_eq!(std::fs::read(&paths[0]).unwrap(), original);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_ready_track_measurement_takes_priority_over_a_malformed_album_fallback() {
    let directory = crate::store_lock::test_support::Directory::new("track_gain_fallback");
    let path = tagged_flac_fixture(directory.path(), &["REPLAYGAIN_ALBUM_GAIN=malformed"]);
    let paths = [path.clone()];
    let mut unmeasured = ReadyNormalization::new(
        &paths,
        false,
        None,
        directory.path(),
        NormalizationMode::Track,
    )
    .unwrap();
    assert!(matches!(
        unmeasured.prepare(0),
        Err(error) if error.to_string().contains("replaygain_album_gain")
    ));

    save_analysis(directory.path(), fresh_analysis(&path));
    let mut ready = ReadyNormalization::new(
        &paths,
        false,
        None,
        directory.path(),
        NormalizationMode::Track,
    )
    .unwrap();
    let gain = ready.prepare(0).unwrap().unwrap();
    assert_eq!((gain.label, gain.gain_db), ("FlacCompagnon track", -2.));
    assert!(!ready.is_measuring());
    let offline = super::super::plan_normalization(
        &paths,
        false,
        None,
        directory.path(),
        NormalizationMode::Track,
    )
    .unwrap()[0]
        .unwrap();
    assert_eq!((offline.label, offline.gain_db), (gain.label, gain.gain_db));
}

#[test]
fn offline_album_planning_reuses_a_complete_report_before_reading_fallback_tags() {
    let directory = crate::store_lock::test_support::Directory::new("album_report_fallback");
    let path = tagged_flac_fixture(directory.path(), &["REPLAYGAIN_ALBUM_GAIN=malformed"]);
    let paths = [path];
    let programme = aede_audio::loudness::ProgrammeCache::default()
        .measure(&paths, || Ok(()))
        .unwrap();
    let evidence = programme
        .report(crate::PCM_DECODER_PROVENANCE, || Ok(()))
        .unwrap();
    let payload = serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"root":directory.path(),"files":[{"path":paths[0],"album_loudness":evidence}]}});
    let imported = crate::analysis::parse_report(&payload.to_string()).unwrap();
    conclusions::save(
        &Conclusions {
            analyses: imported.files,
            ..Default::default()
        },
        &conclusions::conclusions_path(directory.path()),
    )
    .unwrap();

    let known = ReadyNormalization::new(
        &paths,
        false,
        None,
        directory.path(),
        NormalizationMode::Album,
    )
    .unwrap()
    .reuse_album_gain()
    .unwrap();
    let offline = super::super::plan_normalization(
        &paths,
        false,
        None,
        directory.path(),
        NormalizationMode::Album,
    )
    .unwrap();
    assert_eq!(
        offline[0].map(|plan| (plan.label, plan.gain_db, plan.source_peak)),
        known.map(|plan| (plan.label, plan.gain_db, plan.source_peak))
    );
}

fn replaygain_fixture(directory: &Path) -> PathBuf {
    tagged_flac_fixture(
        directory,
        &[
            "REPLAYGAIN_TRACK_GAIN=-4.0 dB",
            "REPLAYGAIN_TRACK_PEAK=0.8",
            "REPLAYGAIN_ALBUM_GAIN=-6.0 dB",
            "REPLAYGAIN_ALBUM_PEAK=0.9",
        ],
    )
}

fn tagged_flac_fixture(directory: &Path, entries: &[&str]) -> PathBuf {
    let path = fixture(directory, "tagged.flac");
    let original = std::fs::read(&path).expect("FLAC bytes");
    assert_eq!(&original[..4], b"fLaC");
    let mut bytes = original[..4].to_vec();
    let mut offset = 4;
    loop {
        let kind = original[offset] & 0x7f;
        let last = original[offset] & 0x80 != 0;
        let size = usize::from(original[offset + 1]) << 16
            | usize::from(original[offset + 2]) << 8
            | usize::from(original[offset + 3]);
        let end = offset + 4 + size;
        if kind != 4 {
            bytes.push(kind);
            bytes.extend_from_slice(&original[offset + 1..end]);
        }
        offset = end;
        if last {
            break;
        }
    }
    let mut comment = Vec::new();
    comment.extend_from_slice(&0u32.to_le_bytes());
    comment.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for entry in entries {
        comment.extend_from_slice(&(entry.len() as u32).to_le_bytes());
        comment.extend_from_slice(entry.as_bytes());
    }
    bytes.push(0x84);
    bytes.extend_from_slice(&(comment.len() as u32).to_be_bytes()[1..]);
    bytes.extend_from_slice(&comment);
    bytes.extend_from_slice(&original[offset..]);
    std::fs::write(&path, bytes).expect("tagged fixture copy");
    path
}

fn observe_file(session: &mut ReadyNormalization<'_>, path: &Path) {
    let mut decoder = crate::playback::decoder::FileDecoder::open(path).expect("decoder");
    let format =
        aede_dsp::PcmFormat::new(decoder.sample_rate(), decoder.channels()).expect("format");
    let mut samples = vec![0.0; 4096 * usize::from(format.channels())];
    loop {
        let frames = decoder.read_frames(&mut samples).expect("decode");
        if frames == 0 {
            break;
        }
        session
            .observe_source(format, &samples[..frames * usize::from(format.channels())])
            .expect("source meter");
    }
}

#[test]
fn playback_prepares_only_the_requested_track_and_never_predecodes_missing_loudness() {
    let directory = root();
    let first = fixture(&directory, "first.flac");
    let paths = vec![first, directory.join("missing-later.flac")];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    assert!(session.prepare(0).expect("first gain").is_none());
    assert!(session.is_measuring());
    assert!(!conclusions::conclusions_path(&directory).exists());
    assert!(session.prepare(1).is_err());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn source_measurement_is_cached_only_after_complete_unchanged_decoding() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path.clone()];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    session.prepare(0).expect("prepare");
    observe_file(&mut session, &path);
    assert!(session.finish_track(0, false).expect("skip").is_none());
    assert!(!conclusions::conclusions_path(&directory).exists());
    session.prepare(0).expect("restart");
    observe_file(&mut session, &path);
    let update = session
        .finish_track(0, true)
        .expect("finish")
        .expect("update");
    update.save(&directory).expect("cache save");
    let mut next =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("next session");
    assert_eq!(
        next.prepare(0).expect("cached gain").expect("gain").label,
        "measured track"
    );
    assert!(!next.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn missing_album_gain_stays_uniform_and_is_published_only_after_all_tracks() {
    let directory = root();
    let paths = vec![
        fixture(&directory, "first.flac"),
        fixture(&directory, "second.flac"),
    ];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("session");
    assert!(session.prepare(0).expect("prepare").is_none());
    observe_file(&mut session, &paths[0]);
    assert!(session.finish_track(0, true).expect("first end").is_none());
    assert!(session.prepare(1).expect("second gain").is_none());
    observe_file(&mut session, &paths[1]);
    let update = session
        .finish_track(1, true)
        .expect("album end")
        .expect("programme update");
    update.save(&directory).expect("save");
    let mut next =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("next session");
    let first = next.prepare(0).expect("first gain").expect("gain");
    let second = next.prepare(1).expect("second gain").expect("gain");
    assert_eq!(first.label, "measured album");
    assert_eq!(first.gain_db, second.gain_db);
    assert!(!next.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn normalization_off_does_not_inspect_files_or_cache() {
    let directory = root();
    let paths = vec![directory.join("not-there.flac")];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Off)
            .expect("session");
    assert!(session.prepare(0).expect("off").is_none());
    assert!(!session.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn fresh_flaccompagnon_loudness_is_reused_without_source_capture() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path.clone()];
    save_analysis(&directory, fresh_analysis(&path));
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    let plan = session.prepare(0).expect("prepare").expect("imported gain");
    assert_eq!(plan.label, "FlacCompagnon track");
    assert_eq!(plan.gain_db, -2.0);
    assert_eq!(plan.peak_label, "measured true peak");
    assert!((plan.source_peak.expect("true peak") - 0.708).abs() < 0.002);
    assert!(!session.is_measuring());
    assert!(session.finish_track(0, true).expect("finish").is_none());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn assumed_alac_layout_does_not_reuse_strict_imported_loudness() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path.clone()];
    save_analysis(&directory, fresh_analysis(&path));
    let mut strict =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track).unwrap();
    assert_eq!(
        strict.prepare(0).unwrap().unwrap().label,
        "FlacCompagnon track"
    );
    let mut assumed =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .unwrap()
            .with_decode_options(aede_audio::decode::DecodeOptions {
                assume_alac_layout: true,
            })
            .unwrap();
    assert!(assumed.prepare(0).unwrap().is_none());
    assert!(assumed.is_measuring());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn stale_failed_or_unusable_imports_start_source_capture() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path.clone()];
    let valid = fresh_analysis(&path);
    let mut wrong_size = valid.clone();
    wrong_size.size_bytes += 1;
    let mut wrong_time = valid.clone();
    wrong_time.modified_unix += 1;
    let mut failed = valid.clone();
    failed.error = Some("decode failed".into());
    let mut wrong_source = valid.clone();
    wrong_source.source = "unknown".into();
    let mut no_loudness = valid.clone();
    no_loudness.integrated_lufs = None;
    let mut invalid_loudness = valid;
    invalid_loudness.integrated_lufs = Some(21.0);
    for analysis in [
        wrong_size,
        wrong_time,
        failed,
        wrong_source,
        no_loudness,
        invalid_loudness,
    ] {
        save_analysis(&directory, analysis);
        let mut session =
            ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
                .expect("session");
        assert!(session.prepare(0).expect("prepare").is_none());
        assert!(session.is_measuring());
    }
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn exact_scope_tags_take_priority_over_fresh_imported_loudness() {
    let directory = root();
    let path = replaygain_fixture(&directory);
    let paths = vec![path.clone()];
    save_analysis(&directory, fresh_analysis(&path));
    for (mode, label, gain, peak) in [
        (NormalizationMode::Track, "ReplayGain track", -4.0, 0.8),
        (NormalizationMode::Album, "ReplayGain album", -6.0, 0.9),
    ] {
        let mut session =
            ReadyNormalization::new(&paths, false, None, &directory, mode).expect("session");
        let plan = session.prepare(0).expect("prepare").expect("tag gain");
        assert_eq!(plan.label, label);
        assert_eq!(plan.gain_db, gain);
        assert_eq!(plan.source_peak, Some(peak));
        assert!(!session.is_measuring());
    }
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn a_source_changed_after_capture_is_rejected_before_finishing() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path.clone()];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    session.prepare(0).expect("prepare");
    observe_file(&mut session, &path);
    append_source_byte(&path);
    let error = session
        .finish_track(0, true)
        .err()
        .expect("changed source rejected");
    assert!(error.to_string().contains("changed while"));
    assert!(!session.is_measuring());
    assert!(!conclusions::conclusions_path(&directory).exists());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn a_source_changed_between_finish_and_save_is_not_published() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path.clone()];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    session.prepare(0).expect("prepare");
    observe_file(&mut session, &path);
    let update = session
        .finish_track(0, true)
        .expect("finish")
        .expect("update");
    append_source_byte(&path);
    let error = update
        .save(&directory)
        .expect_err("changed source rejected");
    assert!(error.to_string().contains("changed before"));
    assert!(!conclusions::conclusions_path(&directory).exists());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn an_interrupted_album_never_publishes_a_partial_programme() {
    let directory = root();
    let paths = vec![
        fixture(&directory, "first.flac"),
        fixture(&directory, "second.flac"),
    ];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("session");
    session.prepare(0).expect("prepare first");
    observe_file(&mut session, &paths[0]);
    assert!(session.finish_track(0, true).expect("first end").is_none());
    session.prepare(1).expect("prepare second");
    observe_file(&mut session, &paths[1]);
    assert!(
        session
            .finish_track(1, false)
            .expect("interruption")
            .is_none()
    );
    assert!(!session.is_measuring());
    assert!(!conclusions::conclusions_path(&directory).exists());
    let mut next =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("next session");
    assert!(next.prepare(0).expect("next prepare").is_none());
    assert!(next.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn cached_silence_does_not_restart_measurement_on_later_plays() {
    let directory = root();
    let path = fixture_from(&directory, "silence.flac", "audit-silence.flac");
    let paths = vec![path.clone()];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    assert!(session.prepare(0).expect("prepare").is_none());
    assert!(session.is_measuring());
    observe_file(&mut session, &path);
    session
        .finish_track(0, true)
        .expect("finish")
        .expect("update")
        .save(&directory)
        .expect("save silence result");
    let cache = conclusions::load(&conclusions::conclusions_path(&directory))
        .expect("cache load")
        .expect("cache exists");
    assert_eq!(cache.loudness_tracks.len(), 1);
    assert!(
        cache
            .loudness_tracks
            .values()
            .next()
            .expect("cached track")
            .measurement
            .is_none()
    );
    for _ in 0..2 {
        let mut next =
            ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
                .expect("next session");
        assert!(next.prepare(0).expect("cached silence").is_none());
        assert!(!next.is_measuring());
        assert!(next.finish_track(0, true).expect("finish").is_none());
    }
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn an_unknown_album_can_restart_capture_without_changing_its_frozen_gain() {
    let directory = root();
    let paths = vec![
        fixture(&directory, "first.flac"),
        fixture_from(&directory, "second.flac", "playback-dualmono.flac"),
    ];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("session");
    session.prepare(0).expect("prepare first");
    observe_file(&mut session, &paths[0]);
    assert!(session.finish_track(0, true).expect("first end").is_none());
    session.prepare(1).expect("prepare second");
    observe_file(&mut session, &paths[1]);
    assert!(
        session
            .finish_track(1, false)
            .expect("skip second")
            .is_none()
    );
    assert!(!session.is_measuring());

    assert!(session.prepare(0).expect("restart first").is_none());
    assert!(session.is_measuring());
    observe_file(&mut session, &paths[0]);
    assert!(session.finish_track(0, true).expect("first end").is_none());
    assert!(
        session
            .prepare(1)
            .expect("second gain stays fixed")
            .is_none()
    );
    observe_file(&mut session, &paths[1]);
    session
        .finish_track(1, true)
        .expect("album end")
        .expect("update")
        .save(&directory)
        .expect("save");
    let cache = conclusions::load(&conclusions::conclusions_path(&directory))
        .expect("load")
        .expect("cache");
    assert_eq!(cache.loudness_programmes.len(), 1);
    assert_eq!(cache.loudness_programmes[0].files.len(), 2);
    assert_eq!(
        cache.loudness_programmes[0].measurement,
        loudness::measure_programme(&[paths[0].as_path(), paths[1].as_path()]).expect("reference"),
    );
    assert!(
        session
            .prepare(0)
            .expect("another play stays fixed")
            .is_none()
    );
    assert!(!session.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn unsupported_track_loudness_is_cached_after_complete_valid_decoding() {
    let directory = root();
    let path = surround_fixture(&directory);
    let paths = vec![path.clone()];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    session.prepare(0).expect("prepare");
    observe_unsupported_file(&mut session, &path);
    session
        .finish_track(0, true)
        .expect("finish")
        .expect("update")
        .save(&directory)
        .expect("save unavailable result");
    let cache = conclusions::load(&conclusions::conclusions_path(&directory))
        .expect("load")
        .expect("cache");
    assert_eq!(cache.loudness_tracks.len(), 1);
    assert!(
        cache
            .loudness_tracks
            .values()
            .next()
            .expect("track")
            .measurement
            .is_none()
    );
    let mut next =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("next session");
    assert!(next.prepare(0).expect("next gain").is_none());
    assert!(!next.is_measuring());
    assert!(next.finish_track(0, true).expect("next finish").is_none());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn one_unsupported_album_section_makes_the_whole_programme_unavailable() {
    let directory = root();
    let paths = vec![
        fixture(&directory, "first.flac"),
        surround_fixture(&directory),
    ];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("session");
    session.prepare(0).expect("prepare first");
    observe_file(&mut session, &paths[0]);
    assert!(session.finish_track(0, true).expect("first end").is_none());
    session.prepare(1).expect("prepare second");
    observe_unsupported_file(&mut session, &paths[1]);
    session
        .finish_track(1, true)
        .expect("album end")
        .expect("update")
        .save(&directory)
        .expect("save unavailable programme");
    let cache = conclusions::load(&conclusions::conclusions_path(&directory))
        .expect("load")
        .expect("cache");
    assert_eq!(cache.loudness_programmes.len(), 1);
    assert_eq!(cache.loudness_programmes[0].files.len(), 2);
    assert!(cache.loudness_programmes[0].measurement.is_none());
    let mut next =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("next session");
    for index in 0..paths.len() {
        assert!(next.prepare(index).expect("cached gain").is_none());
        assert!(!next.is_measuring());
    }
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn unsupported_capture_still_rejects_fragments_and_changed_sources() {
    let directory = root();
    let path = surround_fixture(&directory);
    let paths = vec![path.clone()];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    session.prepare(0).expect("prepare");
    observe_unsupported_file(&mut session, &path);
    assert!(session.finish_track(0, false).expect("skip").is_none());
    session.prepare(0).expect("restart");
    observe_unsupported_file(&mut session, &path);
    append_source_byte(&path);
    assert!(session.finish_track(0, true).is_err());
    assert!(!conclusions::conclusions_path(&directory).exists());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn invalid_source_pcm_abandons_capture_instead_of_caching_unavailability() {
    let directory = root();
    let path = fixture(&directory, "first.flac");
    let paths = vec![path];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
            .expect("session");
    session.prepare(0).expect("prepare");
    let format = PcmFormat::new(44_100, 2).expect("format");
    assert!(session.observe_source(format, &[f64::NAN, 0.0]).is_err());
    assert!(!session.is_measuring());
    assert!(session.finish_track(0, true).expect("finish").is_none());
    assert!(!conclusions::conclusions_path(&directory).exists());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn entering_an_unknown_album_midway_still_allows_learning_from_its_start() {
    let directory = root();
    let paths = vec![
        fixture(&directory, "first.flac"),
        fixture(&directory, "second.flac"),
    ];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("session");
    assert!(session.prepare(1).expect("middle gain").is_none());
    assert!(!session.is_measuring());
    assert!(session.finish_track(1, true).expect("middle end").is_none());
    assert!(session.prepare(0).expect("beginning gain").is_none());
    assert!(session.is_measuring());
    for (index, path) in paths.iter().enumerate() {
        assert!(session.prepare(index).expect("fixed gain").is_none());
        observe_file(&mut session, path);
        let update = session.finish_track(index, true).expect("complete track");
        assert_eq!(update.is_some(), index + 1 == paths.len());
    }
    assert!(session.prepare(0).expect("later fixed gain").is_none());
    assert!(!session.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn an_interrupted_unsupported_album_does_not_publish_unavailability() {
    let directory = root();
    let paths = vec![
        surround_fixture(&directory),
        fixture(&directory, "second.flac"),
    ];
    let mut session =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .expect("session");
    session.prepare(0).expect("prepare first");
    observe_unsupported_file(&mut session, &paths[0]);
    assert!(session.finish_track(0, true).expect("first end").is_none());
    session.prepare(1).expect("prepare second");
    observe_file(&mut session, &paths[1]);
    assert!(
        session
            .finish_track(1, false)
            .expect("interruption")
            .is_none()
    );
    assert!(!conclusions::conclusions_path(&directory).exists());
    session.prepare(0).expect("restart");
    assert!(session.is_measuring());
    std::fs::remove_dir_all(directory).expect("cleanup");
}

#[test]
fn dsd_profiles_have_distinct_cache_identities_and_cannot_change_after_preparation() {
    let root = root();
    let path = root.join("original-dsd.audio");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/tone.dsf"),
        &path,
    )
    .unwrap();
    let paths = vec![path.clone()];
    let default = loudness::identity(&path).unwrap();
    assert_eq!(default.key(), path.to_str().unwrap());
    let mut keys = std::collections::HashSet::new();
    for rate in [88200, 176400, 352800] {
        let rate = aede_audio::dsd::ListeningRate::from_hz(rate).unwrap();
        let identity = loudness::identity_with_rate(&path, None, Default::default(), rate).unwrap();
        assert!(keys.insert(identity.key()));
        let mut ready = ReadyNormalization::new(&paths, false, None, &root, NormalizationMode::Off)
            .unwrap()
            .with_dsd_rate(rate)
            .unwrap();
        assert_eq!(ready.dsd_rate(), rate);
        ready.prepare(0).unwrap();
        assert!(ready.with_dsd_rate(Default::default()).is_err());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn offline_album_measurement_preserves_a_cached_alternate_dsd_clock() {
    let directory = root();
    let path = directory.join("source.dsf");
    let original = include_bytes!("../../../aede-audio/tests/fixtures/tone.dsf");
    std::fs::write(&path, original).unwrap();
    let default = loudness::identity(&path).unwrap();
    let rate = aede_audio::dsd::ListeningRate::Hz176400;
    let alternate = loudness::identity_with_rate(&path, None, Default::default(), rate).unwrap();
    assert_ne!(default.key(), alternate.key());

    let mut stale = default.clone();
    stale.mtime_subseconds = None;
    let retained = CachedProgramme {
        files: vec![alternate],
        listening_stereo: false,
        measurement: Some(loudness::Measurement {
            integrated_lufs: -24.,
            true_peak: Some(0.5),
        }),
    };
    let cache_path = conclusions::conclusions_path(&directory);
    conclusions::save(
        &Conclusions {
            loudness_programmes: vec![
                retained.clone(),
                CachedProgramme {
                    files: vec![stale],
                    listening_stereo: false,
                    measurement: None,
                },
            ],
            ..Default::default()
        },
        &cache_path,
    )
    .unwrap();

    let paths = [path.clone()];
    super::super::plan_normalization(&paths, false, None, &directory, NormalizationMode::Album)
        .unwrap();
    let cache = conclusions::load(&cache_path).unwrap().unwrap();
    assert_eq!(cache.loudness_programmes.len(), 2);
    assert!(cache.loudness_programmes.contains(&retained));
    assert!(
        cache
            .loudness_programmes
            .iter()
            .any(|entry| { entry.files.as_slice() == std::slice::from_ref(&default) })
    );

    let mut playback =
        ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Album)
            .unwrap()
            .with_dsd_rate(rate)
            .unwrap();
    assert_eq!(playback.prepare(0).unwrap().unwrap().gain_db, 6.);
    assert!(!playback.is_measuring());
    assert_eq!(std::fs::read(&path).unwrap(), original.as_slice());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_dsd_listening_clock_preserves_pcm_loudness_evidence_and_cached_identity() {
    let directory = root();
    let path = fixture(&directory, "ordinary-pcm.flac");
    let paths = vec![path.clone()];
    save_analysis(&directory, fresh_analysis(&path));
    let baseline = loudness::identity(&path).unwrap();
    for hz in [88200, 176400, 352800] {
        let rate = aede_audio::dsd::ListeningRate::from_hz(hz).unwrap();
        let identity = loudness::identity_with_rate(&path, None, Default::default(), rate).unwrap();
        assert_eq!(
            identity, baseline,
            "a DSD-only preference cannot change PCM measurement identity"
        );
        let mut session =
            ReadyNormalization::new(&paths, false, None, &directory, NormalizationMode::Track)
                .unwrap()
                .with_dsd_rate(rate)
                .unwrap()
                .without_capture();
        let plan = session
            .prepare(0)
            .unwrap()
            .expect("unchanged PCM retains imported normalization");
        assert_eq!(plan.label, "FlacCompagnon track");
        assert_eq!(plan.gain_db, -2.);
        assert!((plan.source_peak.unwrap() - 0.708).abs() < 0.002);
    }
    std::fs::remove_dir_all(directory).unwrap();
}

fn image_album_catalogue(
    image: &Path,
    ordinary: Option<&Path>,
    albums: [&str; 2],
    track_gains: [Option<&str>; 2],
    album_gains: [Option<&str>; 2],
) -> (Catalog, Vec<crate::data_image::Entry>) {
    let mut raw = tags::read(image).unwrap();
    let members = &mut raw.data_image.as_mut().unwrap().entries;
    assert_eq!(members.len(), 2);
    for (index, member) in members.iter_mut().enumerate() {
        member.tags.fields.clear();
        for (name, value) in [
            ("album", albums[index].to_owned()),
            ("albumartist", "Image ensemble".to_owned()),
            ("artist", "Image ensemble".to_owned()),
            ("title", format!("Image member {index}")),
            ("tracknumber", (index + 1).to_string()),
        ] {
            member.tags.fields.insert(name.into(), vec![value]);
        }
        for (name, value) in [
            ("replaygain_track_gain", track_gains[index]),
            ("replaygain_album_gain", album_gains[index]),
        ] {
            if let Some(value) = value {
                member.tags.fields.insert(name.into(), vec![value.into()]);
            }
        }
    }
    let scanned = |path: &Path, tags| {
        let metadata = std::fs::metadata(path).unwrap();
        crate::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: crate::clock::mtime_seconds(&metadata),
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };
    let mut files = vec![scanned(image, raw)];
    if let Some(path) = ordinary {
        let mut raw = tags::read(path).unwrap();
        for (name, value) in [
            ("album", albums[0]),
            ("albumartist", "Image ensemble"),
            ("artist", "Image ensemble"),
            ("title", "Ordinary member"),
            ("tracknumber", "3"),
        ] {
            raw.fields.insert(name.into(), vec![value.into()]);
        }
        files.push(scanned(path, raw));
    }
    let mut catalog = crate::model::build(files, vec![], 0, &[]);
    for file in &catalog.files {
        catalog.file_mtime_subseconds.insert(
            file.path.clone(),
            crate::clock::mtime_subseconds(&std::fs::metadata(&file.path).unwrap()),
        );
    }
    let encoded = crate::store::to_json(&catalog);
    let catalog = crate::store::from_json(&encoded).unwrap();
    assert_eq!(crate::store::to_json(&catalog), encoded);
    let members = catalog
        .files
        .iter()
        .find(|file| file.path == image.to_str().unwrap())
        .unwrap()
        .data_image
        .as_ref()
        .unwrap()
        .entries
        .clone();
    (catalog, members)
}

#[test]
fn image_album_gain_requires_complete_album_tags_without_whole_file_evidence_or_capture() {
    let directory = crate::store_lock::test_support::Directory::new("image_album_tags");
    let image = fixture_from(directory.path(), "disc.iso", "../data-images/bridge.iso");
    let original = std::fs::read(&image).unwrap();
    let file = loudness::identity(&image).unwrap();
    let measurement = Some(loudness::Measurement {
        integrated_lufs: -31.,
        true_peak: Some(0.25),
    });
    let cache = Conclusions {
        analyses: vec![fresh_analysis(&image)],
        loudness_tracks: [(
            file.key(),
            CachedTrack {
                size: file.size,
                mtime: file.mtime,
                mtime_subseconds: file.mtime_subseconds,
                file_revision: file.file_revision.clone(),
                measurement,
            },
        )]
        .into(),
        loudness_programmes: vec![CachedProgramme {
            listening_stereo: false,
            files: vec![file.clone(), file],
            measurement,
        }],
        ..Default::default()
    };
    let cache_path = conclusions::conclusions_path(directory.path());
    conclusions::save(&cache, &cache_path).unwrap();
    let cache_before = std::fs::read(&cache_path).unwrap();
    let mut failures = Vec::new();
    for (name, track_gains, album_gains, album_gain) in [
        ("untagged", [None, None], [None, None], None),
        (
            "track-only",
            [Some("-3 dB"), Some("-9 dB")],
            [None, None],
            None,
        ),
        (
            "partial-album",
            [Some("-3 dB"), Some("-9 dB")],
            [Some("-6 dB"), None],
            None,
        ),
        (
            "conflicting-album",
            [Some("-3 dB"), Some("-9 dB")],
            [Some("-6 dB"), Some("-3 dB")],
            None,
        ),
        (
            "complete-album",
            [Some("-3 dB"), Some("-9 dB")],
            [Some("-6 dB"), Some("-6 dB")],
            Some(-6.),
        ),
    ] {
        let (catalog, members) = image_album_catalogue(
            &image,
            None,
            ["One album", "One album"],
            track_gains,
            album_gains,
        );
        let paths = vec![image.clone(), image.clone()];
        let members = members.into_iter().map(Some).collect::<Vec<_>>();
        for mode in [NormalizationMode::Album, NormalizationMode::Track] {
            let mut ready =
                ReadyNormalization::new(&paths, true, Some(&catalog), directory.path(), mode)
                    .unwrap()
                    .with_selections(&[None, None])
                    .unwrap()
                    .with_image_members(&members)
                    .unwrap();
            for (index, track_gain) in track_gains.iter().enumerate() {
                let actual = ready
                    .prepare(index)
                    .unwrap()
                    .map(|plan| (plan.label, plan.gain_db));
                let expected = if mode == NormalizationMode::Album {
                    album_gain.map(|gain| ("ReplayGain album", gain))
                } else {
                    track_gain.map(|_| ("ReplayGain track", [-3., -9.][index]))
                };
                if actual != expected {
                    failures.push(format!(
                        "{name} {mode:?} member {index}: {actual:?} != {expected:?}"
                    ));
                }
                assert!(
                    !ready.is_measuring(),
                    "{name} {mode:?}: no whole-image capture"
                );
                ready
                    .observe_source(PcmFormat::new(44_100, 2).unwrap(), &[0.; 16])
                    .unwrap();
                assert!(ready.finish_track(index, true).unwrap().is_none());
            }
        }
    }
    assert_eq!(std::fs::read(&image).unwrap(), original);
    assert_eq!(std::fs::read(cache_path).unwrap(), cache_before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn image_album_groups_follow_exact_members_and_preserve_explicit_programme_scope() {
    let directory = crate::store_lock::test_support::Directory::new("image_album_groups");
    let image = fixture_from(directory.path(), "disc.iso", "../data-images/bridge.iso");
    let ordinary = replaygain_fixture(directory.path());
    let image_before = std::fs::read(&image).unwrap();
    let ordinary_before = std::fs::read(&ordinary).unwrap();
    let mut failures = Vec::new();
    for mixed in [true, false] {
        let (catalog, members) = image_album_catalogue(
            &image,
            mixed.then_some(ordinary.as_path()),
            if mixed {
                ["Mixed album", "Other album"]
            } else {
                ["First album", "Second album"]
            },
            [Some("-3 dB"), Some("-9 dB")],
            if mixed {
                [None, None]
            } else {
                [Some("-6 dB"), None]
            },
        );
        let release_for = |path: &Path, member: Option<&str>| {
            catalog
                .tracks
                .iter()
                .find(|track| {
                    catalog.file(track.file_id).unwrap().path == path.to_str().unwrap()
                        && track.image_member.as_deref() == member
                })
                .unwrap()
                .release_id
        };
        let first = release_for(&image, Some(&members[0].path));
        assert!(first.is_some());
        if mixed {
            // Physical folders retain separate editions; is_album=false joins the explicit programme.
            assert_ne!(first, release_for(&ordinary, None));
        } else {
            assert_ne!(first, release_for(&image, Some(&members[1].path)));
        }
        for is_album in [true, false] {
            for reverse in [false, true] {
                let mut paths = if mixed {
                    vec![ordinary.clone(), image.clone()]
                } else {
                    vec![image.clone(), image.clone()]
                };
                let mut selected = if mixed {
                    vec![None, Some(members[0].clone())]
                } else {
                    members.iter().cloned().map(Some).collect()
                };
                let mut expected = if is_album {
                    vec![Some(("ReplayGain album", -6.)), None]
                } else {
                    vec![None, None]
                };
                if reverse {
                    paths.reverse();
                    selected.reverse();
                    expected.reverse();
                }
                let ready = ReadyNormalization::new(
                    &paths,
                    is_album,
                    Some(&catalog),
                    directory.path(),
                    NormalizationMode::Album,
                )
                .unwrap();
                // Both attachment orders must retain exact member coordinates.
                let mut ready = if reverse {
                    ready
                        .with_image_members(&selected)
                        .unwrap()
                        .with_selections(&[None, None])
                        .unwrap()
                } else {
                    ready
                        .with_selections(&[None, None])
                        .unwrap()
                        .with_image_members(&selected)
                        .unwrap()
                };
                for (index, expected) in expected.into_iter().enumerate() {
                    let actual = ready
                        .prepare(index)
                        .unwrap()
                        .map(|plan| (plan.label, plan.gain_db));
                    if actual != expected {
                        failures.push(format!("mixed={mixed} is_album={is_album} reverse={reverse} member {index}: {actual:?} != {expected:?}"));
                    }
                    assert!(
                        !ready.is_measuring(),
                        "a group with a member must not capture whole files"
                    );
                    assert!(ready.finish_track(index, true).unwrap().is_none());
                }
            }
        }
    }
    assert_eq!(std::fs::read(&image).unwrap(), image_before);
    let (catalog, members) = image_album_catalogue(
        &image,
        Some(&ordinary),
        ["Mixed album", "Other album"],
        [None, None],
        [None, None],
    );
    let paths = vec![ordinary.clone(), image.clone()];
    let mut ready = ReadyNormalization::new(
        &paths,
        false,
        Some(&catalog),
        directory.path(),
        NormalizationMode::Album,
    )
    .unwrap()
    .with_image_members(&[None, Some(members[0].clone())])
    .unwrap();
    // The later member's cached tags must be admitted before the first gain is returned.
    append_source_byte(&image);
    let changed = std::fs::read(&image).unwrap();
    if let Ok(plan) = ready.prepare(0) {
        failures.push(format!(
            "stale later image member admitted before ordinary source: {:?}",
            plan.map(|plan| (plan.label, plan.gain_db))
        ));
    }
    assert_eq!(std::fs::read(&image).unwrap(), changed);
    assert_eq!(std::fs::read(&ordinary).unwrap(), ordinary_before);
    assert!(!conclusions::conclusions_path(directory.path()).exists());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn local_album_gain_checks_later_cue_intervals_before_selection_and_reuse() {
    let directory = crate::store_lock::test_support::Directory::new("local_cue_album_gain");
    let audio = directory.path().join("disc.ape");
    let sheet = directory.path().join("disc.cue");
    let original_audio = include_bytes!("../../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    std::fs::write(&audio, original_audio).unwrap();
    let original_sheet = concat!(
        "TITLE Edition\nPERFORMER Artist\nFILE disc.ape WAVE\n",
        "TRACK 01 AUDIO\nTITLE First\nINDEX 01 00:00:00\n",
        "TRACK 02 AUDIO\nTITLE Second\nINDEX 01 00:00:25\n",
        "TRACK 03 AUDIO\nTITLE Third\nINDEX 01 00:00:50\n"
    );
    std::fs::write(&sheet, original_sheet).unwrap();
    let (catalog, report) = crate::scan::scan(
        &[directory.path().to_path_buf()],
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty(), "{report:?}");
    let members = catalog
        .files
        .iter()
        .find_map(|file| file.data_image.as_ref())
        .unwrap()
        .entries
        .iter()
        .cloned()
        .map(|mut member| {
            member
                .tags
                .fields
                .insert("replaygain_album_gain".into(), vec!["-5 dB".into()]);
            Some(member)
        })
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 3);
    let paths = vec![audio.clone(); members.len()];
    let ready = || {
        ReadyNormalization::new(
            &paths,
            false,
            Some(&catalog),
            directory.path(),
            NormalizationMode::Album,
        )
        .unwrap()
        .with_image_members(&members)
        .unwrap()
    };

    let mut frozen = ready();
    assert_eq!(frozen.prepare(0).unwrap().unwrap().gain_db, -5.);
    let retitled = original_sheet.replace("TITLE Third", "TITLE Retitled");
    std::fs::write(&sheet, &retitled).unwrap();
    assert_eq!(frozen.prepare(0).unwrap().unwrap().gain_db, -5.);

    let retimed = retitled.replace("INDEX 01 00:00:50", "INDEX 01 00:00:51");
    std::fs::write(&sheet, &retimed).unwrap();
    members[0]
        .as_ref()
        .unwrap()
        .validate_timed_source(&audio)
        .unwrap();
    for mut session in [frozen, ready()] {
        assert!(matches!(
            session.prepare(0),
            Err(error) if error.to_string().contains("CUE track boundaries changed")
        ));
    }
    assert_eq!(std::fs::read(&audio).unwrap(), original_audio);
    assert!(!conclusions::conclusions_path(directory.path()).exists());
}
