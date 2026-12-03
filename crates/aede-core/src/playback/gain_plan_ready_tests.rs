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

fn replaygain_fixture(directory: &Path) -> PathBuf {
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
    let entries = [
        "REPLAYGAIN_TRACK_GAIN=-4.0 dB",
        "REPLAYGAIN_TRACK_PEAK=0.8",
        "REPLAYGAIN_ALBUM_GAIN=-6.0 dB",
        "REPLAYGAIN_ALBUM_PEAK=0.9",
    ];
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
