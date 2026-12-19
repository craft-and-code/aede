use super::*;

fn known_flac_source() -> crate::json::Json {
    let mut source = crate::json::Json::obj();
    source.set("format", "FLAC".into());
    source
}

#[cfg(unix)]
#[test]
fn programme_identity_detects_same_size_replacement_with_preserved_mtime() {
    let directory = crate::store_lock::test_support::Directory::new("loudness_replaced");
    let path = directory.path().join("track.wav");
    let replacement = directory.path().join("replacement.wav");
    wave(&path, 48000, 0.1);
    wave(&replacement, 48000, 0.5);
    let original = identity(&path).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    let fresh = identity(&path).unwrap();
    assert_eq!(original.size, fresh.size);
    assert_eq!(original.mtime, fresh.mtime);
    assert_eq!(original.mtime_subseconds, fresh.mtime_subseconds);
    assert_ne!(original, fresh);
}

#[cfg(unix)]
#[test]
fn loudness_identity_refuses_paths_that_cannot_be_persisted_without_collisions() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let directory = crate::store_lock::test_support::Directory::new("loudness_utf8");
    let path = directory.path().join(OsStr::from_bytes(b"track-\xff.flac"));
    // APFS itself rejects these filenames. Refuse their lossy persisted key
    // before touching the filesystem, on every Unix host.
    let error = identity(&path).expect_err("identity needs an exact persisted path");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("UTF-8"));
}

fn wave(path: &Path, rate: u32, amplitude: f64) {
    let frames = rate;
    let bytes = frames * 2;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for index in 0..frames {
        let sample = ((std::f64::consts::TAU * 1000.0 * index as f64 / rate as f64).sin()
            * amplitude
            * i16::MAX as f64) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, wav).unwrap();
}

fn decodable_silent_wave(path: &Path, rate: u32) -> Vec<u8> {
    wave(path, rate, 0.0);
    let original = std::fs::read(path).unwrap();
    let mut decoder = FileDecoder::open(path).expect("valid mono PCM16 WAV");
    assert_eq!(decoder.sample_rate(), rate);
    assert_eq!(decoder.channels(), 1);
    let mut buffer = [1.0; 4096];
    let mut decoded_frames = 0;
    loop {
        let frames = decoder.read_frames(&mut buffer).unwrap();
        if frames == 0 {
            break;
        }
        assert!(buffer[..frames].iter().all(|sample| *sample == 0.0));
        decoded_frames += frames;
    }
    assert_eq!(decoded_frames, rate as usize);
    original
}

