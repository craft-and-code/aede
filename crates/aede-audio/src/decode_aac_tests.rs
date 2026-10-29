use super::*;

#[path = "decode_aac_test_fixtures.rs"]
mod fixtures;

#[test]
fn native_aac_lc_uses_the_playable_edit_window_and_codec_format() {
    for (name, rate, channels, frames, reference) in [
        ("mono441", 44100, 1usize, 10001usize, "mono441"),
        ("stereo48", 48000, 2, 48013, "stereo48"),
        ("stereo96", 96000, 2, 12037, "stereo96"),
        ("short48", 48000, 1, 121, "short48"),
        ("coarse48", 48000, 2, 48013, "stereo48"),
        ("stream48", 48000, 2, 240013, "stream48"),
    ] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-aac");
        let source = root.join(format!("{name}.m4a"));
        let before = std::fs::read(&source).unwrap();
        let mut decoder = PcmStreamDecoder::open(&source).unwrap();
        assert_eq!((decoder.sample_rate, decoder.channels), (rate, channels));
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len(), frames * channels, "{name}");
        let bytes = std::fs::read(root.join(format!("{reference}.f32"))).unwrap();
        let expected: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        assert_eq!(expected.len(), actual.len());
        let error: f64 = actual
            .iter()
            .zip(&expected)
            .map(|(&a, &b)| f64::from(a - b).powi(2))
            .sum();
        let signal: f64 = expected.iter().map(|&v| f64::from(v).powi(2)).sum();
        assert!(actual.iter().all(|v| v.is_finite()));
        assert!(
            error < signal * 1e-8,
            "{name}: independent decoder SNR below 80 dB ({error}/{signal})"
        );
        assert_eq!(std::fs::read(source).unwrap(), before);
    }
}

#[test]
fn native_adts_keeps_coded_frames_without_inventing_gapless_metadata() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-aac/mono441.aac");
    let mut decoder = PcmStreamDecoder::open(&path).unwrap();
    assert_eq!((decoder.sample_rate, decoder.channels), (44100, 1));
    let mut frames = 0;
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        frames += chunk.len();
    }
    assert_eq!(frames, 11 * 1024);
}

#[test]
fn missing_aac_tail_is_an_error_and_cancellation_retires_buffered_pcm() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-aac");
    let mut bytes = std::fs::read(root.join("stereo48.m4a")).unwrap();
    // Remove the final packet while retaining the complete MP4 index.
    let table = bytes.windows(4).position(|b| b == b"stsz").unwrap() + 4;
    let count = u32::from_be_bytes(bytes[table + 8..table + 12].try_into().unwrap()) as usize;
    let last = table + 12 + (count - 1) * 4;
    let size = u32::from_be_bytes(bytes[last..last + 4].try_into().unwrap()) as usize;
    bytes.truncate(bytes.len() - size);
    let mdat = bytes.windows(4).position(|b| b == b"mdat").unwrap() - 4;
    let length = (bytes.len() - mdat) as u32;
    bytes[mdat..mdat + 4].copy_from_slice(&length.to_be_bytes());
    let temporary = crate::test_support::Wave::new(&[0.0], 1);
    let path = temporary.0.clone();
    std::fs::write(&path, &bytes).unwrap();
    let mut source = PcmStreamDecoder::open(&path).unwrap();
    loop {
        match source.next_chunk() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("a missing AAC packet must not become successful EOF"),
            Err(_) => break,
        }
    }
    assert!(source.next_chunk().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let mut source = PcmStreamDecoder::open(&root.join("stereo48.m4a")).unwrap();
    assert!(source.next_chunk().unwrap().is_some());
    assert!(
        source
            .next_chunk_admitted(|| Err(DecodeError("cancelled".into())))
            .is_err()
    );
    assert!(source.next_chunk().is_err());
}

