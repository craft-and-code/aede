use super::*;

/// Builds an MPEG-1 Layer III header, 44.1 kHz, stereo, 128 kbit/s.
fn header_128() -> [u8; 4] {
    // 11111111 11111011 10010000 00000000
    [0xFF, 0xFB, 0x90, 0x00]
}

#[test]
fn mpeg1_layer3_frame_header() {
    let h = parse_frame_header(&header_128()).expect("valid header");
    assert_eq!(h.mpeg_version, MpegVersion::V1);
    assert_eq!(h.layer, 3);
    assert_eq!(h.sample_rate, 44_100);
    assert_eq!(h.bitrate_kbps, 128);
    assert_eq!(h.channels, 2);
    assert_eq!(h.samples_per_frame, 1152);
    // 1152/8 * 128000 / 44100 = 417 bytes
    assert_eq!(h.frame_len, 417);
}

#[test]
fn reserved_indices_rejected() {
    // Reserved version (0b01): 0xEB carries the version bits 01.
    assert!(parse_frame_header(&[0xFF, 0xEB, 0x90, 0x00]).is_none());
    // Reserved layer (0b00)
    assert!(parse_frame_header(&[0xFF, 0xF9, 0x90, 0x00]).is_none());
    // "free" bitrate (index 0)
    assert!(parse_frame_header(&[0xFF, 0xFB, 0x00, 0x00]).is_none());
    // Reserved sample rate (index 3)
    assert!(parse_frame_header(&[0xFF, 0xFB, 0x9C, 0x00]).is_none());
}

#[test]
fn xing_gives_the_frame_count() {
    let header = parse_frame_header(&header_128()).unwrap();
    let mut frame = header_128().to_vec();
    frame.extend(vec![0u8; 32]); // MPEG-1 stereo side info
    frame.extend_from_slice(b"Xing");
    frame.extend_from_slice(&0x0003u32.to_be_bytes()); // frames + bytes
    frame.extend_from_slice(&1000u32.to_be_bytes());
    frame.extend_from_slice(&500_000u32.to_be_bytes());
    let info = read_vbr_header(&frame, &header).expect("Xing detected");
    assert_eq!(info.frames, 1000);
    assert_eq!(info.bytes, 500_000);
}

#[test]
fn layer_i_and_ii_keep_their_own_timing_when_payload_matches_layer_iii_tags() {
    for (header, codec) in [
        ([0xff, 0xff, 0x90, 0x00], "mp1"),
        ([0xff, 0xfd, 0x90, 0x00], "mp2"),
    ] {
        let frame = parse_frame_header(&header).unwrap();
        let duration = (frame.frame_len as u64 * 2 * 8) / u64::from(frame.bitrate_kbps);
        for marker in [b"Xing", b"Info", b"VBRI"] {
            let mut bytes = vec![0; frame.frame_len * 2];
            bytes[..4].copy_from_slice(&header);
            bytes[frame.frame_len..frame.frame_len + 4].copy_from_slice(&header);
            bytes[36..40].copy_from_slice(marker);
            if marker == b"VBRI" {
                bytes[50..54].copy_from_slice(&1_000u32.to_be_bytes());
            } else {
                bytes[40..44].copy_from_slice(&1u32.to_be_bytes());
                bytes[44..48].copy_from_slice(&1_000u32.to_be_bytes());
                bytes[48..52].copy_from_slice(b"LAME");
                bytes[69..72].copy_from_slice(&[0x01, 0x20, 0x34]);
            }
            let source = super::super::test_support::BinaryFile::new("mp3", &bytes);
            for tags in [source.read().unwrap(), source.read_from_file().unwrap()] {
                assert_eq!(tags.properties.codec, codec);
                assert_eq!(tags.properties.duration_ms, Some(duration), "{marker:?}");
                assert_eq!(tags.properties.bitrate_kbps, Some(frame.bitrate_kbps));
                assert_eq!(tags.first("encoder_delay"), None);
                assert_eq!(tags.first("encoder_padding"), None);
            }
        }
    }
}

#[test]
fn frame_detection_ignores_stray_bytes() {
    let header = header_128();
    let mut data = vec![0x00, 0xFF, 0x12, 0x34]; // false start
    let frame_len = parse_frame_header(&header).unwrap().frame_len;
    data.extend_from_slice(&header);
    data.extend(vec![0u8; frame_len - 4]);
    data.extend_from_slice(&header); // second frame, for confirmation
    data.extend(vec![0u8; frame_len - 4]);
    let (offset, parsed) = find_first_frame(&data).expect("frame found");
    assert_eq!(offset, 4);
    assert_eq!(parsed.sample_rate, 44_100);
}

