use crate::{
    model::{Catalog, EntityKind},
    user::EntityRef,
};
fn catalogue(name: &str) -> Catalog {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/sacd");
    let path = root.join(name);
    crate::model::build(
        vec![crate::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: std::fs::metadata(&path).unwrap().len(),
            mtime: 0,
            tags: crate::tags::read(&path).unwrap(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![root.to_str().unwrap().into()],
        0,
        &[],
    )
}
#[test]
fn native_iso_builds_distinct_tracks_recordings_references_and_cached_roundtrip() {
    for name in ["raw-stereo.iso", "dst-stereo.iso", "dual-area.iso"] {
        let c = catalogue(name);
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.tracks.len(), 2);
        assert_eq!(c.recordings.len(), 2);
        assert_eq!(c.tracks[0].title, "Generated track 1");
        assert_eq!(c.tracks[1].title, "Generated track 2");
        assert_eq!(c.tracks[0].duration_ms, Some(26));
        assert_eq!(c.tracks[1].duration_ms, Some(53));
        assert_eq!(c.files[0].properties.duration_ms, Some(80));
        let a = EntityRef::of(&c, EntityKind::Track, 0).unwrap();
        let b = EntityRef::of(&c, EntityKind::Track, 1).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.resolve(&c), Some(0));
        assert_eq!(b.resolve(&c), Some(1));
        assert_eq!(
            EntityRef::new(EntityKind::Track, &c.files[0].path).resolve(&c),
            None,
            "an old whole-image favourite must not become the first track"
        );
        let copy = crate::store::from_json(&crate::store::to_json(&c)).unwrap();
        assert_eq!(copy.files[0].sacd, c.files[0].sacd);
        assert_eq!(copy.tracks[1].sacd, c.tracks[1].sacd);
        assert_eq!(b.resolve(&copy), Some(1));
    }
}

