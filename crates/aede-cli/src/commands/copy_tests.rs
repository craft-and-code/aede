use super::*;

fn args(words: &[&str]) -> Args {
    Args::parse(words.iter().map(|w| w.to_string()))
}

fn recipe(convert: Option<Target>) -> Recipe {
    Recipe {
        dsd_pcm_rate: Default::default(),
        extras: Extras::default(),
        restrict_names: false,
        convert,
        quality: None,
    }
}

#[test]
fn how_many_files_at_once_follows_the_work_and_not_the_machine() {
    // A plain copy is a queue at one device — one card, one stick, one slow
    // drive — and several writers on it seek against each other rather than
    // going faster. `--verify`, which reads back what it just wrote, makes
    // that worse still.
    assert_eq!(
        workers(&args(&["copy", "/out"]), &recipe(None), 900).unwrap(),
        1
    );

    // Encoding is arithmetic: each file is an ffmpeg run that no other file
    // waits on, and one at a time leaves most of the machine idle.
    let encoding = workers(&args(&["copy", "/out"]), &recipe(Some(Target::Mp3)), 900).unwrap();
    assert!(encoding >= 1, "at least one");
    assert_eq!(
        encoding,
        aede_core::scan::resolve_threads(0),
        "as many as the machine offers"
    );

    // And the person copying to an NVMe, or encoding on a laptop they still
    // want to use, overrides it in either direction.
    assert_eq!(
        workers(&args(&["copy", "/out", "--threads=6"]), &recipe(None), 900).unwrap(),
        6
    );
    assert_eq!(
        workers(
            &args(&["copy", "/out", "--threads=1"]),
            &recipe(Some(Target::Mp3)),
            900
        )
        .unwrap(),
        1
    );

    // Never more workers than there is work: eight threads over three files
    // is five threads spawned to find an empty queue.
    assert_eq!(
        workers(&args(&["copy", "/out", "--threads=8"]), &recipe(None), 3).unwrap(),
        3
    );
    // And an empty plan still asks for one, rather than for none.
    assert_eq!(
        workers(&args(&["copy", "/out", "--threads=8"]), &recipe(None), 0).unwrap(),
        1
    );
}

#[test]
fn quality_is_validated_for_the_selected_encoder() {
    for (target, setting) in [
        (Target::Mp3, "V10"),
        (Target::Mp3, "q6"),
        (Target::Vorbis, "V0"),
        (Target::Opus, "V0"),
        (Target::Aac, "q10"),
    ] {
        assert!(
            quality(&args(&["copy", "/out", "--quality", setting]), Some(target)).is_err(),
            "{target:?}: {setting}"
        );
    }
    assert_eq!(
        quality(
            &args(&["copy", "/out", "--quality", "V9"]),
            Some(Target::Mp3)
        )
        .unwrap(),
        Some(Quality::Variable(9))
    );
}

#[test]
fn free_space_keeps_the_available_column_on_named_network_volumes() {
    let header = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
    for (row, expected) in [
        (
            "/dev/disk1 1024 768 256 75% /Volumes/Player",
            Some(256 * 1024),
        ),
        (
            "//nas/Music Archive 1024 768 256 75% /Volumes/Music Archive",
            Some(256 * 1024),
        ),
        (
            "//nas/Archive 2025 1024 768 256 75% /Volumes/Archive 2025",
            Some(256 * 1024),
        ),
        (
            "//nas/Archive 20 19 1 95% Collection 1024 768 256 75% /Volumes/Archive",
            None,
        ),
        (
            "/dev/disk1 1024 768 256 75% /Volumes/Archive 20 19 1 95% Collection",
            None,
        ),
        ("/dev/disk1 1024 1030 -6 101% /Volumes/Full", Some(0)),
        ("/dev/disk1 1024 768 unknown 75% /Volumes/Player", None),
        (
            "/dev/disk1 18446744073709551615 0 18446744073709551615 0% /",
            None,
        ),
        ("", None),
    ] {
        assert_eq!(parse_available_space(&format!("{header}{row}\n")), expected);
    }
}