#[test]
fn mpeg_cbr_properties_require_a_complete_frame_before_the_id3v1_trailer() {
    let header = header_128();
    let frame_len = parse_frame_header(&header).unwrap().frame_len;
    let title = b"Retained title";
    let mut trailer = [0; 128];
    trailer[..3].copy_from_slice(b"TAG");
    trailer[3..3 + title.len()].copy_from_slice(title);

    for (audio_len, expected) in [
        (header.len(), None),
        (frame_len - 1, None),
        (frame_len, Some(26)),
    ] {
        let mut bytes = vec![0; audio_len];
        bytes[..header.len()].copy_from_slice(&header);
        bytes.extend(trailer);
        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.first("title"), Some("Retained title"));
            assert_eq!(
                tags.properties.duration_ms, expected,
                "audio bytes: {audio_len}"
            );
            assert_eq!(tags.properties.sample_rate, expected.map(|_| 44_100));
            assert_eq!(tags.properties.bitrate_kbps, expected.map(|_| 128));
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
}

#[test]
fn cbr_info_without_a_frame_count_keeps_the_duration_estimate() {
    let header = header_128();
    let frame_len = parse_frame_header(&header).unwrap().frame_len;
    for (marker, count, audio_len, expected) in [
        (b"Info", None, frame_len * 2, Some((52, 128))),
        (b"Info", Some(0_u32), frame_len * 2, Some((52, 128))),
        (b"Info", Some(4), frame_len * 2, Some((104, 64))),
        (b"Xing", None, frame_len * 2, None),
        (b"Info", None, 70, None),
    ] {
        let mut bytes = vec![0; audio_len];
        bytes[..4].copy_from_slice(&header);
        if audio_len >= frame_len * 2 {
            bytes[frame_len..frame_len + 4].copy_from_slice(&header);
        }
        bytes[36..40].copy_from_slice(marker);
        bytes[40..44].copy_from_slice(&u32::from(count.is_some()).to_be_bytes());
        let lame = if let Some(count) = count {
            bytes[44..48].copy_from_slice(&count.to_be_bytes());
            48
        } else {
            44
        };
        bytes[lame..lame + 4].copy_from_slice(b"LAME");
        bytes[lame + 21..lame + 24].copy_from_slice(&[0, 0xc0, 34]);

        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.properties.duration_ms, expected.map(|(ms, _)| ms));
            assert_eq!(tags.properties.bitrate_kbps, expected.map(|(_, kbps)| kbps));
            assert_eq!(tags.first("encoder_delay"), Some("12"));
            assert_eq!(tags.first("encoder_padding"), Some("34"));
        }
    }
}

#[test]
fn real_mpeg_layer_two_is_not_labelled_as_layer_three() {
    let Some(ffmpeg) = crate::ffmpeg::find() else {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "MPEG Layer II regression requires ffmpeg"
        );
        return;
    };
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.wav");
    let encoded = super::super::test_support::BinaryFile::new("mp3", &[]);
    let result = std::process::Command::new(ffmpeg)
        .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
        .arg(&source)
        .args(["-c:a", "mp2", "-b:a", "192k", "-f", "mp2"])
        .arg(encoded.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for tags in [encoded.read().unwrap(), encoded.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "mp2");
        assert_eq!(tags.properties.sample_rate, Some(44_100));
        assert_eq!(tags.properties.channels, Some(1));
        assert_eq!(tags.properties.bitrate_kbps, Some(192));
        assert!(tags.properties.duration_ms.is_some_and(|ms| ms > 0));
        assert!(!tags.properties.lossless);
    }
    let ordinary = super::super::test_support::BinaryFile::new(
        "mp3",
        include_bytes!("../../tests/fixtures/track.mp3"),
    );
    for tags in [ordinary.read().unwrap(), ordinary.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "mp3");
        assert!(tags.properties.duration_ms.is_some_and(|ms| ms > 0));
    }
}

