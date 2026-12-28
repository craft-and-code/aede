use super::*;

#[test]
fn verifying_a_pcm_wave_refuses_an_incomplete_last_frame_despite_the_expected_duration() {
    let directory = crate::store_lock::test_support::Directory::new("verify-wave-frame");
    let path = directory.path().join("output.wav");
    // One second of 8 kHz mono PCM16, with one optional stray payload byte
    // and the required RIFF pad byte. Both headers announce the same duration.
    let header = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0";
    for extra in [0_u32, 1] {
        let mut bytes = header.to_vec();
        let payload = 16_000 + extra;
        bytes.resize(44 + (payload + extra) as usize, 0);
        bytes[4..8].copy_from_slice(&(36 + payload + extra).to_le_bytes());
        bytes[40..44].copy_from_slice(&payload.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            crate::tags::read(&path).unwrap().properties.duration_ms,
            Some(1_000)
        );
        let result = verify(&path, Some(1_000));
        assert_eq!(result.is_err(), extra != 0, "{result:?}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn verifying_flac_refuses_a_truncated_output_even_when_its_first_block_decodes() {
    let directory = crate::store_lock::test_support::Directory::new("verify-truncated-flac-copy");
    let complete = directory.path().join("complete.flac");
    let truncated = directory.path().join("truncated.flac");
    let bytes = include_bytes!("../../tests/fixtures/track.flac");
    std::fs::write(&complete, bytes).unwrap();
    std::fs::write(&truncated, &bytes[..bytes.len() - 1]).unwrap();
    let expected = crate::tags::read(&complete).unwrap().properties.duration_ms;
    assert!(expected.is_some_and(|duration| duration > 0));
    assert_eq!(
        crate::tags::read(&truncated)
            .unwrap()
            .properties
            .duration_ms,
        expected
    );

    let mut decoder = aede_audio::decode::PcmStreamDecoder::open(&truncated).unwrap();
    assert!(
        decoder
            .next_chunk_f64()
            .unwrap()
            .is_some_and(|block| !block.is_empty())
    );
    verify(&complete, expected).unwrap();
    assert!(verify(&truncated, expected).is_err());
    assert_eq!(
        std::fs::read(&truncated).unwrap(),
        &bytes[..bytes.len() - 1]
    );
}

#[cfg(unix)]
#[test]
fn excessive_encoder_diagnostics_are_drained_and_bounded_without_publishing_output() {
    use std::os::unix::fs::PermissionsExt;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede_convert_diagnostic_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let encoder = directory.join("encoder");
    std::fs::write(
        &encoder,
        "#!/bin/sh\ndd if=/dev/zero bs=1048576 count=16 2>/dev/null\ndd if=/dev/zero bs=1048576 count=16 2>/dev/null | tr '\\000' x >&2\nprintf ' final encoder failure' >&2\nprintf completed > \"$0.done\"\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&encoder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let original = std::fs::read(&source).unwrap();
    let destination = directory.join("output.mp3");
    std::fs::write(&destination, b"preserve this previous output").unwrap();
    let error = convert(
        encoder.to_str().unwrap(),
        &source,
        &destination,
        Target::Mp3,
        None,
    )
    .unwrap_err();
    assert!(
        error.len() <= 16_384,
        "an encoder diagnostic must not grow with its output: {} bytes",
        error.len()
    );
    assert!(error.ends_with("final encoder failure"));
    assert_eq!(
        std::fs::read(encoder.with_extension("done")).unwrap(),
        b"completed"
    );
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"preserve this previous output"
    );
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 3);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(unix)]
fn successful_encoder_with_empty_output_cannot_publish_or_replace_audio() {
    use std::os::unix::fs::PermissionsExt;

    let directory = crate::store_lock::test_support::Directory::new("empty-encoder-output");
    let encoder = directory.path().join("encoder");
    std::fs::write(
        &encoder,
        "#!/bin/sh\nfor output in \"$@\"; do :; done\n: > \"$output\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&encoder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let target = directory.path().join("output.mp3");
    for existing in [false, true] {
        if existing {
            std::fs::write(&target, b"previous output").unwrap();
        }
        let error = convert(
            encoder.to_str().unwrap(),
            &source,
            &target,
            Target::Mp3,
            None,
        )
        .unwrap_err();
        assert!(
            error.contains("without producing a nonempty output"),
            "{error}"
        );
        if existing {
            assert_eq!(std::fs::read(&target).unwrap(), b"previous output");
        } else {
            assert!(!target.exists());
        }
    }
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[test]
#[cfg(unix)]
fn a_successful_encoder_writing_the_wrong_format_cannot_publish_or_replace_audio() {
    use std::os::unix::fs::PermissionsExt;

    let directory = crate::store_lock::test_support::Directory::new("wrong-encoder-format");
    let encoder = directory.path().join("encoder");
    std::fs::write(
        &encoder,
        r#"#!/bin/sh
previous=''
for argument in "$@"; do
    if [ "$previous" = '-i' ]; then input=$argument; fi
    previous=$argument
done
cp "$input" "$previous"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&encoder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let target = directory.path().join("output.mp3");
    for existing in [false, true] {
        if existing {
            std::fs::write(&target, b"previous output").unwrap();
        }
        let error = convert(
            encoder.to_str().unwrap(),
            &source,
            &target,
            Target::Mp3,
            None,
        )
        .unwrap_err();
        assert!(error.contains("expected .mp3"), "{error}");
        if existing {
            assert_eq!(std::fs::read(&target).unwrap(), b"previous output");
        } else {
            assert!(!target.exists());
        }
    }
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn conversion_does_not_replace_a_destination_when_the_source_changes_during_encoding() {
    use std::os::unix::fs::PermissionsExt;

    let directory = crate::store_lock::test_support::Directory::new("changed-encoder-source");
    let encoder = directory.path().join("encoder");
    std::fs::write(
        &encoder,
        r#"#!/bin/sh
set -e
previous=''
for argument in "$@"; do
    if [ "$previous" = '-i' ]; then input=$argument; fi
    previous=$argument
done
cp "$input" "$previous"
printf 'changed' >> "$input"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&encoder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = directory.path().join("source.wav");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.wav");
    std::fs::copy(fixture, &source).unwrap();
    let target = directory.path().join("output.wav");
    std::fs::write(&target, b"previous output").unwrap();

    let error = convert(
        encoder.to_str().unwrap(),
        &source,
        &target,
        Target::Wav,
        None,
    )
    .unwrap_err();
    assert!(error.contains("source changed"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), b"previous output");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 3);
}

#[test]
fn conversion_through_a_destination_hard_link_keeps_the_original_audio() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none());
        return;
    };
    let dir = std::env::temp_dir().join(format!("aede_convert_hardlink_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("source.flac");
    let target = dir.join("output.mp3");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac"),
        &source,
    )
    .unwrap();
    let original = std::fs::read(&source).unwrap();
    std::fs::hard_link(&source, &target).unwrap();
    let result = convert(&ffmpeg, &source, &target, Target::Mp3, None);
    assert!(
        std::fs::read(&source).unwrap() == original,
        "a destination alias must never truncate the source"
    );
    result.unwrap();
    assert_eq!(crate::tags::read(&target).unwrap().properties.codec, "mp3");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    assert!(convert(&ffmpeg, &source, &source, Target::Mp3, None).is_err());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn direct_conversion_refuses_a_linked_destination() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none());
        return;
    };
    let dir = std::env::temp_dir().join(format!("aede_convert_symlink_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let victim = dir.join("victim.mp3");
    let target = dir.join("output.mp3");
    std::fs::write(&victim, b"keep original bytes").unwrap();
    std::os::unix::fs::symlink(&victim, &target).unwrap();
    assert!(convert(&ffmpeg, &source, &target, Target::Mp3, None).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep original bytes");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_relative_protocol_looking_filename_is_encoded_as_a_local_file() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none());
        return;
    };
    let source = std::path::PathBuf::from(format!("pipe:{}", std::process::id()));
    let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    std::fs::copy(&original, &source).unwrap();
    let target =
        std::env::temp_dir().join(format!("aede_convert_local_{}.mp3", std::process::id()));
    let result = convert(&ffmpeg, &source, &target, Target::Mp3, None);
    std::fs::remove_file(source).unwrap();
    result.unwrap();
    assert_eq!(crate::tags::read(&target).unwrap().properties.codec, "mp3");
    std::fs::remove_file(target).unwrap();
}

#[test]
fn a_target_is_named_the_way_a_person_would_name_it() {
    assert_eq!(Target::parse("mp3"), Some(Target::Mp3));
    assert_eq!(Target::parse("MP3"), Some(Target::Mp3));
    // Two words for one thing, because a user asking for "aac" and one
    // asking for "m4a" mean the same file.
    assert_eq!(Target::parse("aac"), Some(Target::Aac));
    assert_eq!(Target::parse("m4a"), Some(Target::Aac));
    assert_eq!(Target::parse("ogg"), Some(Target::Vorbis));
    assert_eq!(Target::parse("wma"), None);
    assert_eq!(
        Target::Aac.extension(),
        "m4a",
        "the container, not the codec"
    );
}

#[test]
fn a_quality_that_parses_as_nothing_is_refused() {
    // An encoder silently running at a setting nobody asked for produces
    // files that are wrong in a way nobody notices until the card is full.
    assert_eq!(Quality::parse("V0"), Some(Quality::Variable(0)));
    assert_eq!(Quality::parse("v2"), Some(Quality::Variable(2)));
    assert_eq!(Quality::parse("q6"), Some(Quality::Variable(6)));
    assert_eq!(Quality::parse("192k"), Some(Quality::Bitrate(192)));
    assert_eq!(Quality::parse("320"), Some(Quality::Bitrate(320)));
    assert_eq!(Quality::parse("best"), None);
    assert_eq!(Quality::parse("V99"), None, "no such level");
    assert_eq!(Quality::parse("1k"), None, "not a bitrate anybody means");
}

#[test]
fn each_encoder_is_asked_in_its_own_terms() {
    // MP3 counts down and Vorbis counts up; flattening the two into one
    // number would give somebody asking for the best Vorbis the worst one.
    assert_eq!(
        quality_arguments(Target::Mp3, None),
        vec!["-q:a".to_string(), "0".to_string()]
    );
    assert_eq!(
        quality_arguments(Target::Vorbis, None),
        vec!["-q:a".to_string(), "6".to_string()]
    );
    assert_eq!(
        quality_arguments(Target::Opus, None),
        vec!["-b:a".to_string(), "128k".to_string()]
    );
    assert_eq!(
        quality_arguments(Target::Mp3, Some(Quality::Bitrate(320))),
        vec!["-b:a".to_string(), "320k".to_string()]
    );
    // A lossless target has no knob, so it is given none rather than one
    // that would be ignored.
    assert!(quality_arguments(Target::Flac, Some(Quality::Bitrate(320))).is_empty());
}

#[test]
fn only_mp3_aac_and_flac_can_carry_a_cover_across() {
    // The three containers ffmpeg can mux a picture stream into — and,
    // proven separately by running real ffmpeg against each target, the
    // exact three it does not refuse outright.
    assert!(Target::Mp3.keeps_embedded_art());
    assert!(Target::Aac.keeps_embedded_art());
    assert!(Target::Flac.keeps_embedded_art());
    assert!(!Target::Wav.keeps_embedded_art());
    assert!(!Target::Opus.keeps_embedded_art());
    assert!(!Target::Vorbis.keeps_embedded_art());
}

#[test]
fn wav_drops_what_its_legacy_info_chunk_has_no_room_for() {
    let mut present = BTreeMap::new();
    for key in ["title", "artist", "album", "genre", "date", "tracknumber"] {
        present.insert(key.to_string(), vec!["x".to_string()]);
    }
    assert!(
        Target::Wav.tags_it_would_drop(&present).is_empty(),
        "the six wav is known to keep"
    );

    present.insert("composer".to_string(), vec!["x".to_string()]);
    present.insert("albumartist".to_string(), vec!["x".to_string()]);
    let mut dropped = Target::Wav.tags_it_would_drop(&present);
    dropped.sort();
    assert_eq!(
        dropped,
        vec!["albumartist".to_string(), "composer".to_string()]
    );

    // Every other target's tag format takes an arbitrary key: nothing
    // named here because nothing here is known to be lost.
    assert!(Target::Mp3.tags_it_would_drop(&present).is_empty());
    assert!(Target::Opus.tags_it_would_drop(&present).is_empty());
    assert!(Target::Vorbis.tags_it_would_drop(&present).is_empty());
}

#[test]
fn a_size_is_estimated_from_the_playing_time() {
    // Four minutes at 128 kbps is about 3.8 MB, and the point of the figure
    // is to answer "will this fit" before an hour of encoding.
    let four_minutes = 240_000;
    let estimate = estimated_size(Target::Opus, None, four_minutes, 40_000_000);
    assert!((3_500_000..4_200_000).contains(&estimate), "got {estimate}");
    // And a bitrate that was asked for is the one used.
    let higher = estimated_size(Target::Opus, Some(Quality::Bitrate(256)), four_minutes, 0);
    assert!(higher > estimate * 3 / 2, "{higher} vs {estimate}");
}

#[test]
fn conversion_estimates_keep_the_full_product_until_the_final_byte_count() {
    let duration = u64::MAX / 64;
    assert_eq!(
        estimated_size(Target::Opus, None, duration, 0),
        duration * 16
    );
    assert_eq!(estimated_size(Target::Opus, None, u64::MAX, 0), u64::MAX);
    assert_eq!(
        estimated_size(Target::Flac, None, 1, u64::MAX),
        (u64::MAX / 5) * 3
    );
}

#[test]
fn audio_conversion_preserves_attached_art_without_mapping_motion_video() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none());
        return;
    };
    let directory = crate::store_lock::test_support::Directory::new("transcode-video-art");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let audio = fixtures.join("track.wav");
    let video_source = directory.path().join("movie.mkv");
    let with_video = std::process::Command::new(&ffmpeg)
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(&audio)
        .args([
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=16x16:r=10",
            "-map",
            "0:a:0",
            "-map",
            "1:v:0",
            "-c:a",
            "copy",
            "-c:v",
            "mpeg4",
            "-shortest",
        ])
        .arg(&video_source)
        .output()
        .unwrap();
    assert!(
        with_video.status.success(),
        "{}",
        String::from_utf8_lossy(&with_video.stderr)
    );

    let art_source = directory.path().join("with-art.m4a");
    let with_art = std::process::Command::new(&ffmpeg)
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(&audio)
        .arg("-i")
        .arg(fixtures.join("images/baseline.jpg"))
        .args([
            "-map",
            "0:a:0",
            "-map",
            "1:v:0",
            "-c:a",
            "alac",
            "-c:v",
            "copy",
            "-disposition:v:0",
            "attached_pic",
        ])
        .arg(&art_source)
        .output()
        .unwrap();
    assert!(
        with_art.status.success(),
        "{}",
        String::from_utf8_lossy(&with_art.stderr)
    );
    assert!(crate::tags::read(&art_source).unwrap().has_embedded_art);

    for (source, name, art) in [
        (video_source, "movie.mp3", false),
        (art_source, "with-art.mp3", true),
    ] {
        let destination = directory.path().join(name);
        convert(&ffmpeg, &source, &destination, Target::Mp3, None).unwrap();
        let tags = crate::tags::read(&destination).unwrap();
        assert_eq!(tags.properties.codec, "mp3");
        assert_eq!(tags.has_embedded_art, art);
    }
}