#[test]
fn a_complete_copy_can_resume_when_only_a_little_space_remains() {
    let directory =
        std::env::temp_dir().join(format!("aede_copy_full_resume_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("track.flac"), [42; 1024]).unwrap();
    let plan = Plan {
        items: vec![Item {
            image_member: None,
            sacd: None,
            source: PathBuf::from("source.flac"),
            relative: PathBuf::from("track.flac"),
            size: 1024,
            kind: ItemKind::Audio,
            convert: None,
            contents: None,
        }],
        ..Default::default()
    };
    let options = args(&["copy", "/out"]);
    assert!(room_for_available(&plan, &directory, &options, 1, Some(100)).is_ok());
    let verified = args(&["copy", "/out", "--verify-existing"]);
    assert!(room_for_available(&plan, &directory, &verified, 1, Some(100)).is_ok());
    let replaced = args(&["copy", "/out", "--replace"]);
    assert!(room_for_available(&plan, &directory, &replaced, 1, Some(100)).is_err());
    std::fs::remove_file(directory.join("track.flac")).unwrap();
    assert!(room_for_available(&plan, &directory, &options, 1, Some(100)).is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn an_existing_derivative_is_verified_only_with_a_current_source() {
    let scratch =
        copy::TemporaryOutput::new(&std::env::temp_dir().join("copy-verify-image")).unwrap();
    let source = scratch.path().with_extension("iso");
    let destination = scratch.path().with_extension("dff");
    std::fs::write(scratch.path(), b"fresh derivative").unwrap();
    std::fs::write(&destination, b"fresh derivative").unwrap();
    std::fs::write(&source, b"source image").unwrap();
    let snapshot = std::fs::metadata(&source).unwrap();
    let confirm = || copy::validate_source_snapshot(&source, &snapshot);
    assert!(matches!(
        check_existing_derivative(scratch.path(), &destination, confirm, "different output"),
        Ok(copy::Wrote::Skipped)
    ));

    std::fs::write(&source, b"changed source image").unwrap();
    let error =
        check_existing_derivative(scratch.path(), &destination, confirm, "different output")
            .unwrap_err();
    assert!(error.contains("source changed"), "{error}");
    assert_eq!(std::fs::read(&destination).unwrap(), b"fresh derivative");
}

#[test]
fn existing_encoded_comparisons_budget_concurrent_temporary_outputs() {
    let directory =
        std::env::temp_dir().join(format!("aede_copy_compare_space_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir(&directory).unwrap();
    let mut plan = Plan::default();
    for size in [1000, 2000, 3000] {
        let relative = PathBuf::from(format!("{size}.mp3"));
        std::fs::write(directory.join(&relative), b"existing encoded file").unwrap();
        plan.items.push(Item {
            image_member: None,
            sacd: None,
            source: PathBuf::from("source.flac"),
            relative,
            size,
            kind: ItemKind::Audio,
            convert: Some(Target::Mp3),
            contents: None,
        });
    }
    let options = args(&["copy", "/out", "--verify-existing"]);
    assert_eq!(pending_bytes(&plan, &directory, &options, 1).unwrap(), 3000);
    assert_eq!(pending_bytes(&plan, &directory, &options, 2).unwrap(), 5000);
    assert_eq!(pending_bytes(&plan, &directory, &options, 3).unwrap(), 6000);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn existing_sacd_exports_budget_temporary_comparison_space() {
    let directory =
        std::env::temp_dir().join(format!("aede_copy_sacd_space_{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("track.dff"), [0; 1024]).unwrap();
    let plan = Plan {
        items: vec![Item {
            image_member: None,
            sacd: Some(aede_core::sacd::Selection {
                area: 0,
                track: 0,
                first_frame: 150,
                frames: 2,
            }),
            source: PathBuf::from("source.iso"),
            relative: PathBuf::from("track.dff"),
            size: 1024,
            kind: ItemKind::Audio,
            convert: None,
            contents: None,
        }],
        ..Default::default()
    };
    assert!(room_for_available(&plan, &directory, &args(&["copy", "/out"]), 1, Some(100)).is_ok());
    let verified = args(&["copy", "/out", "--verify-existing"]);
    assert_eq!(
        pending_bytes(&plan, &directory, &verified, 1).unwrap(),
        1024
    );
    assert!(room_for_available(&plan, &directory, &verified, 1, Some(100)).is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn generated_playlists_can_be_verified_published_and_resumed_without_an_encoder() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede_copy_verified_playlist_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();
    let mut item = Item {
        image_member: None,
        sacd: None,
        source: PathBuf::from("selected tracks"),
        relative: PathBuf::from("Album").join("selection.m3u8"),
        size: 0,
        kind: ItemKind::Other,
        convert: None,
        contents: Some("#EXTM3U\n01.mp3\n".into()),
    };
    let target = directory.join(&item.relative);
    assert_eq!(
        write_one(&item, &directory, true, false, false, &recipe(None), None).unwrap(),
        copy::Wrote::Copied
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"#EXTM3U\n01.mp3\n");
    assert_eq!(
        write_one(&item, &directory, true, false, false, &recipe(None), None).unwrap(),
        copy::Wrote::Skipped
    );
    item.contents = Some("#EXTM3U\n02.mp3\n".into());
    assert!(write_one(&item, &directory, true, false, false, &recipe(None), None).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"#EXTM3U\n01.mp3\n");
    assert_eq!(
        write_one(&item, &directory, true, true, false, &recipe(None), None).unwrap(),
        copy::Wrote::Copied
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"#EXTM3U\n02.mp3\n");
    assert_eq!(
        std::fs::read_dir(target.parent().unwrap()).unwrap().count(),
        1
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn copy_publishes_playlists_only_after_the_audio_can_be_copied_or_resumed() {
    let scratch = copy::TemporaryOutput::new(&std::env::temp_dir().join("copy-playlists")).unwrap();
    let root = scratch.path().parent().unwrap();
    let destination = root.join("destination");
    std::fs::create_dir(&destination).unwrap();
    let original_playlist = destination.join("companion.m3u8");
    std::fs::write(&original_playlist, "old.flac\n").unwrap();
    let ready = root.join("ready.flac");
    let missing = root.join("missing.flac");
    std::fs::write(&ready, b"ready").unwrap();

    let audio = |source: &Path, relative: &str| Item {
        image_member: None,
        sacd: None,
        source: source.into(),
        relative: relative.into(),
        size: 5,
        kind: ItemKind::Audio,
        convert: None,
        contents: None,
    };
    let playlist = |relative: &str| Item {
        kind: ItemKind::Other,
        contents: Some("ready.flac\nmissing.flac\n".into()),
        ..audio(Path::new(relative), relative)
    };
    let plan = Plan {
        items: vec![
            audio(&ready, "ready.flac"),
            playlist("companion.m3u8"),
            playlist("aede-selection.m3u8"),
            audio(&missing, "missing.flac"),
        ],
        ..Default::default()
    };
    let options = args(&["copy", "/out", "--replace"]);
    assert!(run(&plan, &destination, &options, &recipe(None), None, 2).is_err());
    assert_eq!(
        std::fs::read(destination.join("ready.flac")).unwrap(),
        b"ready"
    );
    assert_eq!(
        std::fs::read_to_string(&original_playlist).unwrap(),
        "old.flac\n"
    );
    assert!(!destination.join("aede-selection.m3u8").exists());

    std::fs::write(&missing, b"found").unwrap();
    run(&plan, &destination, &options, &recipe(None), None, 2).unwrap();
    for name in ["companion.m3u8", "aede-selection.m3u8"] {
        assert_eq!(
            std::fs::read_to_string(destination.join(name)).unwrap(),
            "ready.flac\nmissing.flac\n"
        );
    }
}

#[test]
fn complete_encoded_outputs_resume_without_an_available_encoder() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede_copy_encoded_resume_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let item = Item {
        image_member: None,
        sacd: None,
        source: PathBuf::from("source.flac"),
        relative: PathBuf::from("track.mp3"),
        size: 1000,
        kind: ItemKind::Audio,
        convert: Some(Target::Mp3),
        contents: None,
    };
    let target = directory.join(&item.relative);
    std::fs::write(&target, b"existing encoded file").unwrap();
    assert_eq!(
        write_one(
            &item,
            &directory,
            true,
            false,
            false,
            &recipe(Some(Target::Mp3)),
            None,
        )
        .unwrap(),
        copy::Wrote::Skipped
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"existing encoded file");
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_pending_conversion_refuses_a_source_that_is_now_lossy() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede_copy_changed_codec_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let source = directory.join("source.flac");
    let lossy = include_bytes!("../../../aede-core/tests/fixtures/track.mp3");
    std::fs::write(&source, lossy).unwrap();
    let item = Item {
        image_member: None,
        sacd: None,
        source,
        relative: PathBuf::from("output.opus"),
        size: 1000,
        kind: ItemKind::Audio,
        convert: Some(Target::Opus),
        contents: None,
    };
    let target = directory.join(&item.relative);
    std::fs::write(&target, b"existing output").unwrap();
    let policy = recipe(item.convert);
    let unavailable_encoder = directory.join("unused-test-encoder");

    for (replace, verify_existing) in [(true, false), (false, true)] {
        let error = write_one(
            &item,
            &directory,
            false,
            replace,
            verify_existing,
            &policy,
            unavailable_encoder.to_str(),
        )
        .unwrap_err();
        assert!(error.contains("source is no longer lossless"), "{error}");
        assert_eq!(std::fs::read(&target).unwrap(), b"existing output");
        assert_eq!(std::fs::read(&item.source).unwrap(), lossy);
    }
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn native_sacd_tracks_can_be_written_verified_resumed_and_compared_without_an_encoder() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso")
        .canonicalize()
        .unwrap();
    let directory = std::env::temp_dir().join(format!("aede-copy-sacd-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let (catalog, report) = aede_core::scan::scan(
        &[source.parent().unwrap().to_path_buf()],
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty());
    let tracks = catalog
        .tracks
        .iter()
        .filter(|t| std::path::Path::new(&catalog.file(t.file_id).unwrap().path) == source)
        .map(|t| t.id)
        .collect::<Vec<_>>();
    let plan = copy::plan(&catalog, &tracks, &recipe(None));
    assert_eq!(plan.items.len(), 2);
    for item in &plan.items {
        assert_eq!(
            write_one(item, &directory, true, false, false, &recipe(None), None).unwrap(),
            copy::Wrote::Copied
        );
        assert_eq!(
            write_one(item, &directory, true, false, true, &recipe(None), None).unwrap(),
            copy::Wrote::Skipped
        );
        let path = directory.join(&item.relative);
        let original = std::fs::read(&path).unwrap();
        assert_eq!(
            write_one(item, &directory, false, false, false, &recipe(None), None).unwrap(),
            copy::Wrote::Skipped
        );
        let mut stale = item.clone();
        stale.sacd.as_mut().unwrap().first_frame += 1;
        assert!(write_one(&stale, &directory, false, false, false, &recipe(None), None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut altered = original.clone();
        *altered.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &altered).unwrap();
        assert!(write_one(item, &directory, true, false, true, &recipe(None), None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), altered);
        assert_eq!(
            write_one(item, &directory, true, true, false, &recipe(None), None).unwrap(),
            copy::Wrote::Copied
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn staged_dff_exports_convert_to_pcm_wav_without_an_encoder() {
    let directory =
        std::env::temp_dir().join(format!("aede-staged-dff-pcm-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
    let staged = directory.join("source.dff");
    let _ = std::fs::remove_file(&staged);
    copy::export_sacd(
        &source,
        aede_core::sacd::Selection {
            area: 0,
            track: 0,
            first_frame: 150,
            frames: 2,
        },
        &staged,
    )
    .unwrap();
    let item = Item {
        image_member: None,
        sacd: None,
        source: staged,
        relative: PathBuf::from("output.wav"),
        size: 20000,
        kind: ItemKind::Audio,
        convert: Some(Target::Wav),
        contents: None,
    };
    let _ = std::fs::remove_file(directory.join(&item.relative));
    assert_eq!(
        write_one(
            &item,
            &directory,
            true,
            false,
            false,
            &recipe(Some(Target::Wav)),
            None
        )
        .unwrap(),
        copy::Wrote::Copied
    );
    let properties = aede_core::tags::read(&directory.join(&item.relative))
        .unwrap()
        .properties;
    assert_eq!(properties.sample_rate, Some(88200));
    assert_eq!(properties.bit_depth, Some(24));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn image_member_copies_preserve_original_bytes_and_verify_resume_before_replacement() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures");
    let expected = std::fs::read(fixtures.join("track.flac")).unwrap();
    let scratch =
        copy::TemporaryOutput::new(&std::env::temp_dir().join("image-copy.flac")).unwrap();
    let directory = scratch.path().parent().unwrap();
    for name in ["joliet.iso", "udf102.iso", "multi-extent.iso"] {
        let source = directory.join(name);
        std::fs::copy(
            fixtures.parent().unwrap().join("data-images").join(name),
            &source,
        )
        .unwrap();
        let image_bytes = std::fs::read(&source).unwrap();
        let metadata = aede_core::data_image::inspect(&source).unwrap();
        let member = metadata
            .entries
            .iter()
            .find(|entry| entry.tags.properties.codec == "flac")
            .unwrap();
        let mut item = Item {
            image_member: Some(member.selection()),
            sacd: None,
            source: source.clone(),
            relative: PathBuf::from(format!("{name}.flac")),
            size: member.size,
            kind: ItemKind::Audio,
            convert: None,
            contents: None,
        };
        assert_eq!(
            write_one(&item, directory, true, false, false, &recipe(None), None).unwrap(),
            copy::Wrote::Copied
        );
        let target = directory.join(&item.relative);
        assert_eq!(std::fs::read(&target).unwrap(), expected);
        assert_eq!(
            write_one(&item, directory, false, false, false, &recipe(None), None).unwrap(),
            copy::Wrote::Skipped
        );
        let mut stale = item.clone();
        stale.image_member.as_mut().unwrap().path = "unavailable.flac".into();
        assert!(write_one(&stale, directory, false, false, false, &recipe(None), None).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), expected);
        let plan = Plan {
            items: vec![item.clone()],
            ..Default::default()
        };
        let verified = args(&["copy", "/out", "--verify-existing"]);
        assert_eq!(pending_bytes(&plan, directory, &verified, 1).unwrap(), 0);
        assert_eq!(
            write_one(&item, directory, true, false, true, &recipe(None), None).unwrap(),
            copy::Wrote::Skipped
        );
        let mut altered = expected.clone();
        altered[0] ^= 1;
        std::fs::write(&target, &altered).unwrap();
        assert!(write_one(&item, directory, true, false, true, &recipe(None), None).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), altered);
        assert_eq!(
            write_one(&item, directory, true, true, false, &recipe(None), None).unwrap(),
            copy::Wrote::Copied
        );
        assert_eq!(std::fs::read(&target).unwrap(), expected);
        item.relative = PathBuf::from(name);
        assert!(write_one(&item, directory, true, true, false, &recipe(None), None).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), image_bytes);
    }
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 6);
}

fn flac_image_member_for_wave_conversion() -> Item {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/data-images/bridge.iso");
    let metadata = aede_core::data_image::inspect(&source).unwrap();
    let member = metadata
        .entries
        .iter()
        .find(|entry| entry.tags.properties.codec == "flac")
        .unwrap();
    Item {
        image_member: Some(member.selection()),
        sacd: None,
        source,
        relative: PathBuf::from("output.wav"),
        size: member.size,
        kind: ItemKind::Audio,
        convert: Some(Target::Wav),
        contents: None,
    }
}

#[test]
fn image_member_conversion_preserves_pcm_and_cleans_failed_staging() {
    let Some(ffmpeg) = transcode::find_ffmpeg() else {
        assert!(std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none());
        return;
    };
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures");
    let mut item = flac_image_member_for_wave_conversion();
    let image_bytes = std::fs::read(&item.source).unwrap();
    let scratch =
        copy::TemporaryOutput::new(&std::env::temp_dir().join("image-convert.wav")).unwrap();
    let directory = scratch.path().parent().unwrap();
    let policy = recipe(Some(Target::Wav));
    assert_eq!(
        write_one(&item, directory, true, false, false, &policy, Some(&ffmpeg)).unwrap(),
        copy::Wrote::Copied
    );
    let decode = |path: &Path| {
        let mut decoder = aede_core::playback::decoder::FileDecoder::open(path).unwrap();
        let mut block = vec![0.; 137 * usize::from(decoder.channels())];
        let mut samples = Vec::new();
        loop {
            let frames = decoder.read_frames(&mut block).unwrap();
            if frames == 0 {
                return samples;
            }
            samples.extend_from_slice(&block[..frames * usize::from(decoder.channels())]);
        }
    };
    assert_eq!(
        decode(&directory.join(&item.relative)),
        decode(&fixtures.join("track.flac"))
    );
    assert_eq!(
        write_one(&item, directory, true, false, true, &policy, Some(&ffmpeg)).unwrap(),
        copy::Wrote::Skipped
    );
    item.relative = PathBuf::from("missing.wav");
    item.image_member.as_mut().unwrap().size += 1;
    assert!(write_one(&item, directory, true, false, false, &policy, Some(&ffmpeg)).is_err());
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
    assert_eq!(std::fs::read(&item.source).unwrap(), image_bytes);
}

#[test]
#[ignore = "requires FFmpeg and AEDE_TEST_COPY_MOUNT on a disposable filesystem without hard links"]
fn image_member_conversion_can_replace_and_verify_on_a_mount_without_hard_links() {
    let base =
        PathBuf::from(std::env::var_os("AEDE_TEST_COPY_MOUNT").expect("explicit test mount"));
    let scratch = copy::TemporaryOutput::new(&base.join(".aede-member-conversion-test")).unwrap();
    let directory = scratch.path().parent().unwrap();
    assert!(copy::validate_new_publication(directory).is_err());

    let ffmpeg = transcode::find_ffmpeg().expect("FFmpeg for PCM member conversion");
    let item = flac_image_member_for_wave_conversion();
    let before = std::fs::read(&item.source).unwrap();
    let target = directory.join(&item.relative);
    std::fs::write(&target, b"old disposable output").unwrap();
    let policy = recipe(Some(Target::Wav));
    assert_eq!(
        write_one(&item, directory, true, true, false, &policy, Some(&ffmpeg)).unwrap(),
        copy::Wrote::Copied
    );
    assert_eq!(
        write_one(&item, directory, true, false, true, &policy, Some(&ffmpeg)).unwrap(),
        copy::Wrote::Skipped
    );
    assert_eq!(std::fs::read(&item.source).unwrap(), before);
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn copy_and_cli_playlists_omit_unchecked_tracks_for_the_local_owner() {
    use aede_core::{model::EntityKind, scan, store, user};
    let sandbox = copy::TemporaryOutput::new(&std::env::temp_dir().join("omitted-copy")).unwrap();
    let root = sandbox.path().parent().unwrap();
    let music = root.join("Album");
    let data_dir = root.join("data");
    std::fs::create_dir_all(&music).unwrap();
    for name in ["01.flac", "02.flac"] {
        std::fs::write(
            music.join(name),
            include_bytes!("../../../aede-core/tests/fixtures/track.flac"),
        )
        .unwrap();
    }
    let (catalog, _) = scan::scan(
        std::slice::from_ref(&music),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    store::save(&catalog, &store::catalog_path(&data_dir)).unwrap();
    let first = catalog.tracks[0].id;
    let second = catalog.tracks[1].id;
    let mut data = user::UserData::default();
    data.entry(
        user::LOCAL_USER,
        &user::EntityRef::of(&catalog, EntityKind::Track, first).unwrap(),
        1,
    )
    .album_hidden = true;
    data.entry(
        "other",
        &user::EntityRef::of(&catalog, EntityKind::Track, second).unwrap(),
        1,
    )
    .album_hidden = true;
    user::save(&data, &user::user_path(&data_dir)).unwrap();
    let directory = data_dir.to_str().unwrap();
    let command = args(&["copy", "/out", "--data", directory]);
    assert_eq!(selection(&command, &catalog).unwrap(), vec![second]);
    let output = root.join("selection.m3u");
    let command = args(&[
        "query",
        "--data",
        directory,
        "--m3u",
        "--output",
        output.to_str().unwrap(),
    ]);
    super::super::play_list(&catalog, &[first, second, second], &command).unwrap();
    let text = std::fs::read_to_string(&output).unwrap();
    let first_path = &catalog
        .file(catalog.track(first).unwrap().file_id)
        .unwrap()
        .path;
    let second_path = &catalog
        .file(catalog.track(second).unwrap().file_id)
        .unwrap()
        .path;
    assert!(!text.contains(first_path));
    assert_eq!(
        text.matches(second_path).count(),
        2,
        "visible explicit repeats stay ordered"
    );
    let command = args(&["playlist", "--data", directory]);
    super::super::playlist::playlist(&command).unwrap();
    let text = std::fs::read_to_string(music.join("Album.m3u")).unwrap();
    assert!(!text.contains(Path::new(first_path).file_name().unwrap().to_str().unwrap()));
    assert!(
        text.contains(
            Path::new(second_path)
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    data.entry(
        user::LOCAL_USER,
        &user::EntityRef::of(&catalog, EntityKind::Track, second).unwrap(),
        2,
    )
    .album_hidden = true;
    user::save(&data, &user::user_path(&data_dir)).unwrap();
    assert!(
        selection(&args(&["copy", "/out", "--data", directory]), &catalog)
            .unwrap()
            .is_empty()
    );
    std::fs::write(&output, "previous export").unwrap();
    assert!(
        super::super::play_list(
            &catalog,
            &[first, second],
            &args(&[
                "query",
                "--data",
                directory,
                "--m3u",
                "--output",
                output.to_str().unwrap()
            ])
        )
        .is_err()
    );
    assert_eq!(std::fs::read_to_string(output).unwrap(), "previous export");
    let old_album_list = std::fs::read(music.join("Album.m3u")).unwrap();
    assert!(super::super::playlist::playlist(&args(&["playlist", "--data", directory])).is_err());
    assert_eq!(
        std::fs::read(music.join("Album.m3u")).unwrap(),
        old_album_list
    );
}
