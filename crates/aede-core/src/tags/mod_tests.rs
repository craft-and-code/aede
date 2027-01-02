use super::*;

#[test]
fn canonical_keys() {
    assert_eq!(canonical_key("TRACKNUMBER"), "tracknumber");
    assert_eq!(canonical_key("Album Artist"), "albumartist");
    assert_eq!(canonical_key("PUBLISHER"), "label");
    assert_eq!(canonical_key("YEAR"), "date");
    assert_eq!(canonical_key("MusicBrainz Work Id"), "musicbrainz_workid");
    assert_eq!(canonical_key("MusicBrainz Label Id"), "musicbrainz_labelid");
    assert_eq!(canonical_key("Mastering Engineer"), "mastering_engineer");
    assert_eq!(canonical_key("DJ Mixer"), "djmixer");
    assert_eq!(canonical_key("MOVEMENT NAME"), "movement");
    assert_eq!(canonical_key("Movement No"), "movementnumber");
    assert_eq!(canonical_key("Total Movements"), "movementtotal");
    assert_eq!(canonical_key("SOLOISTS"), "soloist");
}

#[test]
fn insertion_deduplicates_and_cleans() {
    let mut tags = RawTags::default();
    tags.insert("LABEL", " \0 ");
    tags.insert("PUBLISHER", "");
    tags.insert("MusicBrainz Label Id", " ");
    assert_eq!(tags.all("label"), ["", ""]);
    assert_eq!(tags.all("musicbrainz_labelid"), [""]);
    assert!(
        tags.is_empty(),
        "positional blanks are not textual metadata"
    );
    tags.insert("ARTIST", "  Miles Davis  ");
    tags.insert("artist", "Miles Davis");
    tags.insert("artist", "John Coltrane");
    tags.insert("artist", "   ");
    assert_eq!(tags.all("artist"), ["Miles Davis", "John Coltrane"]);
    assert!(!tags.is_empty());
}

#[test]
fn quality_label() {
    let hires = AudioProperties {
        codec: "flac".into(),
        lossless: true,
        bit_depth: Some(24),
        sample_rate: Some(96_000),
        ..Default::default()
    };
    assert_eq!(hires.quality_label(), "FLAC 24/96");
    assert!(hires.is_hi_res());

    let cd = AudioProperties {
        codec: "flac".into(),
        lossless: true,
        bit_depth: Some(16),
        sample_rate: Some(44_100),
        ..Default::default()
    };
    assert_eq!(cd.quality_label(), "FLAC 16/44.1");
    assert!(!cd.is_hi_res());

    let lossy = AudioProperties {
        codec: "mp3".into(),
        bitrate_kbps: Some(320),
        ..Default::default()
    };
    assert_eq!(lossy.quality_label(), "MP3 320");
    assert!(!lossy.is_hi_res());
}

#[test]
fn quality_label_omits_legacy_zero_rate_depth_and_bitrate() {
    let flac = AudioProperties {
        codec: "flac".into(),
        lossless: true,
        bit_depth: Some(0),
        sample_rate: Some(44_100),
        bitrate_kbps: Some(0),
        ..Default::default()
    };
    assert_eq!(flac.quality_label(), "FLAC");
    let unknown_rate = AudioProperties {
        bit_depth: Some(24),
        sample_rate: Some(0),
        bitrate_kbps: Some(850),
        ..flac
    };
    assert_eq!(unknown_rate.quality_label(), "FLAC 850");
    let mp3 = AudioProperties {
        codec: "mp3".into(),
        bitrate_kbps: Some(0),
        ..Default::default()
    };
    assert_eq!(mp3.quality_label(), "MP3");
}

#[test]
fn extension_recognition() {
    assert!(is_audio_path(Path::new("/music/a.FLAC")));
    assert!(is_audio_path(Path::new("/music/a.mp3")));
    assert!(!is_audio_path(Path::new("/music/cover.jpg")));
    assert!(!is_audio_path(Path::new("/music/folder")));
}