fn assert_low_rate_track_refused(rate: u32) {
    let directory = crate::store_lock::test_support::Directory::new("loudness_track_rate");
    let path = directory.path().join("silence.wav");
    let original = decodable_silent_wave(&path, rate);
    assert!(
        measure_track(&path).is_err(),
        "{rate} Hz must return a loudness measurement error"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

fn assert_low_rate_programme_refused(rate: u32) {
    let directory = crate::store_lock::test_support::Directory::new("loudness_programme_rate");
    let path = directory.path().join("silence.wav");
    let original = decodable_silent_wave(&path, rate);
    assert!(
        measure_programme(&[path.as_path()]).is_err(),
        "{rate} Hz must return a programme measurement error"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn track_loudness_refuses_real_pcm16_wav_at_16_hz() {
    assert_low_rate_track_refused(16);
}

#[test]
fn track_loudness_refuses_real_pcm16_wav_at_17_hz() {
    assert_low_rate_track_refused(17);
}

#[test]
fn programme_loudness_refuses_real_pcm16_wav_at_16_hz() {
    assert_low_rate_programme_refused(16);
}

#[test]
fn programme_loudness_refuses_real_pcm16_wav_at_17_hz() {
    assert_low_rate_programme_refused(17);
}

#[test]
fn loudness_refuses_real_pcm16_wav_below_16_hz() {
    for rate in [1, 15] {
        assert_low_rate_track_refused(rate);
        assert_low_rate_programme_refused(rate);
    }
}

#[test]
fn programme_loudness_refuses_real_low_rate_wav_after_valid_audio() {
    for rate in [16, 17] {
        let directory = crate::store_lock::test_support::Directory::new("loudness_rate_change");
        let valid = directory.path().join("valid.wav");
        wave(&valid, 44_100, 0.25);
        let valid_original = std::fs::read(&valid).unwrap();
        assert!(measure_programme(&[valid.as_path()]).unwrap().is_some());
        let unsupported = directory.path().join("unsupported.wav");
        let unsupported_original = decodable_silent_wave(&unsupported, rate);
        assert!(
            measure_programme(&[valid.as_path(), unsupported.as_path()]).is_err(),
            "a {rate} Hz section must return a programme measurement error"
        );
        assert_eq!(std::fs::read(&valid).unwrap(), valid_original);
        assert_eq!(std::fs::read(&unsupported).unwrap(), unsupported_original);
    }
}

#[test]
fn loudness_accepts_real_pcm16_silence_at_18_hz_and_conventional_rates() {
    for rate in [18, 8_000, 44_100] {
        let directory = crate::store_lock::test_support::Directory::new("loudness_silent_rate");
        let path = directory.path().join("silence.wav");
        let original = decodable_silent_wave(&path, rate);
        assert_eq!(measure_track(&path).unwrap(), None);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(measure_programme(&[path.as_path()]).unwrap(), None);
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}

#[test]
fn imported_loudness_requires_current_bytes_and_attributed_success() {
    let file = ProgrammeFile {
        dsd_pcm_rate: 88200,
        assume_alac_layout: false,
        selection: None,
        path: "/music/a.flac".into(),
        size: 42,
        mtime: 7,
        mtime_subseconds: None,
        file_revision: "fixture-v1".into(),
    };
    let valid = FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        size_bytes: 42,
        modified_unix: 7,
        integrated_lufs: Some(-16.0),
        source_data: Some(known_flac_source()),
        true_peak_dbtp: Some(-3.0),
        ..Default::default()
    };
    let found = from_flaccompagnon(std::slice::from_ref(&valid), &file).unwrap();
    assert_eq!(found.integrated_lufs, -16.0);
    assert!((found.true_peak.unwrap() - 0.708).abs() < 0.002);
    let mut no_peak = valid.clone();
    no_peak.true_peak_dbtp = None;
    no_peak.peak_dbfs = Some(0.0);
    assert_eq!(
        from_flaccompagnon(&[no_peak], &file).unwrap().true_peak,
        None
    );
    let mut stale = valid.clone();
    stale.modified_unix += 1;
    assert_eq!(from_flaccompagnon(&[stale], &file), None);
    let mut failed = valid.clone();
    failed.error = Some("decode failed".into());
    assert_eq!(from_flaccompagnon(&[failed], &file), None);
    let mut wrong_source = valid;
    wrong_source.source = "unknown".into();
    assert_eq!(from_flaccompagnon(&[wrong_source], &file), None);
}

#[test]
fn imported_legacy_wavpack_float_loudness_does_not_supply_fresh_gain() {
    let file = ProgrammeFile {
        dsd_pcm_rate: 88200,
        assume_alac_layout: false,
        selection: None,
        path: "/music/float.wv".into(),
        size: 42,
        mtime: 7,
        mtime_subseconds: None,
        file_revision: "fixture-v1".into(),
    };
    let mut source = crate::json::Json::obj();
    source.set("format", "WavPack".into());
    source.set("codec", "WavPack".into());
    source.set("declared_bits", crate::json::Json::Null);
    source.set("channels", 2u32.into());
    let retained = FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        size_bytes: 42,
        modified_unix: 7,
        integrated_lufs: Some(-16.),
        source_data: Some(source),
        ..Default::default()
    };
    assert!(from_flaccompagnon(std::slice::from_ref(&retained), &file).is_none());
    assert_eq!(
        retained.integrated_lufs,
        Some(-16.),
        "historical evidence is retained"
    );
    let mut current = retained.clone();
    current
        .source_data
        .as_mut()
        .unwrap()
        .set("decoder_provenance", crate::PCM_DECODER_PROVENANCE.into());
    assert!(from_flaccompagnon(&[current], &file).is_some());
    let mut alac = retained;
    let source = alac.source_data.as_mut().unwrap();
    source.set("format", "ALAC/MP4".into());
    source.set("codec", "ALAC".into());
    source.set("channels", 6u32.into());
    source.set("declared_bits", 24u32.into());
    assert!(from_flaccompagnon(std::slice::from_ref(&alac), &file).is_none());
    alac.source_data
        .as_mut()
        .unwrap()
        .set("decoder_provenance", crate::PCM_DECODER_PROVENANCE.into());
    assert!(from_flaccompagnon(&[alac], &file).is_some());
}

#[test]
fn imported_alac_without_known_channels_cannot_bypass_decoder_provenance() {
    let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/native-alac");
    let mut unexpected = Vec::new();
    for channels in [
        None,
        Some(serde_json::Value::Null),
        Some(0.into()),
        Some(1.into()),
        Some(2.into()),
        Some(6.into()),
    ] {
        let count = channels.as_ref().and_then(serde_json::Value::as_u64);
        let (name, actual_channels, bits) = match count {
            Some(1) => ("mono16.m4a", 1, 16),
            Some(2) => ("stereo24.m4a", 2, 24),
            _ => ("surround16-layout.m4a", 6, 16),
        };
        let path = fixtures.join(name);
        let original = std::fs::read(&path).unwrap();
        let decoder = super::super::decoder::FileDecoder::open_native(&path).unwrap();
        assert_eq!(decoder.channels(), actual_channels);
        let file = identity(&path).unwrap();
        for corrected in [false, true] {
            let mut row = serde_json::json!({"path":file.path,"format":"ALAC/MP4","codec":"ALAC","size_bytes":file.size,"modified_unix":file.mtime,"declared_bits":bits,"integrated_lufs":-16.0});
            if let Some(channels) = &channels {
                row["channels"] = channels.clone();
            }
            if corrected {
                row["decoder_provenance"] = crate::PCM_DECODER_PROVENANCE.into();
            }
            let text = serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"root":fixtures,"files":[row]}}).to_string();
            let report = crate::analysis::parse_report(&text).unwrap();
            let retained = crate::conclusions::Conclusions {
                analyses: report.files,
                ..Default::default()
            };
            let stored = crate::conclusions::to_json(&retained);
            let restored = crate::conclusions::from_json(&stored).unwrap();
            let gain = from_flaccompagnon(&restored.analyses, &file);
            let expected = corrected || matches!(count, Some(1 | 2));
            println!(
                "channels={channels:?}; corrected={corrected}; gain_available={}; expected={expected}",
                gain.is_some()
            );
            if gain.is_some() != expected {
                unexpected.push((channels.clone(), corrected));
            }
            assert_eq!(
                restored.analyses, retained.analyses,
                "provenance admission must not rewrite retained evidence"
            );
            assert_eq!(restored.analyses[0].integrated_lufs, Some(-16.));
        }
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
    assert!(
        unexpected.is_empty(),
        "incorrect gain admission: {unexpected:?}"
    );
}

#[test]
fn imported_true_peak_cannot_justify_gain_above_a_known_sample_peak() {
    let file = ProgrammeFile {
        dsd_pcm_rate: 88200,
        assume_alac_layout: false,
        selection: None,
        path: "/music/last-frame.flac".into(),
        size: 42,
        mtime: 7,
        mtime_subseconds: Some(1),
        file_revision: "fixture-v1".into(),
    };
    // An unfinished interpolation tail can miss a final-frame sample peak.
    // Keep the external evidence intact while deriving safer playback headroom.
    for (sample_dbfs, true_dbtp, expected_db) in
        [(0.0, -68.8, 0.0), (-3.0, -20.0, -3.0), (-3.0, -1.0, -1.0)]
    {
        let analysis = FileAnalysis {
            path: file.path.clone(),
            source: "flaccompagnon".into(),
            size_bytes: file.size,
            modified_unix: file.mtime,
            integrated_lufs: Some(-36.0),
            source_data: Some(known_flac_source()),
            peak_dbfs: Some(sample_dbfs),
            true_peak_dbtp: Some(true_dbtp),
            ..Default::default()
        };
        let original = analysis.clone();
        let found = from_flaccompagnon(std::slice::from_ref(&analysis), &file).unwrap();
        let gain = aede_dsp::gain_with_headroom_db(18.0, found.true_peak).unwrap();
        assert!((gain + expected_db).abs() < 0.0001);
        assert_eq!(
            analysis, original,
            "source measurements retain their provenance"
        );
    }
}

#[test]
fn album_loudness_is_gated_as_a_programme_even_across_sample_rates() {
    let root = std::env::temp_dir().join(format!(
        "aede_loudness_{}_{}",
        std::process::id(),
        crate::clock::now_seconds()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let loud = root.join("loud.wav");
    let quiet = root.join("quiet.wav");
    wave(&loud, 48_000, 0.5);
    wave(&quiet, 44_100, 0.05);
    let first = measure_track(&loud).unwrap().unwrap();
    let second = measure_track(&quiet).unwrap().unwrap();
    let album = measure_programme(&[loud.as_path(), quiet.as_path()])
        .unwrap()
        .unwrap();
    assert!(album.integrated_lufs <= first.integrated_lufs + 0.2);
    assert!(album.integrated_lufs > second.integrated_lufs);
    assert!(
        (album.integrated_lufs - (first.integrated_lufs + second.integrated_lufs) / 2.0).abs()
            > 2.0
    );
    assert!(album.true_peak.unwrap() >= first.true_peak.unwrap() * 0.99);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn dsd_measurement_profiles_follow_source_signatures_instead_of_file_extensions() {
    let directory = crate::store_lock::test_support::Directory::new("dsd_identity_signatures");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures");
    for (index, name) in [
        "tone.dsf",
        "tone.dff",
        "sacd/raw-stereo.iso",
        "sacd/dst-stereo.iso",
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.path().join(format!("source-{index}.flac"));
        std::fs::copy(fixtures.join(name), &path).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut keys = std::collections::HashSet::new();
        for hz in [88200, 176400, 352800] {
            let rate = aede_audio::dsd::ListeningRate::from_hz(hz).unwrap();
            let file = identity_with_rate(&path, None, Default::default(), rate).unwrap();
            assert_eq!(file.dsd_pcm_rate, hz);
            assert!(keys.insert(file.key()));
        }
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
    let ordinary = directory.path().join("ordinary.dsf");
    wave(&ordinary, 48000, 0.1);
    let original = std::fs::read(&ordinary).unwrap();
    assert_eq!(
        identity(&ordinary).unwrap(),
        identity_with_rate(
            &ordinary,
            None,
            Default::default(),
            aede_audio::dsd::ListeningRate::Hz352800
        )
        .unwrap()
    );
    assert_eq!(std::fs::read(ordinary).unwrap(), original);
}

#[test]
fn a_current_flaccompagnon_silent_album_is_known_without_remeasurement() {
    let directory = crate::store_lock::test_support::Directory::new("silent_album_report");
    let path = directory.path().join("01.wav");
    wave(&path, 48000, 0.0);
    let paths = vec![path.clone()];
    let programme = aede_audio::loudness::ProgrammeCache::default()
        .measure(&paths, || Ok(()))
        .unwrap();
    assert!(programme.measurement().is_none());
    let evidence = programme
        .report(crate::PCM_DECODER_PROVENANCE, || Ok(()))
        .unwrap();
    let payload = serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"root":directory.path(),"files":[{"path":path,"album_loudness":evidence}]}});
    let imported = crate::analysis::parse_report(&payload.to_string()).unwrap();
    let cache = crate::conclusions::Conclusions {
        analyses: imported.files,
        ..Default::default()
    };
    let cache_path = crate::conclusions::conclusions_path(directory.path());
    crate::conclusions::save(&cache, &cache_path).unwrap();
    use super::super::{gain_plan::ReadyNormalization, normalization::Mode};
    let mut ready =
        ReadyNormalization::new(&paths, true, None, directory.path(), Mode::Album).unwrap();
    assert!(ready.prepare(0).unwrap().is_none());
    assert!(
        !ready.is_measuring(),
        "a current silent proof is not a cache miss"
    );
    let mut ready =
        ReadyNormalization::new(&paths, true, None, directory.path(), Mode::Album).unwrap();
    assert!(
        ready
            .prepare_album_gain(directory.path(), || Ok(()), || {}, || Ok(()))
            .unwrap()
            .is_none()
    );
    let plans = super::super::gain_plan::plan_normalization(
        &paths,
        true,
        None,
        directory.path(),
        Mode::Album,
    )
    .unwrap();
    assert!(plans.iter().all(Option::is_none));
    let retained = crate::conclusions::load(&cache_path).unwrap().unwrap();
    assert!(retained.loudness_programmes.is_empty());
    assert_eq!(retained.analyses.len(), 1);
}

#[test]
fn complete_flaccompagnon_album_evidence_is_preferred_then_expires_as_one_programme() {
    let directory = crate::store_lock::test_support::Directory::new("album_report");
    let a = directory.path().join("01.wav");
    let b = directory.path().join("02.wav");
    wave(&a, 48000, 0.1);
    wave(&b, 48000, 0.2);
    let paths = vec![a.clone(), b.clone()];
    let programme = aede_audio::loudness::ProgrammeCache::default()
        .measure(&paths, || Ok(()))
        .unwrap();
    let mut evidence = programme
        .report(crate::PCM_DECODER_PROVENANCE, || Ok(()))
        .unwrap();
    evidence["measurement"]["integrated_lufs"] = serde_json::json!(-25.);
    let payload = serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"root":directory.path().to_str().unwrap(),"files":[{"path":a.to_str().unwrap(),"album_loudness":evidence}]}});
    let imported = crate::analysis::parse_report(&payload.to_string()).unwrap();
    let cache = crate::conclusions::Conclusions {
        analyses: imported.files,
        ..Default::default()
    };
    crate::conclusions::save(
        &cache,
        &directory.path().join(crate::conclusions::CONCLUSIONS_FILE),
    )
    .unwrap();
    let plans = super::super::gain_plan::plan_normalization(
        &paths,
        true,
        None,
        directory.path(),
        super::super::normalization::Mode::Album,
    )
    .unwrap();
    assert_eq!(plans[0].unwrap().label, "FlacCompagnon album");
    assert_eq!(plans[0].unwrap().gain_db, 7.);
    assert_eq!(plans[1].unwrap().gain_db, 7.);
    let mut unrelated = cache.clone();
    for analysis in &mut unrelated.analyses {
        analysis.path = "/unrelated/source.wav".into();
    }
    crate::conclusions::save(
        &unrelated,
        &crate::conclusions::conclusions_path(directory.path()),
    )
    .unwrap();
    let outside = super::super::gain_plan::plan_normalization(
        &paths,
        true,
        None,
        directory.path(),
        super::super::normalization::Mode::Album,
    )
    .unwrap();
    assert_eq!(outside[0].unwrap().label, "measured album");
    crate::conclusions::save(
        &cache,
        &crate::conclusions::conclusions_path(directory.path()),
    )
    .unwrap();
    let mut ready = super::super::gain_plan::ReadyNormalization::new(
        &paths,
        true,
        None,
        directory.path(),
        super::super::normalization::Mode::Album,
    )
    .unwrap();
    assert_eq!(
        ready.prepare(0).unwrap().unwrap().label,
        "FlacCompagnon album"
    );
    let conclusions_path = crate::conclusions::conclusions_path(directory.path());
    let retained = std::fs::read(&conclusions_path).unwrap();
    let original_first = std::fs::read(&a).unwrap();
    wave(&b, 48000, 0.5);
    std::fs::File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new().set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
            ),
        )
        .unwrap();
    assert!(
        ready
            .prepare(1)
            .err()
            .expect("a changed source must refuse the active album's frozen gain")
            .to_string()
            .contains("audio programme changed after normalization was prepared")
    );
    assert_eq!(std::fs::read(conclusions_path).unwrap(), retained);
    assert_eq!(std::fs::read(&a).unwrap(), original_first);
    let fresh = super::super::gain_plan::plan_normalization(
        &paths,
        true,
        None,
        directory.path(),
        super::super::normalization::Mode::Album,
    )
    .unwrap();
    assert_eq!(fresh[0].unwrap().label, "measured album");
    assert_ne!(fresh[0].unwrap().gain_db, 7.);
}