#[test]
fn quality_scales_and_bitrates_are_specific_to_the_encoder() {
    for (target, word) in [
        (Target::Mp3, "V10"),
        (Target::Mp3, "q6"),
        (Target::Opus, "V0"),
        (Target::Opus, "512k"),
        (Target::Aac, "q10"),
        (Target::Vorbis, "V0"),
        (Target::Mp3, "191k"),
        (Target::Flac, "128k"),
    ] {
        assert_eq!(Quality::parse_for(target, word), None, "{target:?}: {word}");
    }
    assert_eq!(
        Quality::parse_for(Target::Mp3, "V9"),
        Some(Quality::Variable(9))
    );
    assert_eq!(
        Quality::parse_for(Target::Vorbis, "q10"),
        Some(Quality::Variable(10))
    );
    assert_eq!(
        Quality::parse_for(Target::Opus, "128k"),
        Some(Quality::Bitrate(128))
    );
    assert!(
        estimated_size(Target::Mp3, Some(Quality::Variable(9)), 60_000, 0)
            < estimated_size(Target::Mp3, Some(Quality::Variable(0)), 60_000, 0)
    );
}

#[test]
fn wav_conversion_preserves_real_twenty_four_bit_samples() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "WAV conversion regression requires ffmpeg"
        );
        eprintln!("WAV conversion regression needs ffmpeg; conversion not exercised");
        return;
    };
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audit-real24.flac");
    let dir = std::env::temp_dir().join(format!("aede_copy_wav24_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let destination = dir.join("output.wav");
    convert(&ffmpeg, &source, &destination, Target::Wav, None).unwrap();
    let source_properties = crate::tags::read(&source).unwrap().properties;
    let properties = crate::tags::read(&destination).unwrap().properties;
    assert_eq!(source_properties.bit_depth, Some(24));
    assert_eq!(properties.bit_depth, source_properties.bit_depth);
    assert_eq!(properties.sample_rate, source_properties.sample_rate);
    // Compare actual PCM, including low bits, rather than trusting a 24-bit header.
    let decode = |path: &Path| {
        let output = Command::new(&ffmpeg)
            .args(["-nostdin", "-loglevel", "error", "-i"])
            .arg(path)
            .args(["-map", "0:a", "-f", "s32le", "-c:a", "pcm_s32le", "-"])
            .output()
            .unwrap();
        assert!(output.status.success());
        output.stdout
    };
    assert_eq!(decode(&source), decode(&destination));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn floating_pcm_conversion_preserves_over_fullscale_and_tiny_samples() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "floating PCM conversion regression requires ffmpeg"
        );
        eprintln!("floating PCM conversion regression needs ffmpeg");
        return;
    };
    let dir = std::env::temp_dir().join(format!("aede_copy_wav_float_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("input.f32");
    let samples: Vec<u8> = [1.5f32, 0.1, 1e-10, -1.5]
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    std::fs::write(&raw, &samples).unwrap();
    let source = dir.join("source.aif");
    let output = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "f32le",
            "-ar",
            "44100",
            "-ac",
            "1",
            "-i",
        ])
        .arg(&raw)
        .args(["-c:a", "pcm_f32be"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let destination = dir.join("output.wav");
    convert(&ffmpeg, &source, &destination, Target::Wav, None).unwrap();
    let properties = crate::tags::read(&destination).unwrap().properties;
    assert_eq!(properties.codec, "pcm_float");
    assert_eq!(properties.bit_depth, Some(32));
    let decoded = Command::new(&ffmpeg)
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&destination)
        .args(["-map", "0:a", "-f", "f32le", "-c:a", "pcm_f32le", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout, samples);
    assert!(crate::tags::read(&source).unwrap().properties.lossless);
    let flac = dir.join("output.flac");
    assert!(
        convert(&ffmpeg, &source, &flac, Target::Flac, None).is_err(),
        "FLAC cannot preserve arbitrary floating PCM"
    );
    assert!(
        !flac.exists(),
        "an unsupported lossless conversion must not write output"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn integer_thirty_two_bit_flac_conversion_preserves_low_bits() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "32-bit FLAC conversion regression requires ffmpeg"
        );
        eprintln!("32-bit FLAC conversion regression needs ffmpeg");
        return;
    };
    let dir = std::env::temp_dir().join(format!("aede_copy_flac32_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("input.s32");
    let samples: Vec<u8> = [i32::MAX, 123456789, 1, -2]
        .iter()
        .cycle()
        .take(400)
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    std::fs::write(&raw, &samples).unwrap();
    let source = dir.join("source.wav");
    let output = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "s32le",
            "-ar",
            "44100",
            "-ac",
            "1",
            "-i",
        ])
        .arg(&raw)
        .args(["-c:a", "pcm_s32le"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let destination = dir.join("output.flac");
    let source_before = std::fs::read(&source).unwrap();
    let temporary = super::super::TemporaryOutput::new(&destination).unwrap();
    if let Err(reason) = convert(&ffmpeg, &source, temporary.path(), Target::Flac, None) {
        assert!(
            reason.contains("ffmpeg") || reason.contains("precision"),
            "{reason}"
        );
        drop(temporary);
        assert!(
            !destination.exists(),
            "an incapable encoder must not publish output"
        );
        assert_eq!(std::fs::read(&source).unwrap(), source_before);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "temporary output was removed"
        );
        std::fs::remove_dir_all(dir).unwrap();
        return;
    }
    temporary.publish().unwrap();
    assert_eq!(
        crate::tags::read(&destination)
            .unwrap()
            .properties
            .bit_depth,
        Some(32)
    );
    let decoded = Command::new(&ffmpeg)
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&destination)
        .args(["-map", "0:a", "-f", "s32le", "-c:a", "pcm_s32le", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout, samples);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_lossless_encoder_reporting_lower_precision_is_refused() {
    let source = crate::tags::AudioProperties {
        codec: "pcm".into(),
        bit_depth: Some(32),
        sample_rate: Some(44100),
        channels: Some(2),
        lossless: true,
        ..Default::default()
    };
    let mut written = source.clone();
    written.codec = "flac".into();
    written.bit_depth = Some(24);
    assert!(verify_lossless_properties(&source, &written).is_err());
    written.bit_depth = Some(32);
    assert!(verify_lossless_properties(&source, &written).is_ok());
    written.channels = Some(1);
    assert!(verify_lossless_properties(&source, &written).is_err());
}

#[test]
fn a_lossless_encoder_cannot_change_integer_pcm_to_float_or_the_reverse() {
    let source = crate::tags::AudioProperties {
        container: "wav".into(),
        codec: "pcm".into(),
        bit_depth: Some(32),
        sample_rate: Some(48_000),
        channels: Some(2),
        lossless: true,
        ..Default::default()
    };
    let floating = crate::tags::AudioProperties {
        codec: "pcm_float".into(),
        ..source.clone()
    };
    assert!(verify_lossless_properties(&source, &source).is_ok());
    assert!(verify_lossless_properties(&floating, &floating).is_ok());
    assert!(verify_lossless_properties(&floating, &source).is_err());
    assert!(verify_lossless_properties(&source, &floating).is_err());
}

#[test]
fn conversion_preserves_global_and_ogg_flac_stream_tags() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "stream metadata conversion regression requires ffmpeg"
        );
        eprintln!("stream metadata conversion regression needs ffmpeg");
        return;
    };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede-convert-stream-tags-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let expected = [
        ("title", "Preserved title"),
        ("artist", "Preserved artist"),
        ("album", "Preserved album"),
        ("composer", "Preserved composer"),
    ];
    for (container, extension) in [("flac", "flac"), ("ogg", "oga")] {
        let source = directory.join(format!("source.{extension}"));
        let mut command = Command::new(&ffmpeg);
        command
            .args(["-nostdin", "-loglevel", "error", "-i"])
            .arg(&fixture)
            .args(["-map", "0:a", "-c:a", "flac", "-f", container]);
        for (key, value) in expected {
            command.args(["-metadata", &format!("{key}={value}")]);
        }
        let encoded = command.arg(&source).output().unwrap();
        assert!(
            encoded.status.success(),
            "{}",
            String::from_utf8_lossy(&encoded.stderr)
        );
        assert!(crate::tags::read(&source).unwrap().properties.lossless);
        let original = std::fs::read(&source).unwrap();
        let destination = directory.join(format!("{container}.mp3"));
        convert(&ffmpeg, &source, &destination, Target::Mp3, None).unwrap();
        let written = crate::tags::read(&destination).unwrap();
        for (key, value) in expected {
            assert_eq!(
                written.first(key),
                Some(value),
                "{container} {key} must reach the destination"
            );
        }
        assert_eq!(std::fs::read(&source).unwrap(), original);
    }
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 4);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn ogg_flac32_converts_exactly_while_unknown_cached_precision_refuses_planning() {
    let Some(ffmpeg) = find_ffmpeg() else {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "Ogg FLAC precision regression requires ffmpeg"
        );
        eprintln!("Ogg FLAC precision regression needs ffmpeg");
        return;
    };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede-convert-ogg-precision-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    // This reference-verified native fixture contains nonzero low 32-bit PCM
    // bits. Remuxing copies its encoded audio without requiring a 32-bit encoder.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/playback_fixtures/flac/playback32-mono.flac");
    let source = directory.join("source.oga");
    let remuxed = Command::new(&ffmpeg)
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&fixture)
        .args(["-map", "0:a", "-c:a", "copy", "-f", "ogg"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        remuxed.status.success(),
        "{}",
        String::from_utf8_lossy(&remuxed.stderr)
    );
    let original = std::fs::read(&source).unwrap();
    let mut tags = crate::tags::read(&source).unwrap();
    assert!(tags.properties.lossless);
    assert_eq!(tags.properties.bit_depth, Some(32));
    let pcm = |path: &Path| {
        Command::new(&ffmpeg)
            .args(["-nostdin", "-v", "error", "-xerror", "-i"])
            .arg(path)
            .args(["-map", "0:a", "-f", "s32le", "-c:a", "pcm_s32le", "-"])
            .output()
            .unwrap()
    };
    let mut reference = aede_audio::integer::IntegerFileDecoder::open(&fixture).unwrap();
    let mut expected = Vec::new();
    let mut samples = [0i32; 256];
    loop {
        let count = reference.read_frames(&mut samples).unwrap();
        if count == 0 {
            break;
        }
        expected.extend(
            samples[..count]
                .iter()
                .flat_map(|sample| sample.to_le_bytes()),
        );
    }
    assert!(!expected.is_empty());
    let decoded = pcm(&source);
    let decodes_flac32 = decoded.status.success();
    if decodes_flac32 {
        assert_eq!(decoded.stdout, expected);
    }
    // Probe the external encoder independently. Older FFmpeg releases can
    // remux this fixture, but their FLAC encoder rounds 32-bit samples to 24 bits.
    let probe_path = directory.join("encoder-probe.flac");
    let probe = Command::new(&ffmpeg)
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&fixture)
        .args([
            "-c:a",
            "flac",
            "-sample_fmt",
            "s32",
            "-strict",
            "experimental",
            "-bits_per_raw_sample",
            "32",
        ])
        .arg(&probe_path)
        .output()
        .unwrap();
    let encodes_flac32 = probe.status.success()
        && crate::tags::read(&probe_path).unwrap().properties.bit_depth == Some(32);
    // Legacy cache entries can still lack precision. Keep their refusal rule
    // distinct from fresh metadata, which now establishes all 32 source bits.
    tags.properties.bit_depth = None;
    let scanned = crate::model::ScannedFile {
        path: source.to_str().unwrap().into(),
        size: original.len() as u64,
        mtime: 0,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let catalog = crate::model::build(
        vec![scanned.clone()],
        vec![directory.to_str().unwrap().into()],
        0,
        &[],
    );
    let tracks = vec![catalog.tracks[0].id];
    for target in [Target::Flac, Target::Wav] {
        let destination = directory.join(format!("output.{}", target.extension()));
        let result = convert(&ffmpeg, &source, &destination, target, None);
        if decodes_flac32 && (target != Target::Flac || encodes_flac32) {
            result.unwrap();
            assert_eq!(
                crate::tags::read(&destination)
                    .unwrap()
                    .properties
                    .bit_depth,
                Some(32)
            );
            let result = pcm(&destination);
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                result.stdout, expected,
                "all original low bits must survive {target:?}"
            );
        } else {
            let reason = result.expect_err("an incapable encoder cannot publish lossless output");
            assert!(
                reason.starts_with("ffmpeg:") || reason.contains("precision"),
                "{reason}"
            );
            assert!(!destination.exists());
        }
        let plan = super::super::plan(
            &catalog,
            &tracks,
            &super::super::Recipe {
                extras: super::super::Extras::None,
                convert: Some(target),
                ..Default::default()
            },
        );
        assert!(plan.items.is_empty(), "a preview must refuse the same loss");
        assert_eq!(plan.rejected.len(), 1);
        assert!(plan.rejected[0].reason.contains("precision"));
    }
    let destination = directory.join("output.mp3");
    let result = convert(&ffmpeg, &source, &destination, Target::Mp3, None);
    if decodes_flac32 {
        result.unwrap();
        assert_eq!(
            crate::tags::read(&destination).unwrap().properties.codec,
            "mp3"
        );
    } else {
        assert!(result.unwrap_err().starts_with("ffmpeg:"));
        assert!(!destination.exists());
    }
    assert_eq!(std::fs::read(&source).unwrap(), original);

    // Missing old precision metadata does not require an encoder when the
    // source is already in the requested container and will be copied intact.
    let mut unchanged = scanned;
    unchanged.path = fixture.to_str().unwrap().into();
    unchanged.tags = crate::tags::read(&fixture).unwrap();
    assert_eq!(unchanged.tags.properties.bit_depth, Some(32));
    unchanged.tags.properties.bit_depth = None;
    let unchanged_catalog = crate::model::build(
        vec![unchanged],
        vec![fixture.parent().unwrap().to_str().unwrap().into()],
        0,
        &[],
    );
    let plan = super::super::plan(
        &unchanged_catalog,
        &[unchanged_catalog.tracks[0].id],
        &super::super::Recipe {
            extras: super::super::Extras::None,
            convert: Some(Target::Flac),
            ..Default::default()
        },
    );
    assert!(plan.rejected.is_empty());
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].convert, None);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn verification_requires_a_decodable_frame_in_a_flac_with_a_declared_duration() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac");
    let bytes = std::fs::read(&fixture).unwrap();
    assert_eq!(&bytes[..4], b"fLaC");
    let mut end = 4;
    loop {
        let last = bytes[end] & 0x80 != 0;
        let size = u32::from_be_bytes([0, bytes[end + 1], bytes[end + 2], bytes[end + 3]]);
        end += 4 + size as usize;
        if last {
            break;
        }
    }
    assert!(end < bytes.len());
    let duration = crate::tags::read(&fixture).unwrap().properties.duration_ms;
    assert!(duration.is_some_and(|ms| ms > 0));
    verify(&fixture, duration).unwrap();

    let directory = crate::store_lock::test_support::Directory::new("flac-verification");
    let truncated = directory.path().join("only-metadata.flac");
    std::fs::write(&truncated, &bytes[..end]).unwrap();
    assert_eq!(
        crate::tags::read(&truncated)
            .unwrap()
            .properties
            .duration_ms,
        duration
    );
    assert!(verify(&truncated, duration).is_err());
}