#[test]
fn removed_speex_is_not_catalogued_even_under_a_different_extension() {
    let bytes = include_bytes!("../../../aede-audio/tests/fixtures/native-extra/track.spx");
    assert!(!is_audio_path(Path::new("recording.spx")));
    for extension in ["spx", "ogg", "wav"] {
        let source = test_support::BinaryFile::new(extension, bytes);
        assert!(source.read().is_err(), "{extension} must not admit Speex");
        assert!(source.read_from_file().is_err());
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn matroska_audio_is_catalogued_by_signature_with_real_codec_and_tags() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/format-parity");
    for (name, codec, lossless) in [
        ("stereo-flac.mka", "flac", true),
        ("stereo-opus.webm", "opus", false),
    ] {
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert!(is_audio_path(Path::new(name)));
        let source = test_support::BinaryFile::new("mp3", &bytes);
        for tags in [source.read().unwrap(), source.read_from_file().unwrap()] {
            assert_eq!(tags.properties.container, "matroska");
            assert_eq!(tags.properties.codec, codec);
            assert_eq!(tags.properties.lossless, lossless);
            assert_eq!(tags.properties.sample_rate, Some(48000));
            assert_eq!(tags.properties.channels, Some(2));
            assert_eq!(tags.properties.duration_ms, Some(208), "{name}");
            assert_eq!(tags.first("title"), Some("Format reference"));
            assert_eq!(tags.first("artist"), Some("Aede fixture"));
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn ac3_and_enhanced_ac3_are_told_apart_with_their_real_speaker_counts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/ac3");
    let check = |name, container, codec, channels| {
        let tags = read(&root.join(name)).unwrap();
        let properties = &tags.properties;
        assert_eq!(properties.container, container, "{name}");
        assert_eq!(properties.codec, codec, "{name}");
        assert_eq!(properties.sample_rate, Some(48_000), "{name}");
        assert_eq!(properties.channels, Some(channels), "{name}");
        assert_eq!(properties.known_losslessness(), Some(false), "{name}");
        assert_eq!(properties.bit_depth, None, "{name}");
        assert!(
            (127..=134).contains(&properties.duration_ms.unwrap()),
            "{name}"
        );
        assert_eq!(tags.first("title"), Some("Example"), "{name}");
    };
    #[cfg(feature = "experimental-ac3")]
    {
        check("stereo.mka", "matroska", "ac3", 2);
        check("mode7.mka", "matroska", "eac3", 5);
    }
    check("enhanced.mp4", "mp4", "eac3", 6);
    // `dac3`: 44.1 kHz, bsid 8, mode 2/0, no LFE.
    assert_eq!(
        mp4::ac3_configuration(&[0x50, 0x10, 0x40], 0),
        Some((44_100, 2))
    );
    assert_eq!(mp4::ac3_configuration(&[0x10], 0), None);
}

#[cfg(unix)]
#[test]
fn static_special_audio_paths_are_refused_before_opening() {
    type Reader = fn(&Path) -> Result<(), TagError>;
    let readers: [(&str, Reader); 3] = [
        ("metadata", |path| read(path).map(|_| ())),
        ("integrity", |path| {
            crate::audit::integrity::check(path).map(|_| ())
        }),
        ("resolution", |path| {
            crate::audit::flac::audit(path, Default::default()).map(|_| ())
        }),
    ];
    let directory = crate::store_lock::test_support::Directory::new("special_audio");
    let regular = directory.path().join("ordinary.flac");
    std::fs::write(&regular, include_bytes!("../../tests/fixtures/track.flac")).unwrap();
    let linked = directory.path().join("linked.flac");
    std::os::unix::fs::symlink(&regular, &linked).unwrap();
    let fifo = directory.path().join("pipe.flac");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    for (name, reader) in readers {
        assert!(reader(&regular).is_ok(), "{name} ordinary file");
        assert!(reader(&linked).is_ok(), "{name} regular-file symlink");
        assert!(reader(directory.path()).is_err(), "{name} directory");
        let opening = fifo.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = sender.send(reader(&opening));
        });
        let result = receiver.recv_timeout(std::time::Duration::from_secs(2));
        if matches!(result, Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
            // Read/write also avoids waiting if the worker returns between
            // the timeout and this release of the old blocking open.
            drop(
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&fifo)
                    .unwrap(),
            );
            let _ = receiver.recv_timeout(std::time::Duration::from_secs(1));
        }
        worker.join().unwrap();
        assert!(
            matches!(result, Ok(Err(TagError::Io(ref error))) if error.kind() == std::io::ErrorKind::InvalidInput),
            "{name} must refuse a static FIFO without a writer: {result:?}"
        );
    }
}

