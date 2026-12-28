use super::*;
use crate::model::EntityKind;
use crate::user::EntityRef;

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data-images")
        .join(name)
}

#[test]
fn independent_iso_and_udf_images_expose_exact_audio_members_without_source_changes() {
    for (name, filesystem) in [
        ("iso9660.iso", "rock-ridge"),
        ("joliet.iso", "joliet"),
        ("rock-ridge.iso", "rock-ridge"),
        ("multi-extent.iso", "rock-ridge"),
        ("udf102.iso", "udf-1.02"),
        ("bridge.iso", "udf-1.02"),
    ] {
        let path = fixture(name);
        let before = std::fs::read(&path).unwrap();
        let metadata = inspect(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(metadata.filesystem, filesystem, "{name}");
        assert_eq!(metadata.entries.len(), 2, "{name}");
        let flac = metadata
            .entries
            .iter()
            .find(|e| e.path.to_ascii_lowercase().ends_with(".flac"))
            .unwrap();
        assert_eq!(
            flac.path,
            if name == "iso9660.iso" {
                "ALBUM/01 FIRST.FLAC"
            } else {
                "Album/01 First.flac"
            }
        );
        let child = Materialized::open(&path, &flac.path, flac.size).unwrap();
        assert_eq!(
            std::fs::read(child.path()).unwrap(),
            std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac"))
                .unwrap()
        );
        let staged_path = child.path().to_owned();
        drop(child);
        assert!(!staged_path.exists());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(metadata.entries.iter().any(|e| e.path
            == if name == "iso9660.iso" {
                "ALBUM/02 T.WAV"
            } else {
                "Album/02 Été.wav"
            }));
    }
}

#[test]
fn data_images_build_distinct_stable_tracks_and_survive_cached_roundtrip_and_rescan() {
    let temporary =
        crate::copy::TemporaryOutput::new(&std::env::temp_dir().join("aede-image-test.iso"))
            .unwrap();
    std::fs::copy(fixture("bridge.iso"), temporary.path()).unwrap();
    let root = temporary.path().parent().unwrap().to_owned();
    let (catalog, report) = crate::scan::scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(catalog.files.len(), 1);
    assert_eq!(catalog.tracks.len(), 2);
    assert_eq!(catalog.recordings.len(), 2);
    assert!(
        catalog
            .tracks
            .iter()
            .all(|t| t.image_member.is_some() && t.sacd.is_none())
    );
    assert_eq!(Path::new(&catalog.files[0].path), temporary.path());
    let references: Vec<_> = catalog
        .tracks
        .iter()
        .map(|t| EntityRef::of(&catalog, EntityKind::Track, t.id).unwrap())
        .collect();
    assert_ne!(references[0], references[1]);
    assert!(
        EntityRef::new(EntityKind::Track, &catalog.files[0].path)
            .resolve(&catalog)
            .is_none()
    );
    let stored = crate::store::to_json(&catalog);
    assert_eq!(stored.field_u32("format_version"), Some(3));
    let copy = crate::store::from_json(&stored).unwrap();
    let mut legacy = stored.clone();
    legacy.set("recording", crate::json::Json::Arr(Vec::new()));
    let migrated = crate::store::from_json(&legacy).unwrap();
    assert_eq!(migrated.files.len(), 1);
    assert_eq!(migrated.recordings.len(), 2);
    for (track, reference) in migrated.tracks.iter().zip(&references) {
        assert_eq!(reference.resolve(&migrated), Some(track.id));
        let recording = migrated.recording(track.recording_id).unwrap();
        assert_eq!(recording.track_ids, [track.id]);
        assert_eq!(recording.title, track.title);
    }
    let (rescanned, report) = crate::scan::scan(
        std::slice::from_ref(&root),
        Some(&copy),
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.reused, 1);
    assert_eq!(report.read, 0);
    for (index, reference) in references.iter().enumerate() {
        assert_eq!(reference.resolve(&copy), Some(index as u32));
        assert_eq!(reference.resolve(&rescanned), Some(index as u32));
    }
}

#[test]
fn unsupported_udf_revisions_do_not_fall_back_to_another_namespace() {
    let failure = inspect(&fixture("udf150.iso")).unwrap_err();
    assert!(failure.to_string().contains("UDF 1.02"), "{failure}");
}

#[test]
fn image_members_refuse_traversal_stale_sizes_missing_names_and_nested_sacd() {
    for name in [
        "",
        "/song.flac",
        "../song.flac",
        "Album/../song.flac",
        "C:/song.flac",
        "A\\song.flac",
        "A//song.flac",
        "A/\0song.flac",
    ] {
        assert!(!valid_member(name), "{name:?}");
        assert!(Materialized::open(&fixture("bridge.iso"), name, 0).is_err());
    }
    let metadata = inspect(&fixture("bridge.iso")).unwrap();
    let entry = &metadata.entries[0];
    assert!(Materialized::open(&fixture("bridge.iso"), &entry.path, entry.size + 1).is_err());
    assert!(Materialized::open(&fixture("bridge.iso"), "missing.flac", entry.size).is_err());
    let sacd = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/raw-stereo.iso");
    assert!(inspect(&sacd).is_err());
    assert!(crate::tags::read(&sacd).unwrap().sacd.is_some());
}

#[test]
fn catalog_refuses_missing_duplicate_traversing_or_nested_image_coordinates() {
    let path = fixture("bridge.iso");
    let catalog = crate::model::build(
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
        vec![path.parent().unwrap().to_str().unwrap().into()],
        0,
        &[],
    );
    let original = crate::store::to_json(&catalog);
    for member in ["../outside.flac", "absent.flac", "Album/02 Été.wav"] {
        let mut changed = original.clone();
        if let crate::json::Json::Obj(root) = &mut changed
            && let Some(crate::json::Json::Arr(rows)) = root.get_mut("track")
        {
            rows[0].set("image_member", member.into());
        }
        assert!(crate::store::from_json(&changed).is_err());
    }
}

fn decoded(mut decoder: crate::playback::decoder::FileDecoder) -> Vec<f64> {
    let channels = usize::from(decoder.channels());
    let mut block = vec![0.; 37 * channels];
    let mut samples = Vec::new();
    loop {
        let frames = decoder.read_frames(&mut block).unwrap();
        if frames == 0 {
            break;
        }
        samples.extend_from_slice(&block[..frames * channels]);
    }
    samples
}

#[test]
fn member_playback_and_waveform_match_the_independent_encoded_original() {
    let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let expected = decoded(crate::playback::decoder::FileDecoder::open(&original).unwrap());
    for name in [
        "iso9660.iso",
        "joliet.iso",
        "rock-ridge.iso",
        "multi-extent.iso",
        "udf102.iso",
        "bridge.iso",
    ] {
        let path = fixture(name);
        let metadata = inspect(&path).unwrap();
        let flac = metadata
            .entries
            .iter()
            .find(|entry| entry.tags.properties.codec == "flac")
            .unwrap();
        let decoder = crate::playback::decoder::FileDecoder::open_image_member(
            &path,
            flac,
            Default::default(),
            Default::default(),
        )
        .unwrap();
        assert_eq!(decoded(decoder), expected, "{name}");
        let envelope = crate::playback::waveform::decode_catalogue(
            &path,
            std::time::Duration::from_secs(5),
            None,
            Some(flac),
            None,
        )
        .unwrap();
        let reference =
            crate::playback::waveform::decode(&original, std::time::Duration::from_secs(5))
                .unwrap();
        assert_eq!(envelope.duration_ms, reference.duration_ms);
        assert_eq!(envelope.peaks, reference.peaks);
    }
}

#[test]
fn cancelled_staging_is_refused_and_playback_does_not_retain_unrelated_large_tags() {
    let path = fixture("bridge.iso");
    let mut member = inspect(&path).unwrap().entries.remove(0);
    let mut calls = 0;
    let result = Materialized::open_cancellable(&path, &member.path, member.size, || {
        calls += 1;
        calls > 1
    });
    assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::Interrupted));
    member
        .tags
        .fields
        .insert("lyrics".into(), vec!["text".repeat(100_000)]);
    member.tags.insert("replaygain_track_gain", "-6 dB");
    let captured = member.for_playback().unwrap();
    assert!(captured.tags.first("lyrics").is_none());
    assert_eq!(captured.tags.first("replaygain_track_gain"), Some("-6 dB"));
    member
        .tags
        .fields
        .insert("title".into(), vec!["t".repeat(16385)]);
    assert!(member.for_playback().is_err());
}