#[test]
fn unsupported_aac_edits_are_refused_before_native_pcm_admission() {
    let original = include_bytes!("../tests/fixtures/native-aac/stereo48.m4a");
    let edit = original.windows(4).position(|b| b == b"elst").unwrap() + 4;
    for (offset, value) in [
        (edit + 4, 2u32),
        (edit + 12, u32::MAX),
        (edit + 16, 0),
        (edit, 1),
    ] {
        let temporary = crate::test_support::Wave::new(&[0.0], 1);
        let path = temporary.0.clone();
        let mut bytes = original.to_vec();
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        std::fs::write(&path, &bytes).unwrap();
        assert!(
            PcmStreamDecoder::open(&path).is_err(),
            "edit at {offset}: {value}"
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn sample_accurate_aac_edits_are_not_rounded_into_another_duration() {
    let original = include_bytes!("../tests/fixtures/native-aac/stereo48.m4a");
    let edit = original.windows(4).position(|b| b == b"elst").unwrap() + 4;
    for duration in [48012u32, 48014] {
        let temporary = crate::test_support::Wave::new(&[0.0], 1);
        let mut bytes = original.to_vec();
        bytes[edit + 8..edit + 12].copy_from_slice(&duration.to_be_bytes());
        std::fs::write(&temporary.0, &bytes).unwrap();
        assert!(
            PcmStreamDecoder::open(&temporary.0).is_err(),
            "an explicit {duration}-frame edit must not be admitted as 48013 frames"
        );
        assert_eq!(std::fs::read(&temporary.0).unwrap(), bytes);
    }
}

#[test]
fn aac_encoder_preroll_can_span_several_packets_without_changing_channels() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-aac");
    let original = std::fs::read(root.join("stereo48.m4a")).unwrap();
    let edit = original.windows(4).position(|b| b == b"elst").unwrap() + 4;
    let movie = original.windows(4).position(|b| b == b"mvhd").unwrap() + 4;
    let track = original.windows(4).position(|b| b == b"tkhd").unwrap() + 4;
    let mut full = PcmStreamDecoder::open(&root.join("stereo48.m4a")).unwrap();
    let mut expected = Vec::new();
    while let Some(pcm) = full.next_chunk().unwrap() {
        expected.extend(pcm);
    }
    for delay in [2112u32, 3072] {
        let mut bytes = original.to_vec();
        let skipped = delay - 1024;
        let duration = 48013 - skipped;
        bytes[edit + 8..edit + 12].copy_from_slice(&duration.to_be_bytes());
        bytes[edit + 12..edit + 16].copy_from_slice(&delay.to_be_bytes());
        bytes[movie + 16..movie + 20].copy_from_slice(&duration.to_be_bytes());
        bytes[track + 20..track + 24].copy_from_slice(&duration.to_be_bytes());
        let temporary = crate::test_support::Wave::new(&[0.0], 1);
        std::fs::write(&temporary.0, &bytes).unwrap();
        let mut source = PcmStreamDecoder::open(&temporary.0).unwrap();
        assert_eq!((source.sample_rate, source.channels), (48000, 2));
        let mut pcm = Vec::new();
        while let Some(chunk) = source.next_chunk().unwrap() {
            pcm.extend(chunk);
        }
        assert_eq!(pcm, &expected[skipped as usize * 2..]);
        assert_eq!(pcm.len(), duration as usize * 2);
        let mut retired = PcmStreamDecoder::open(&temporary.0).unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            retired
                .next_chunk_admitted(|| {
                    calls.set(calls.get() + 1);
                    if calls.get() > 3 {
                        Err(DecodeError("cancelled during encoder pre-roll".into()))
                    } else {
                        Ok(())
                    }
                })
                .is_err()
        );
        assert!(retired.next_chunk().is_err());
        assert_eq!(std::fs::read(&temporary.0).unwrap(), bytes);
    }
}
#[test]
fn raw_adts_aac_keeps_every_coded_frame_without_a_bitrate_duration_guess() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    let path = root.join("surround-lc.aac");
    let original = std::fs::read(&path).unwrap();
    let reference = std::fs::read(root.join("surround-lc.aac.f32")).unwrap();
    let mut decoder = crate::decode::PcmStreamDecoder::open(&path).unwrap();
    let mut actual = Vec::new();
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        actual.extend(chunk);
    }
    assert_eq!(decoder.sample_rate, 48000);
    assert_eq!(decoder.channels, 6);
    assert_eq!(actual.len() * 4, reference.len());
    for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
        assert!((a - f32::from_le_bytes(*b)).abs() < 0.000002);
    }
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn adts_transport_headers_and_final_packet_are_checked_before_pcm() {
    let original = include_bytes!("../tests/fixtures/format-parity/surround-lc.aac");
    let second = ((usize::from(original[3]) & 3) << 11)
        | (usize::from(original[4]) << 3)
        | (usize::from(original[5]) >> 5);
    let mut clock = original.to_vec();
    clock[second + 2] = (clock[second + 2] & 0xc3) | (4 << 2);
    let mut channels = original.to_vec();
    channels[second + 2] &= !1;
    channels[second + 3] = (channels[second + 3] & 0x3f) | (2 << 6);
    let mut profile = original.to_vec();
    profile[second + 2] &= 0x3f;
    for bytes in [
        original[..original.len() - 1].to_vec(),
        clock,
        channels,
        profile,
    ] {
        let source = crate::test_support::Wave::new(&[], 1);
        std::fs::write(&source.0, &bytes).unwrap();
        assert!(crate::decode::PcmStreamDecoder::open(&source.0).is_err());
        assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
    }
    let source = crate::test_support::Wave::new(&[], 1);
    std::fs::write(&source.0, original).unwrap();
    let mut decoder = crate::decode::PcmStreamDecoder::open(&source.0).unwrap();
    // A later read failure must not be returned as ordinary source EOF.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&source.0)
        .unwrap()
        .set_len((original.len() - 1) as u64)
        .unwrap();
    loop {
        match decoder.next_chunk() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("ADTS completed after source truncation"),
            Err(_) => break,
        }
    }
    assert!(decoder.next_chunk().is_err());
}