#[test]
fn opened_metadata_reads_native_and_foreign_sources_after_path_replacement() {
    use std::io::{Seek, SeekFrom};

    let directory = crate::store_lock::test_support::Directory::new("opened_tags");
    for name in ["track.flac", "track.wv", "track.aac"] {
        let original = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        let expected = read(&original).unwrap();
        let path = directory.path().join(name);
        std::fs::copy(original, &path).unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        file.seek(SeekFrom::Start(17)).unwrap();
        std::fs::rename(&path, path.with_extension("previous")).unwrap();
        std::fs::write(&path, b"replacement is not the opened audio").unwrap();
        let found = read_from_file(&mut file).unwrap();
        assert_eq!(
            found.fields, expected.fields,
            "{name} metadata stays on the opened source"
        );
        assert_eq!(
            found.properties, expected.properties,
            "{name} format stays on the opened source"
        );
        assert_eq!(found.has_embedded_art, expected.has_embedded_art);
    }
}

#[test]
fn expanded_ape_and_aac_metadata_preserves_codec_channels_and_representation() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/format-parity");
    for (name, codec, count, bits) in [
        ("surround24.ape", "ape", 6, Some(24)),
        ("surround32.ape", "ape", 6, Some(32)),
        ("surround-float.ape", "ape", 6, None),
        ("stereo-he-aac.m4a", "aac", 2, None),
        ("stereo-he-v2.m4a", "aac", 2, None),
    ] {
        let bytes = std::fs::read(root.join(name)).unwrap();
        let source = test_support::BinaryFile::new("mp3", &bytes);
        for tags in [source.read().unwrap(), source.read_from_file().unwrap()] {
            assert_eq!(tags.properties.codec, codec, "{name}");
            assert_eq!(tags.properties.sample_rate, Some(48000), "{name}");
            assert_eq!(tags.properties.channels, Some(count), "{name}");
            assert_eq!(tags.properties.bit_depth, bits, "{name}");
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn matroska_mpeg_layer_two_retains_its_codec_in_the_catalogue() {
    let original =
        include_bytes!("../../../aede-audio/tests/fixtures/format-parity/stereo-mp2.mka");
    let source = test_support::BinaryFile::new("mka", original);
    for tags in [source.read().unwrap(), source.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "mp2");
        assert!(!tags.properties.lossless);
        assert_eq!(tags.properties.sample_rate, Some(48000));
        assert_eq!(tags.properties.channels, Some(2));
        assert_eq!(tags.properties.duration_ms, Some(216));
        assert_eq!(tags.first("title"), Some("Format reference"));
    }
    assert_eq!(std::fs::read(source.path()).unwrap(), original);
}
#[test]
fn matroska_floating_pcm_keeps_its_representation_and_precision() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/format-parity");
    for (name, bits) in [("stereo-float32.mka", 32), ("stereo-float64.mka", 64)] {
        let path = root.join(name);
        let mut file = std::fs::File::open(&path).unwrap();
        for tags in [
            super::read(&path).unwrap(),
            super::read_from_file(&mut file).unwrap(),
        ] {
            assert_eq!(tags.properties.codec, "pcm_float", "{name}");
            assert_eq!(tags.properties.bit_depth, Some(bits));
            assert_eq!(tags.properties.sample_rate, Some(48_000));
            assert_eq!(tags.properties.channels, Some(2));
            assert!(tags.properties.lossless);
            assert!(
                crate::copy::transcode::validate_conversion(
                    &tags.properties,
                    crate::copy::transcode::Target::Flac,
                )
                .is_err()
            );
        }
    }
}