#[test]
fn staging_observes_cancellation_after_the_final_member_read() {
    let path = fixture("bridge.iso");
    let original = std::fs::read(&path).unwrap();
    let mut source = File::open(&path).unwrap();
    let layout = layout(&mut source).unwrap();
    let member = layout
        .members
        .iter()
        .find(|member| member.path.ends_with(".wav"))
        .unwrap();
    assert_eq!(member.extents.len(), 1);
    let end = member.extents[0].0 + member.size;
    let mut observed = source.try_clone().unwrap();
    // A cloned descriptor observes the actual I/O completion, independently
    // of how often staging chooses to poll its cancellation callback.
    let staged = materialize(&mut source, member, || {
        observed.stream_position().unwrap() >= end
    });
    assert!(matches!(staged, Err(error) if error.kind() == io::ErrorKind::Interrupted));
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn selected_members_cannot_be_substituted_with_the_whole_image_in_portable_exports() {
    let path = fixture("bridge.iso");
    let catalog = crate::model::build(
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
        vec![path.parent().unwrap().to_str().unwrap().into()],
        0,
        &[],
    );
    let ids = catalog
        .tracks
        .iter()
        .map(|track| track.id)
        .collect::<Vec<_>>();
    assert!(
        crate::playlist::try_render(&catalog, &ids, None, crate::playlist::Style::Extended)
            .is_err()
    );
    let plan = crate::copy::plan(&catalog, &ids, &Default::default());
    assert_eq!(plan.items.len(), 2);
    assert!(plan.rejected.is_empty());
    assert_ne!(plan.items[0].relative, plan.items[1].relative);
    for item in &plan.items {
        let selection = item.image_member.as_ref().unwrap();
        assert_eq!(item.size, selection.size);
        assert!(item.size < catalog.files[0].size);
        assert!(item.sacd.is_none());
        assert_ne!(item.source_key().unwrap(), catalog.files[0].path);
    }
}

#[test]
fn member_normalization_uses_its_own_tags_without_learning_whole_image_measurements() {
    use crate::playback::{gain_plan::ReadyNormalization, normalization::Mode};
    let path = fixture("bridge.iso");
    let mut members = inspect(&path).unwrap().entries;
    members[0].tags.fields.clear();
    members[1].tags.fields.clear();
    members[0].tags.insert("replaygain_track_gain", "-6 dB");
    let paths = [path.clone(), path.clone()];
    let temporary =
        crate::copy::TemporaryOutput::new(&std::env::temp_dir().join("aede-image-gains")).unwrap();
    let selections = members
        .iter()
        .map(|m| Some(m.for_playback().unwrap()))
        .collect::<Vec<_>>();
    let mut ready = ReadyNormalization::new(
        &paths,
        false,
        None,
        temporary.path().parent().unwrap(),
        Mode::Track,
    )
    .unwrap()
    .with_image_members(&selections)
    .unwrap();
    let gain = ready.prepare(0).unwrap().unwrap();
    assert_eq!(gain.label, "ReplayGain track");
    assert!(gain.gain_db < -5. && gain.gain_db > -8.);
    assert!(!ready.is_measuring());
    assert!(ready.finish_track(0, true).unwrap().is_none());
    assert!(
        ready.prepare(1).unwrap().is_none(),
        "a sibling cannot inherit another member's gain"
    );
    assert!(!ready.is_measuring());
    assert!(ready.finish_track(1, true).unwrap().is_none());
}

#[test]
fn a_stably_unsupported_replacement_image_is_reported_instead_of_retaining_stale_tracks() {
    let temporary =
        crate::copy::TemporaryOutput::new(&std::env::temp_dir().join("aede-image-replaced.iso"))
            .unwrap();
    let path = temporary.path();
    std::fs::copy(fixture("bridge.iso"), path).unwrap();
    let root = path.parent().unwrap().to_owned();
    let (before, _) = crate::scan::scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(before.tracks.len(), 2);
    std::fs::copy(fixture("udf150.iso"), path).unwrap();
    let options = crate::scan::ScanOptions {
        force_read: true,
        ..Default::default()
    };
    let (after, report) =
        crate::scan::scan(std::slice::from_ref(&root), Some(&before), &options, |_| {}).unwrap();
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.preserved, 0);
    assert!(after.files.is_empty());
    assert!(after.tracks.is_empty());
}