#[test]
fn adts_id3_metadata_and_mpeg2_keep_the_independent_lc_pcm() {
    let original = include_bytes!("../tests/fixtures/format-parity/surround-lc.aac");
    let mut tagged = b"ID3\x04\0\0\0\x01\0\0".to_vec();
    tagged.resize(10 + 16384, 0);
    tagged.extend(original);
    let mut trailing = original.to_vec();
    trailing.extend(b"TAG");
    trailing.resize(original.len() + 128, 0);
    let mpeg2 = include_bytes!("../tests/fixtures/format-parity/surround-lc-mpeg2.aac");
    let reference = include_bytes!("../tests/fixtures/format-parity/surround-lc.aac.f32");
    for bytes in [tagged.as_slice(), mpeg2, trailing.as_slice()] {
        let source = crate::test_support::Wave::new(&[], 1);
        std::fs::write(&source.0, bytes).unwrap();
        let mut decoder = crate::decode::PcmStreamDecoder::open(&source.0).unwrap();
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
            assert!((a - f32::from_le_bytes(*b)).abs() < 0.000002);
        }
        assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
    }
}
#[test]
fn indexed_surround_aac_preserves_normative_speaker_roles_and_pcm() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for (name, channels, mask) in [
        ("wide-aac.mka", 8, 0xff),
        ("back61-aac.m4a", 7, 0x13f),
        ("surround71-aac.m4a", 8, 0x63f),
        ("height-aac.m4a", 8, 0x503f),
    ] {
        let path = root.join(name);
        let original = std::fs::read(&path).unwrap();
        let reference = std::fs::read(root.join(format!("{name}.f32"))).unwrap();
        let mut decoder = PcmStreamDecoder::open(&path).unwrap();
        assert_eq!(decoder.channel_mask, Some(mask), "{name}");
        assert_eq!((decoder.channels, decoder.sample_rate), (channels, 48000));
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        let expected: Vec<_> = reference
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        for channel in 0..channels {
            let maximum = actual
                .chunks_exact(channels)
                .zip(expected.chunks_exact(channels))
                .map(|(a, b)| (a[channel] - b[channel]).abs())
                .fold(0.0_f32, f32::max);
            let closest = (0..channels)
                .min_by(|&a, &b| {
                    let error = |other| {
                        actual
                            .chunks_exact(channels)
                            .zip(expected.chunks_exact(channels))
                            .map(|(a, b)| f64::from(a[channel] - b[other]).powi(2))
                            .sum::<f64>()
                    };
                    error(a).total_cmp(&error(b))
                })
                .unwrap();
            assert!(
                maximum < 0.000002,
                "{name}, channel {channel}: maximum {maximum}, closest reference channel {closest}"
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
}

#[test]
fn scanned_adts_uses_the_same_exact_access_unit_inventory() {
    let encoded = include_bytes!("../tests/fixtures/format-parity/surround-lc.aac");
    let reference = include_bytes!("../tests/fixtures/format-parity/surround-lc.aac.f32");
    let mut bytes = b"leading bytes".to_vec();
    bytes.extend(encoded);
    let source = crate::test_support::Wave::new(&[], 1);
    std::fs::write(&source.0, &bytes).unwrap();
    let probed = super::probe_file(
        std::fs::File::open(&source.0).unwrap(),
        &Hint::new(),
        &FormatOptions {
            enable_gapless: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(probed.params.n_frames, Some(11264));
    let mut decoder = PcmStreamDecoder::open(&source.0).unwrap();
    let mut actual = Vec::new();
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        actual.extend(chunk);
    }
    assert_eq!(actual.len() * 4, reference.len());
    for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
        assert!((a - f32::from_le_bytes(*b)).abs() < 0.000002);
    }
    assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
}

#[test]
fn aac_mp4_after_unqualified_leading_boxes_is_refused() {
    let bytes = fixtures::after_uuid();
    let source = crate::test_support::Wave::new(&[], 1);
    std::fs::write(&source.0, &bytes).unwrap();
    assert!(PcmStreamDecoder::open(&source.0).is_err());
    assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
}