struct Temporary(std::path::PathBuf);
impl Temporary {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aede_sacd_catalogue_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn installed() -> (Temporary, Catalog) {
    let temp = Temporary::new();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
    std::fs::copy(source, temp.0.join("album.iso")).unwrap();
    let (catalog, report) = crate::scan::scan(
        std::slice::from_ref(&temp.0),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    (temp, catalog)
}
#[test]
fn source_toc_survives_reuse_unavailable_roots_and_legacy_refresh() {
    let (temp, catalog) = installed();
    let (cached, report) = crate::scan::scan(
        std::slice::from_ref(&temp.0),
        Some(&catalog),
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.reused, 1);
    assert_eq!(report.read, 0);
    assert_eq!(cached.tracks.len(), 2);
    assert_eq!(cached.tracks[1].sacd, catalog.tracks[1].sacd);
    let options = crate::scan::ScanOptions {
        unavailable_roots: vec![temp.0.clone()],
        ..Default::default()
    };
    let (preserved, report) = crate::scan::scan(
        std::slice::from_ref(&temp.0),
        Some(&cached),
        &options,
        |_| {},
    )
    .unwrap();
    assert_eq!(report.preserved, 1);
    assert_eq!(preserved.tracks.len(), 2);
    assert_eq!(preserved.files[0].sacd, catalog.files[0].sacd);
    let mut legacy = catalog.clone();
    legacy.files[0].sacd = None;
    legacy.tracks.truncate(1);
    legacy.tracks[0].sacd = None;
    let (refreshed, report) = crate::scan::scan(
        std::slice::from_ref(&temp.0),
        Some(&legacy),
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.read, 1);
    assert_eq!(report.reused, 0);
    assert_eq!(refreshed.tracks.len(), 2);
}
fn pcm(path: &std::path::Path, selection: Option<super::Selection>, skip: u64) -> Vec<f32> {
    let mut decoder =
        crate::playback::decoder::FileDecoder::open_selected(path, selection).unwrap();
    decoder.skip_frames(skip, || false).unwrap();
    let mut result = Vec::new();
    let mut block = vec![0.; 512 * usize::from(decoder.channels())];
    loop {
        let frames = decoder.read_frames(&mut block).unwrap();
        if frames == 0 {
            break;
        };
        result.extend_from_slice(&block[..frames * usize::from(decoder.channels())]);
    }
    result
}
#[test]
fn selected_pcm_and_waveforms_stop_at_track_boundaries_and_seek_relative_to_track() {
    for name in ["raw-stereo.iso", "dst-stereo.iso", "dual-area.iso"] {
        let c = catalogue(name);
        let path = std::path::Path::new(&c.files[0].path);
        for track in &c.tracks {
            let selection = track.sacd.unwrap();
            let samples = pcm(path, Some(selection), 0);
            assert_eq!(samples.len(), selection.frames as usize * 1176 * 2);
            assert_eq!(pcm(path, Some(selection), 91), samples[182..]);
            assert!(pcm(path, Some(selection), u64::from(selection.frames) * 1176).is_empty());
            let waveform = crate::playback::waveform::decode_selected(
                path,
                std::time::Duration::from_secs(10),
                Some(selection),
            )
            .unwrap();
            assert_eq!(waveform.duration_ms, selection.duration_ms());
            let mut stale = selection;
            stale.first_frame += 1;
            assert!(
                crate::playback::decoder::FileDecoder::open_selected(path, Some(stale)).is_err()
            );
        }
        assert_eq!(pcm(path, None, 0).len(), 6 * 1176 * 2);
    }
}
#[test]
fn personal_sources_remain_distinct_and_old_whole_image_records_stay_historical() {
    let (_temp, catalog) = installed();
    let mut data = crate::user::UserData::default();
    let a = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let b = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    data.entry(crate::user::LOCAL_USER, &a, 1).loved = true;
    data.entry(crate::user::LOCAL_USER, &b, 1).loved = false;
    let old = EntityRef::new(EntityKind::Track, &catalog.files[0].path);
    data.entry(crate::user::LOCAL_USER, &old, 1).note = Some("Historical programme".into());
    crate::user::reconcile(&mut data, &catalog);
    assert!(data.find(crate::user::LOCAL_USER, &a).unwrap().loved);
    assert!(!data.find(crate::user::LOCAL_USER, &b).unwrap().loved);
    assert!(data.find(crate::user::LOCAL_USER, &old).is_some());
    assert_eq!(old.resolve(&catalog), None);
    let recording_a = EntityRef::of(&catalog, EntityKind::Recording, 0).unwrap();
    let recording_b = EntityRef::of(&catalog, EntityKind::Recording, 1).unwrap();
    assert_ne!(recording_a, recording_b);
    assert_eq!(recording_b.resolve(&catalog), Some(1));
}
#[test]
fn generated_originals_keep_selections_and_whole_file_reports_are_not_track_reports() {
    let catalog = catalogue("dst-stereo.iso");
    assert!(
        crate::playlist::try_render(&catalog, &[1], None, crate::playlist::Style::Extended)
            .is_err()
    );
    let plan = crate::copy::plan(&catalog, &[1], &crate::copy::Recipe::default());
    assert_eq!(plan.items.len(), 1);
    assert!(plan.rejected.is_empty());
    assert_eq!(plan.items[0].sacd, catalog.tracks[1].sacd);
    assert_eq!(plan.items[0].relative.extension().unwrap(), "dff");
    assert_eq!(
        crate::analysis::export::report(&catalog, EntityKind::Track, 1),
        Err(crate::analysis::export::ExportError::MissingAnalysis)
    );
}
#[test]
fn catalogue_source_validation_refuses_duplicate_missing_and_fractional_coordinates() {
    use crate::json::Json;
    let c = catalogue("dst-stereo.iso");
    let encoded = crate::store::to_json(&c);
    for field in ["area", "track", "first_frame", "frames"] {
        for invalid in [
            Json::Num(0.5),
            Json::Num(-1.),
            Json::Num(4294967296.),
            Json::Null,
            Json::Str("1".into()),
        ] {
            let mut bad = encoded.clone();
            let Json::Obj(root) = &mut bad else {
                panic!("catalogue object")
            };
            let Json::Arr(tracks) = root.get_mut("track").unwrap() else {
                panic!("track table")
            };
            let Json::Obj(track) = &mut tracks[0] else {
                panic!("track row")
            };
            let Json::Obj(source) = track.get_mut("sacd").unwrap() else {
                panic!("source object")
            };
            source.insert(field.into(), invalid);
            assert!(crate::store::from_json(&bad).is_err(), "{field}");
        }
    }
    for duplicate in [false, true] {
        let mut bad = encoded.clone();
        let Json::Obj(root) = &mut bad else {
            panic!("catalogue object")
        };
        let Json::Arr(tracks) = root.get_mut("track").unwrap() else {
            panic!("track table")
        };
        if duplicate {
            let selection = tracks[0].get("sacd").unwrap().clone();
            tracks[1].set("sacd", selection);
            tracks[1].set("duration_ms", 26u64.into());
        } else {
            tracks.pop();
        }
        assert!(
            crate::store::from_json(&bad).is_err(),
            "duplicate={duplicate}"
        );
    }
    let mut legacy = crate::store::to_json(&Catalog::default());
    legacy.set("format_version", 1u32.into());
    assert!(crate::store::from_json(&legacy).is_ok());
    let mut incompatible = encoded;
    incompatible.set("format_version", (crate::store::FORMAT_VERSION + 1).into());
    assert!(crate::store::from_json(&incompatible).is_err());
}
#[test]
fn selected_loudness_does_not_reuse_or_replace_whole_programme_measurements() {
    use crate::playback::{gain_plan::ReadyNormalization, loudness, normalization::Mode};
    let (temp, catalog) = installed();
    let path = std::path::PathBuf::from(&catalog.files[0].path);
    let file = loudness::identity(&path).unwrap();
    let mut cache = crate::conclusions::Conclusions::default();
    let whole = loudness::CachedTrack {
        size: file.size,
        mtime: file.mtime,
        mtime_subseconds: file.mtime_subseconds,
        file_revision: file.file_revision.clone(),
        measurement: Some(loudness::Measurement {
            integrated_lufs: -10.,
            true_peak: Some(0.5),
        }),
    };
    cache.loudness_tracks.insert(file.key(), whole.clone());
    crate::conclusions::save(&cache, &crate::conclusions::conclusions_path(&temp.0)).unwrap();
    let paths = vec![path.clone(), path.clone()];
    let selections = catalog.tracks.iter().map(|t| t.sacd).collect::<Vec<_>>();
    let mut ready = ReadyNormalization::new(&paths, false, Some(&catalog), &temp.0, Mode::Track)
        .unwrap()
        .with_selections(&selections)
        .unwrap();
    for (index, &selection) in selections.iter().enumerate() {
        assert!(ready.prepare(index).unwrap().is_none());
        assert!(ready.is_measuring());
        let samples = pcm(&path, selection, 0);
        ready
            .observe_source(aede_dsp::PcmFormat::new(88200, 2).unwrap(), &samples)
            .unwrap();
        ready
            .finish_track(index, true)
            .unwrap()
            .unwrap()
            .save(&temp.0)
            .unwrap();
        ready.prepare(index).unwrap();
        assert!(
            !ready.is_measuring(),
            "a completed selected measurement must be reusable within the session"
        );
    }
    let loaded = crate::conclusions::load(&crate::conclusions::conclusions_path(&temp.0))
        .unwrap()
        .unwrap();
    assert_eq!(loaded.loudness_tracks.len(), 3);
    assert_eq!(loaded.loudness_tracks[&file.key()], whole);
    for selection in selections.into_iter().flatten() {
        assert!(
            loaded
                .loudness_tracks
                .contains_key(&selection.key(&file.path))
        );
    }
}

#[test]
fn whole_image_lyrics_are_not_attributed_to_each_sacd_track() {
    let mut catalog = catalogue("dst-stereo.iso");
    catalog.files[0].tags.insert(
        "lyrics".into(),
        vec!["Words for the complete programme".into()],
    );
    assert!(catalog.lyrics_of_track(0).is_none());
    assert!(catalog.lyrics_of_track(1).is_none());
    assert!(catalog.tracks_with_lyric("programme").is_empty());
}

#[test]
fn original_export_plans_and_playlists_keep_two_selected_tracks_and_never_touch_the_iso() {
    let (temp, catalog) = installed();
    let original = std::fs::read(&catalog.files[0].path).unwrap();
    let mut plan = crate::copy::plan(&catalog, &[1, 0, 1], &crate::copy::Recipe::default());
    assert!(plan.rejected.is_empty());
    assert_eq!(plan.items.len(), 2);
    assert_ne!(plan.items[0].relative, plan.items[1].relative);
    for item in &plan.items {
        let target = temp.0.join(item.relative.file_name().unwrap());
        let length = crate::copy::export_sacd(&item.source, item.sacd.unwrap(), &target).unwrap();
        assert_eq!(length, item.size);
        let mut actual = aede_audio::dsd::RawSource::open(&target).unwrap();
        assert_eq!(
            actual.info().samples,
            u64::from(item.sacd.unwrap().frames) * 37632
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = actual.next_chunk(|| Ok(())).unwrap() {
            bytes.extend(chunk.bytes)
        }
        assert_eq!(bytes.len() as u64, (length - 116));
    }
    plan.prepare_playlists(&catalog, &[1, 0, 1]).unwrap();
    let contents = plan
        .items
        .iter()
        .find_map(|item| item.contents.as_ref())
        .unwrap();
    let lines = crate::playlist::entry_lines(contents)
        .map(|(_, s)| s)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], lines[2]);
    assert_ne!(lines[0], lines[1]);
    assert!(!contents.contains(".iso"));
    assert_eq!(std::fs::read(&catalog.files[0].path).unwrap(), original);
}
#[test]
fn explicit_alac_policy_cannot_reuse_a_strict_cached_measurement() {
    use crate::playback::{gain_plan::ReadyNormalization, loudness, normalization::Mode};
    let (temp, catalog) = installed();
    let path = std::path::PathBuf::from(&catalog.files[0].path);
    let strict = loudness::identity(&path).unwrap();
    let assumed = loudness::identity_decoding(
        &path,
        None,
        aede_audio::decode::DecodeOptions {
            assume_alac_layout: true,
        },
    )
    .unwrap();
    assert_ne!(strict.key(), assumed.key());
    let mut cache = crate::conclusions::Conclusions::default();
    cache.loudness_tracks.insert(
        strict.key(),
        loudness::CachedTrack {
            size: strict.size,
            mtime: strict.mtime,
            mtime_subseconds: strict.mtime_subseconds,
            file_revision: strict.file_revision.clone(),
            measurement: Some(loudness::Measurement {
                integrated_lufs: -10.,
                true_peak: Some(0.5),
            }),
        },
    );
    crate::conclusions::save(&cache, &crate::conclusions::conclusions_path(&temp.0)).unwrap();
    let paths = vec![path];
    let mut session = ReadyNormalization::new(&paths, false, None, &temp.0, Mode::Track)
        .unwrap()
        .with_decode_options(aede_audio::decode::DecodeOptions {
            assume_alac_layout: true,
        })
        .unwrap();
    assert!(session.prepare(0).unwrap().is_none());
    assert!(session.is_measuring());
}

#[test]
fn selected_sacd_pcm_plans_keep_target_names_selections_playlists_and_safe_size_estimates() {
    let catalog = catalogue("dst-stereo.iso");
    for target in [
        crate::copy::transcode::Target::Wav,
        crate::copy::transcode::Target::Flac,
    ] {
        let recipe = crate::copy::Recipe {
            convert: Some(target),
            ..Default::default()
        };
        let mut plan = crate::copy::plan(&catalog, &[1, 0, 1], &recipe);
        assert!(plan.rejected.is_empty());
        assert_eq!(plan.items.len(), 2);
        for item in &plan.items {
            assert_eq!(item.relative.extension().unwrap(), target.extension());
            assert_eq!(item.convert, Some(target));
            assert!(item.sacd.is_some());
            let pcm = crate::copy::sacd_pcm_size(item.sacd.unwrap(), Some(2)).unwrap();
            assert!(item.size >= pcm);
        }
        plan.prepare_playlists(&catalog, &[1, 0, 1]).unwrap();
        let playlist = plan.items.iter().find_map(|i| i.contents.as_ref()).unwrap();
        assert_eq!(
            playlist
                .matches(&format!(".{}", target.extension()))
                .count(),
            3
        );
    }
    let rejected = crate::copy::plan(
        &catalog,
        &[0],
        &crate::copy::Recipe {
            convert: Some(crate::copy::transcode::Target::Mp3),
            ..Default::default()
        },
    );
    assert_eq!(rejected.rejected.len(), 1);
}