#[test]
fn m0_audit_mpeg_stream_metadata_cannot_borrow_from_following_frames() {
    fn stream(header: [u8; 4], frames: usize) -> Vec<u8> {
        let length = parse_frame_header(&header).unwrap().frame_len;
        let mut bytes = vec![0; length * frames];
        for frame in bytes.chunks_exact_mut(length) {
            frame[..4].copy_from_slice(&header);
        }
        bytes
    }

    // At 8 kb/s and 24 kHz, each MPEG-2 Layer III frame holds 24 bytes.
    let short_stereo = [0xff, 0xf3, 0x14, 0x00];
    let short_mono = [0xff, 0xf3, 0x14, 0xc0];
    assert_eq!(parse_frame_header(&short_stereo).unwrap().frame_len, 24);
    let baseline = stream(short_stereo, 3);
    let mut foreign_vbri = baseline.clone();
    // VBRI's nominal offset 36 falls in the next frame, not the first.
    foreign_vbri[36..40].copy_from_slice(b"VBRI");
    let mut split_xing = stream(short_mono, 2);
    split_xing[13..17].copy_from_slice(b"Xing");
    split_xing[17..21].copy_from_slice(&1_u32.to_be_bytes());
    // Only three count bytes fit in frame one. The next 0xff is sync.
    assert_eq!(&split_xing[21..25], &[0, 0, 0, 0xff]);

    // A readable Xing count does not make a partial LAME tag complete.
    let half_lame_header = [0xff, 0xe3, 0x14, 0xc0]; // 48 bytes @12 kHz
    assert_eq!(parse_frame_header(&half_lame_header).unwrap().frame_len, 48);
    let mut split_lame = stream(half_lame_header, 2);
    split_lame[13..17].copy_from_slice(b"Xing");
    split_lame[17..21].copy_from_slice(&1_u32.to_be_bytes());
    split_lame[21..25].copy_from_slice(&2_u32.to_be_bytes());
    split_lame[25..29].copy_from_slice(b"LAME");
    assert_eq!(&split_lame[46..49], &[0, 0, 0xff]);

    let mut own_vbri = stream(header_128(), 2);
    own_vbri[36..40].copy_from_slice(b"VBRI");
    let own_bytes = own_vbri.len() as u32;
    own_vbri[46..50].copy_from_slice(&own_bytes.to_be_bytes());
    own_vbri[50..54].copy_from_slice(&2_u32.to_be_bytes());
    let mut own_lame = stream([0xff, 0xe3, 0x24, 0xc0], 2); // 96 bytes/frame
    own_lame[13..17].copy_from_slice(b"Xing");
    own_lame[17..21].copy_from_slice(&1_u32.to_be_bytes());
    own_lame[21..25].copy_from_slice(&2_u32.to_be_bytes());
    own_lame[25..29].copy_from_slice(b"LAME");
    own_lame[46..49].copy_from_slice(&[0, 0xc0, 34]); // delay 12, padding 34

    // Metadata admission is not a full audio-integrity check. Keep complete
    // own-frame headers readable even when the remaining audio is absent.
    let truncated_vbri = own_vbri[..62].to_vec();
    let truncated_lame = own_lame[..49].to_vec();

    let mut failures = Vec::new();
    for (name, bytes, duration, gapless) in [
        ("ordinary CBR", baseline, 72, None),
        ("VBRI outside first frame", foreign_vbri, 72, None),
        ("Xing count crosses frame", split_xing, 48, None),
        ("LAME crosses frame", split_lame, 96, None),
        ("VBRI inside frame", own_vbri, 52, None),
        ("complete VBRI in truncated frame", truncated_vbri, 52, None),
        ("LAME inside frame", own_lame, 96, Some(("12", "34"))),
        (
            "complete LAME in truncated frame",
            truncated_lame,
            96,
            Some(("12", "34")),
        ),
    ] {
        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
        let mut file = File::open(fixture.path()).unwrap();
        for (reader, result) in [
            ("path", fixture.read()),
            ("descriptor", fixture.read_from_file()),
            ("native", read(&mut file, bytes.len() as u64)),
        ] {
            let tags = result.unwrap();
            assert_eq!(tags.properties.codec, "mp3", "{name}/{reader}");
            let actual_gapless = tags
                .first("encoder_delay")
                .zip(tags.first("encoder_padding"));
            if tags.properties.duration_ms != Some(duration) || actual_gapless != gapless {
                failures.push(format!(
                    "{name}/{reader}: duration={:?} gapless={actual_gapless:?}, expected {duration}/{gapless:?}",
                    tags.properties.duration_ms
                ));
            }
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