#[test]
fn offline_album_unavailability_keeps_one_level_without_falling_back_to_track_tags() {
    use super::super::{
        gain_plan::{ReadyNormalization, plan_normalization},
        normalization::Mode,
    };
    use crate::conclusions::{self, Conclusions};
    use lofty::{
        config::WriteOptions,
        tag::{ItemKey, Tag, TagExt, TagType},
    };

    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/playback_fixtures/flac/playback-stereo.flac");
    let source_before = std::fs::read(&source).unwrap();
    let mut failures = Vec::new();
    for (name, album_gains, album_peaks, expected_album) in [
        ("track-only", [None, None], [None, None], None),
        ("partial-album", [Some("-6 dB"), None], [None, None], None),
        (
            "conflicting-album",
            [Some("-6 dB"), Some("-3 dB")],
            [None, None],
            None,
        ),
        (
            "complete-album",
            [Some("-6 dB"), Some("-6 dB")],
            [None, None],
            Some((-6., None)),
        ),
        (
            "different-peaks",
            [Some("+6 dB"), Some("+6 dB")],
            [Some("0.25"), Some("0.8")],
            Some((6., Some(0.8))),
        ),
        (
            "partial-peak",
            [Some("+6 dB"), Some("+6 dB")],
            [Some("0.25"), None],
            Some((6., None)),
        ),
        (
            "partial-overfull-peak",
            [Some("+6 dB"), Some("+6 dB")],
            [None, Some("1.2")],
            Some((6., Some(1.2))),
        ),
    ] {
        let directory = crate::store_lock::test_support::Directory::new(name);
        let paths = [
            directory.path().join("01.flac"),
            directory.path().join("02.flac"),
        ];
        for (index, path) in paths.iter().enumerate() {
            std::fs::copy(&source, path).unwrap();
            let mut tags = Tag::new(TagType::VorbisComments);
            assert!(tags.insert_text(
                ItemKey::ReplayGainTrackGain,
                ["-3 dB", "-9 dB"][index].into(),
            ));
            if let Some(gain) = album_gains[index] {
                assert!(tags.insert_text(ItemKey::ReplayGainAlbumGain, gain.into()));
            }
            if let Some(peak) = album_peaks[index] {
                assert!(tags.insert_text(ItemKey::ReplayGainAlbumPeak, peak.into()));
            }
            tags.save_to_path(path, WriteOptions::default()).unwrap();
            let actual = crate::tags::read(path).unwrap();
            assert_eq!(
                actual.first("replaygain_track_gain"),
                Some(["-3 dB", "-9 dB"][index])
            );
            assert_eq!(actual.first("replaygain_album_gain"), album_gains[index]);
            assert_eq!(actual.first("replaygain_album_peak"), album_peaks[index]);
        }
        let files = paths
            .iter()
            .map(|path| identity(path).unwrap())
            .collect::<Vec<_>>();
        let original = paths
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect::<Vec<_>>();
        let cache = Conclusions {
            loudness_programmes: vec![CachedProgramme {
                files: files.clone(),
                measurement: None,
                listening_stereo: false,
            }],
            ..Default::default()
        };
        let cache_path = conclusions::conclusions_path(directory.path());
        conclusions::save(&cache, &cache_path).unwrap();
        let cache_before = std::fs::read(&cache_path).unwrap();
        assert!(
            conclusions::load(&cache_path)
                .unwrap()
                .unwrap()
                .loudness_programmes[0]
                .measurement
                .is_none()
        );
        for mode in [Mode::Album, Mode::Track] {
            let expected = (0..paths.len())
                .map(|index| {
                    if mode == Mode::Track {
                        Some(("ReplayGain track", [-3., -9.][index], None))
                    } else {
                        expected_album.map(|(gain, peak)| ("ReplayGain album", gain, peak))
                    }
                })
                .collect::<Vec<_>>();
            let offline = plan_normalization(&paths, false, None, directory.path(), mode)
                .unwrap()
                .into_iter()
                .map(|plan| plan.map(|plan| (plan.label, plan.gain_db, plan.source_peak)))
                .collect::<Vec<_>>();
            if offline != expected {
                failures.push(format!(
                    "{name} {mode:?} offline: {offline:?} != {expected:?}"
                ));
            }
            let mut ready =
                ReadyNormalization::new(&paths, false, None, directory.path(), mode).unwrap();
            let mut live = Vec::new();
            for index in 0..paths.len() {
                live.push(
                    ready
                        .prepare(index)
                        .unwrap()
                        .map(|plan| (plan.label, plan.gain_db, plan.source_peak)),
                );
                assert!(
                    !ready.is_measuring(),
                    "current unavailable programme or exact tags need no measurement"
                );
                assert!(ready.finish_track(index, true).unwrap().is_none());
            }
            if live != expected {
                failures.push(format!("{name} {mode:?} Ready: {live:?} != {expected:?}"));
            }
            assert_eq!(std::fs::read(&cache_path).unwrap(), cache_before);
            for (index, path) in paths.iter().enumerate() {
                assert_eq!(std::fs::read(path).unwrap(), original[index]);
                assert_eq!(identity(path).unwrap(), files[index]);
            }
        }
    }
    assert_eq!(std::fs::read(source).unwrap(), source_before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