#[test]
fn m0_audit_copy_verification_accepts_real_submillisecond_float_pcm_without_admitting_empty_audio()
{
    fn wav(bits: u16, frames: u32) -> Vec<u8> {
        let floating = bits != 16;
        let width = bits / 8;
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend(if floating { 18_u32 } else { 16 }.to_le_bytes());
        bytes.extend(if floating { 3_u16 } else { 1 }.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(8_000_u32.to_le_bytes());
        bytes.extend((8_000 * u32::from(width)).to_le_bytes());
        bytes.extend(width.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        if floating {
            bytes.extend(0_u16.to_le_bytes()); // WAVEFORMATEX cbSize
            bytes.extend(b"fact");
            bytes.extend(4_u32.to_le_bytes());
            bytes.extend(frames.to_le_bytes());
        }
        bytes.extend(b"data");
        bytes.extend((frames * u32::from(width)).to_le_bytes());
        for _ in 0..frames {
            match bits {
                16 => bytes.extend(8_192_i16.to_le_bytes()),
                32 => bytes.extend(0.25_f32.to_le_bytes()),
                64 => bytes.extend(0.25_f64.to_le_bytes()),
                _ => unreachable!(),
            }
        }
        let length = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        bytes
    }
    let directory = crate::store_lock::test_support::Directory::new("copy_float_verify");
    let mut failures = Vec::new();
    for bits in [16, 32, 64] {
        for frames in [0_u32, 1, 7, 8] {
            let bytes = wav(bits, frames);
            let path = directory.path().join(format!("pcm{bits}-{frames}.wav"));
            std::fs::write(&path, &bytes).unwrap();
            let properties = crate::tags::read(&path).unwrap().properties;
            assert_eq!(
                properties.codec,
                if bits == 16 { "pcm" } else { "pcm_float" }
            );
            assert_eq!(properties.bit_depth, Some(bits));
            assert_eq!(properties.sample_rate, Some(8_000));
            assert_eq!(properties.channels, Some(1));
            assert_eq!(
                properties.duration_ms,
                Some(u64::from(frames) * 1_000 / 8_000)
            );
            if frames > 0 {
                // The native reader already supports these samples. A rounded
                // duration of zero must not be mistaken for an empty programme.
                let mut decoder = aede_audio::decode::PcmStreamDecoder::open(&path).unwrap();
                let mut decoded = 0;
                while let Some(samples) = decoder.next_chunk().unwrap() {
                    decoded += samples.len() / decoder.channels;
                }
                assert_eq!(decoded, frames as usize);
            }
            let result = verify(&path, properties.duration_ms);
            if (frames == 0) != result.is_err() {
                failures.push(format!(
                    "PCM{bits} frames={frames} duration={:?}: {result:?}",
                    properties.duration_ms
                ));
            }
            if (1..8).contains(&frames) {
                assert!(
                    verify(&path, Some(40)).is_err(),
                    "PCM{bits} frames={frames}"
                );
            }
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }
    let short = directory.path().join("short.wav");
    std::fs::write(&short, wav(16, 80)).unwrap();
    assert!(
        verify(&short, Some(1_000)).is_err(),
        "10 ms is a truncated 1 s source"
    );
    assert!(
        verify(&short, Some(40)).is_ok(),
        "allow small encoder delays and padding"
    );
    let overlong = directory.path().join("overlong.wav");
    let bytes = wav(16, 16_008);
    std::fs::write(&overlong, &bytes).unwrap();
    assert!(
        verify(&overlong, Some(0)).is_err(),
        "2001 ms cannot verify a submillisecond source"
    );
    assert!(
        verify(&overlong, None).is_ok(),
        "an unknown source duration has no comparison bound"
    );
    assert_eq!(std::fs::read(&overlong).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 14);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
