use super::*;
use crate::test_support::Wave;

#[test]
#[cfg(not(feature = "experimental-ac3"))]
fn default_decoder_refuses_ac3_in_matroska_and_mp4() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ac3");
    for name in ["stereo.mka", "enhanced.mp4"] {
        assert!(
            PcmStreamDecoder::open(&fixtures.join(name)).is_err(),
            "{name}"
        );
    }
}

#[test]
fn local_packets_preserve_samples_and_header_until_eof() {
    let input = vec![0.25, -0.5, 0.75, 0.];
    let wave = Wave::new(&input, 2);
    let mut decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    assert_eq!(decoder.sample_rate, 48_000);
    assert_eq!(decoder.channels, 2);
    let mut result = Vec::new();
    while let Some(packet) = decoder.next_chunk().unwrap() {
        result.extend(packet);
    }
    assert_eq!(result, input);
    assert!(decoder.next_chunk().unwrap().is_none());
}

#[test]
fn a_confirmed_eof_never_polls_the_packet_reader_again() {
    let wave = Wave::new(&[0.25, -0.5], 2);
    let mut decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    assert_eq!(decoder.next_chunk().unwrap().unwrap(), vec![0.25, -0.5]);
    assert!(decoder.next_chunk().unwrap().is_none());
    let evidence = decoder.integrity();
    assert!(evidence.completed);

    let (mut decoder, reads) = fixtures::panic_on_next_packet(decoder);
    let refusal = decoder
        .next_chunk_f64_admitted(|| Err(DecodeError("retired".into())))
        .unwrap_err();
    assert_eq!(refusal.to_string(), "retired");
    assert!(decoder.next_chunk_f64().unwrap().is_none());
    assert!(decoder.next_chunk().unwrap().is_none());
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(decoder.integrity(), evidence);
}

#[test]
fn non_finite_samples_cannot_reach_a_device() {
    let wave = Wave::new(&[0., f32::NAN], 2);
    let mut decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    assert!(
        decoder
            .next_chunk()
            .unwrap_err()
            .to_string()
            .contains("non-finite")
    );
}
#[test]
fn the_float32_reader_refuses_overflow_without_affecting_the_float64_reader() {
    for magnitude in [1.0e100, -1.0e100] {
        let input = [0.25, magnitude, -1.25, 0.0];
        let wave = Wave::new_f64(&input, 2);
        let original = std::fs::read(&wave.0).unwrap();
        let mut narrowed = PcmStreamDecoder::open(&wave.0).unwrap();
        let error = narrowed.next_chunk().unwrap_err().to_string();
        assert!(error.contains("finite float32"), "{error}");
        assert!(narrowed.next_chunk().is_err());
        assert!(narrowed.next_chunk_f64().is_err());
        assert!(!narrowed.integrity().completed);

        let mut native = PcmStreamDecoder::open(&wave.0).unwrap();
        let mut actual = Vec::new();
        while let Some(block) = native.next_chunk_f64().unwrap() {
            actual.extend(block);
        }
        assert_eq!(actual, input);
        assert_eq!(std::fs::read(&wave.0).unwrap(), original);
    }

    let wave = Wave::new_f64(&[1.25, -2.0], 2);
    let mut decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    assert_eq!(decoder.next_chunk().unwrap(), Some(vec![1.25, -2.0]));
    assert!(decoder.next_chunk().unwrap().is_none());
}

#[test]
fn invalid_header_and_non_regular_sources_are_errors() {
    assert!(PcmStreamDecoder::open(&std::env::temp_dir()).is_err());
    let wave = Wave::new(&[0., 0.], 2);
    std::fs::write(&wave.0, b"RIFF").unwrap();
    assert!(PcmStreamDecoder::open(&wave.0).is_err());
}

#[test]
fn retired_packet_read_cannot_consume_or_publish_the_next_packet() {
    let wave = Wave::new(&[0.25, -0.25], 2);
    let mut decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    assert!(
        decoder
            .next_chunk_admitted(|| Err(DecodeError("retired".into())))
            .is_err()
    );
    assert_eq!(decoder.next_chunk().unwrap().unwrap(), vec![0.25, -0.25]);
}

use fixtures::{Source, flac_with_metadata, matroska_with_timestamp_scale, native_flac};

#[test]
fn native_alac_uses_codec_clock_channels_and_exact_original_samples() {
    for (name, rate, channels, bits, frames) in [
        ("mono16", 44_100, 1usize, 16, 10_001usize),
        ("stereo24", 96_000, 2, 24, 48_013),
        ("stereo24-clock192k", 96_000, 2, 24, 48_013),
        ("stereo24-clock48k", 96_000, 2, 24, 48_013),
        ("surround16-layout", 48_000, 6, 16, 10_001),
        ("layout3-16", 48_000, 3, 16, 10_001),
        ("layout4-16", 48_000, 4, 16, 10_001),
        ("layout5-16", 48_000, 5, 16, 10_001),
        ("layout7-16", 48_000, 7, 16, 10_001),
        ("layout8-16", 48_000, 8, 16, 10_001),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/native-alac")
            .join(format!("{name}.m4a"));
        let before = std::fs::read(&path).unwrap();
        let mut decoder = PcmStreamDecoder::open(&path).unwrap();
        assert_eq!((decoder.sample_rate, decoder.channels), (rate, channels));
        if channels > 2 {
            let mask = [0x007, 0x107, 0x607, 0x60f, 0x70f, 0x6cf][channels - 3];
            assert_eq!(decoder.channel_mask, Some(mask), "{name}");
        }
        let mut samples = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            samples.extend(chunk);
        }
        assert_eq!(samples.len(), frames * channels);
        for (index, sample) in samples.iter().enumerate() {
            let frame = index / channels;
            let channel = index % channels;
            let integer = ((frame * 104729 + channel * 49999) % (1usize << bits)) as i64
                - (1i64 << (bits - 1));
            assert_eq!(*sample, integer as f32 / (1u32 << (bits - 1)) as f32);
        }
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

#[test]
fn truncated_alac_audio_is_not_a_successful_shortened_track() {
    let original = include_bytes!("../tests/fixtures/native-alac/stereo24.m4a");
    let source = Source::new(&original[..original.len() - 2000]);
    if let Ok(mut decoder) = PcmStreamDecoder::open(source.path()) {
        let mut frames = 0;
        loop {
            match decoder.next_chunk() {
                Ok(Some(chunk)) => frames += chunk.len() / decoder.channels,
                Ok(None) => panic!("truncated ALAC completed with {frames} frames"),
                Err(_) => break,
            }
        }
    }
}

#[test]
fn corrupt_alac_packets_cannot_be_skipped_as_successful_audio() {
    let original = include_bytes!("../tests/fixtures/native-alac/stereo24.m4a");
    let audio = original
        .windows(4)
        .position(|bytes| bytes == b"mdat")
        .unwrap()
        + 4;
    for first_byte in [0xe0, 0xff, 0x00] {
        let mut bytes = original.to_vec();
        bytes[audio] = first_byte;
        let source = Source::new(&bytes);
        let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
        let mut frames = 0;
        loop {
            match decoder.next_chunk() {
                Ok(Some(chunk)) => frames += chunk.len() / decoder.channels,
                Ok(None) => panic!("corrupt ALAC completed with {frames} frames"),
                Err(_) => break,
            }
        }
        assert!(decoder.next_chunk().is_err());
    }
}

#[test]
fn alac_header_length_disagreement_is_terminal_in_both_directions() {
    let original = include_bytes!("../tests/fixtures/native-alac/stereo24.m4a");
    let header = original
        .windows(4)
        .position(|bytes| bytes == b"mdhd")
        .unwrap()
        + 4;
    assert_eq!(original[header], 0);
    for frames in [47913u32, 48113] {
        let mut bytes = original.to_vec();
        bytes[header + 16..header + 20].copy_from_slice(&frames.to_be_bytes());
        let source = Source::new(&bytes);
        let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
        loop {
            match decoder.next_chunk() {
                Ok(Some(_)) => {}
                Ok(None) => panic!("inconsistent ALAC duration was accepted"),
                Err(_) => break,
            }
        }
        assert!(decoder.next_chunk().is_err());
    }
}

#[test]
fn alac_with_a_coarser_media_clock_cannot_complete_with_an_absent_packet() {
    let mut bytes = include_bytes!("../tests/fixtures/native-alac/stereo24-clock48k.m4a").to_vec();
    let sizes = bytes.windows(4).position(|b| b == b"stsz").unwrap() + 4;
    let count = u32::from_be_bytes(bytes[sizes + 8..sizes + 12].try_into().unwrap()) as usize;
    let last = sizes + 12 + (count - 1) * 4;
    let missing = u32::from_be_bytes(bytes[last..last + 4].try_into().unwrap()) as usize;
    bytes.truncate(bytes.len() - missing);
    let mdat = bytes.windows(4).position(|b| b == b"mdat").unwrap() - 4;
    let extent = (bytes.len() - mdat) as u32;
    bytes[mdat..mdat + 4].copy_from_slice(&extent.to_be_bytes());
    let source = Source::new(&bytes);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    let mut frames = 0;
    loop {
        match decoder.next_chunk() {
            Ok(Some(samples)) => frames += samples.len() / 2,
            Ok(None) => panic!("incomplete ALAC succeeded with {frames} frames"),
            Err(_) => break,
        }
    }
    assert!(decoder.next_chunk().is_err());
}

#[test]
fn alac_packet_pcm_length_must_match_its_media_duration_before_publication() {
    let original = include_bytes!("../tests/fixtures/native-alac/stereo24-clock48k.m4a");
    let sizes = original.windows(4).position(|b| b == b"stsz").unwrap() + 4;
    let count = u32::from_be_bytes(original[sizes + 8..sizes + 12].try_into().unwrap()) as usize;
    let packet_sizes: Vec<_> = (0..count)
        .map(|i| {
            let at = sizes + 12 + 4 * i;
            u32::from_be_bytes(original[at..at + 4].try_into().unwrap()) as usize
        })
        .collect();
    let audio = original.windows(4).position(|b| b == b"mdat").unwrap() + 4;
    let last = audio + packet_sizes[..count - 1].iter().sum::<usize>();
    let mut bytes = original[..audio].to_vec();
    bytes.extend_from_slice(&original[last..last + packet_sizes[count - 1]]);
    bytes.extend_from_slice(&original[audio + packet_sizes[0]..]);
    bytes[sizes + 12..sizes + 16].copy_from_slice(&(packet_sizes[count - 1] as u32).to_be_bytes());
    let extent = (bytes.len() - (audio - 8)) as u32;
    bytes[audio - 8..audio - 4].copy_from_slice(&extent.to_be_bytes());
    let source = Source::new(&bytes);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    assert!(
        decoder.next_chunk().is_err(),
        "a short packet cannot publish PCM under a longer media duration"
    );
    assert!(decoder.next_chunk().is_err());
}

#[test]
fn retired_alac_decode_cannot_publish_or_resume_buffered_audio() {
    for name in ["mono16", "stereo24"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/native-alac")
            .join(format!("{name}.m4a"));
        let mut decoder = PcmStreamDecoder::open(&path).unwrap();
        let mut checks = 0;
        assert!(
            decoder
                .next_chunk_admitted(|| {
                    checks += 1;
                    if checks == 3 {
                        Err(DecodeError("retired during ALAC decode".into()))
                    } else {
                        Ok(())
                    }
                })
                .is_err()
        );
        assert!(decoder.next_chunk().is_err());
    }
}

fn decode_samples(path: &Path) -> Vec<f32> {
    let mut decoder = PcmStreamDecoder::open(path).unwrap();
    assert_eq!(decoder.sample_rate, 44_100);
    assert_eq!(decoder.channels, 1);
    let mut samples = Vec::new();
    while let Some(packet) = decoder.next_chunk().unwrap() {
        samples.extend(packet);
    }
    samples
}

#[test]
fn zero_rate_wave_returns_an_error_without_panicking_or_modifying_source() {
    let wave = Wave::new(&[0.25, -0.5], 1);
    let mut bytes = std::fs::read(&wave.0).unwrap();
    bytes[24..32].fill(0);
    std::fs::write(&wave.0, &bytes).unwrap();
    let result = PcmStreamDecoder::open(&wave.0);
    assert_eq!(std::fs::read(&wave.0).unwrap(), bytes);
    assert!(result.is_err());
}

#[test]
fn invalid_matroska_timestamps_return_errors_without_modifying_source() {
    for scale in [0, u64::from(u32::MAX) + 1] {
        let bytes = matroska_with_timestamp_scale(scale);
        let source = Source::new(&bytes);
        let result = PcmStreamDecoder::open(source.path());
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
        assert!(result.is_err(), "invalid timestamp scale {scale}");
    }
}

#[cfg(unix)]
#[test]
fn local_admission_refuses_a_fifo_without_waiting_for_a_writer() {
    const CHILD_PATH: &str = "AEDE_AUDIO_FIFO_TEST_PATH";
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        assert!(PcmStreamDecoder::open(Path::new(&path)).is_err());
        return;
    }

    let source = Source::new(&[]);
    std::fs::remove_file(source.path()).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(source.path())
            .status()
            .unwrap()
            .success()
    );
    // An isolated child can always be reaped if a blocking open regresses.
    let mut worker = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "decode::tests::local_admission_refuses_a_fifo_without_waiting_for_a_writer",
        ])
        .env(CHILD_PATH, source.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = worker.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            timed_out = true;
            worker.kill().unwrap();
            break worker.wait().unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(!timed_out, "a FIFO needs no media writer to be refused");
    assert!(status.success(), "FIFO refusal child failed: {status}");
}

#[test]
fn native_flac_preserves_real_pcm_and_source_bytes() {
    let bytes = native_flac();
    let source = Source::new(&bytes);
    let samples = decode_samples(source.path());
    assert_eq!(samples.len(), 44_100);
    assert_eq!(
        &samples[..12],
        &[0, 51, 102, 153, 203, 252, 301, 348, 394, 438, 480, 521]
            .map(|value| value as f32 / 32_768.)
    );
    assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn native_flac_ignores_unused_picture_lengths_when_decoding_pcm() {
    let original = Source::new(&native_flac());
    let reference = decode_samples(original.path());
    let bodies = [
        [3_u32, 65_536].map(u32::to_be_bytes).concat(),
        [3_u32, 0, 65_536].map(u32::to_be_bytes).concat(),
        [3_u32, 0, 0, 0, 0, 0, 0, 65_536]
            .map(u32::to_be_bytes)
            .concat(),
    ];
    for body in bodies {
        for leading_id3 in [false, true] {
            let bytes = flac_with_metadata(6, &body, leading_id3);
            let source = Source::new(&bytes);
            assert_eq!(decode_samples(source.path()), reference);
            assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
        }
    }
}

#[test]
fn native_flac_ignores_unused_comment_lengths_when_decoding_pcm() {
    let original = Source::new(&native_flac());
    let reference = decode_samples(original.path());
    let bodies = [
        65_536_u32.to_le_bytes().to_vec(),
        [0_u32, 1, 65_536].map(u32::to_le_bytes).concat(),
    ];
    for body in bodies {
        for leading_id3 in [false, true] {
            let bytes = flac_with_metadata(4, &body, leading_id3);
            let source = Source::new(&bytes);
            assert_eq!(decode_samples(source.path()), reference);
            assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
        }
    }
}

#[test]
fn native_flac_refuses_truncated_outer_metadata_without_modifying_source() {
    for leading_id3 in [false, true] {
        let mut bytes = flac_with_metadata(6, &[0; 8], leading_id3);
        // The final metadata body extends past the complete source, including audio.
        let metadata_header = 42 + usize::from(leading_id3) * 10;
        bytes[metadata_header + 1..metadata_header + 4].fill(0xff);
        let source = Source::new(&bytes);
        let result = PcmStreamDecoder::open(source.path());
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
        assert!(result.is_err());
    }
}

#[test]
fn native_flac_behind_junk_preserves_pcm_without_parsing_optional_picture_lengths() {
    let original = Source::new(&native_flac());
    let reference = decode_samples(original.path());
    let body = [3_u32, 65_536].map(u32::to_be_bytes).concat();
    let mut bytes = b"harmless leading bytes\0\x11\x22\x33".to_vec();
    bytes.extend(flac_with_metadata(6, &body, false));
    let source = Source::new(&bytes);
    assert_eq!(decode_samples(source.path()), reference);
    assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn native_flac_behind_multiple_id3_headers_preserves_pcm_without_parsing_optional_picture_lengths()
{
    let original = Source::new(&native_flac());
    let reference = decode_samples(original.path());
    let body = [3_u32, 65_536].map(u32::to_be_bytes).concat();
    let mut bytes = b"ID3\x04\0\0\0\0\0\0ID3\x04\0\0\0\0\0\0".to_vec();
    bytes.extend(flac_with_metadata(6, &body, true));
    let source = Source::new(&bytes);
    assert_eq!(decode_samples(source.path()), reference);
    assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn packet_reader_panic_returns_a_terminal_error_without_reusing_previous_pcm() {
    let bytes = native_flac();
    let source = Source::new(&bytes);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    assert!(!decoder.next_chunk().unwrap().unwrap().is_empty());
    let (mut decoder, calls) = fixtures::panic_on_next_packet(decoder);
    for _ in 0..3 {
        assert!(decoder.next_chunk().is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
    assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn codec_panic_returns_a_terminal_error_without_reusing_previous_pcm() {
    let bytes = native_flac();
    let source = Source::new(&bytes);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    assert!(!decoder.next_chunk().unwrap().unwrap().is_empty());
    let (mut decoder, calls) = fixtures::panic_on_next_decode(decoder);
    for _ in 0..3 {
        assert!(decoder.next_chunk().is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
    assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn admission_panic_remains_visible_without_consuming_the_next_packet() {
    let wave = Wave::new(&[0.25, -0.25], 2);
    let mut decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decoder.next_chunk_admitted(|| panic!("controlled admission panic"))
    }));
    assert!(result.is_err());
    assert_eq!(decoder.next_chunk().unwrap().unwrap(), vec![0.25, -0.25]);
}
#[test]
fn removed_speex_is_not_decoded() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native-extra/track.spx");
    let original = std::fs::read(&path).unwrap();
    assert!(super::PcmStreamDecoder::open(&path).is_err());
    assert!(super::PcmStreamDecoder::open_for_playback(&path).is_err());
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn aiff_declared_frame_count_must_agree_with_its_pcm_payload() {
    let original = include_bytes!("../tests/fixtures/format-parity/pcm16.aiff");
    let comm = original.windows(4).position(|b| b == b"COMM").unwrap();
    for frames in [10_000u32, 10_002] {
        let mut bytes = original.to_vec();
        bytes[comm + 10..comm + 14].copy_from_slice(&frames.to_be_bytes());
        let source = Source::new(&bytes);
        assert!(
            PcmStreamDecoder::open(source.path()).is_err(),
            "{frames} declared frames"
        );
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn aiff_multichannel_roles_require_a_source_layout_and_honor_its_bitmap() {
    let original = include_bytes!("../tests/fixtures/format-parity/pcm16.aiff");
    let position = original.windows(4).position(|b| b == b"CHAN").unwrap();
    let source = Source::new(original);
    let mut data = original.to_vec();
    data[position + 8..position + 12].copy_from_slice(&0x10000u32.to_be_bytes());
    data[position + 12..position + 16].copy_from_slice(&0x60fu32.to_be_bytes());
    fs::write(source.path(), &data).unwrap();
    let decoder = PcmStreamDecoder::open(source.path()).unwrap();
    assert_eq!(decoder.channel_mask, Some(0x60f));
    data.drain(position..position + 20);
    let size = data.len() as u32 - 8;
    data[4..8].copy_from_slice(&size.to_be_bytes());
    fs::write(source.path(), &data).unwrap();
    assert!(PcmStreamDecoder::open(source.path()).is_err());
}

#[test]
fn qualified_pcm_alac_aac_and_matroska_match_independent_pcm() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for name in [
        "pcm16.wav",
        "pcm24.wav",
        "pcm32.wav",
        "float32.wav",
        "float64.wav",
        "pcm16.aiff",
        "pcm24.aiff",
        "pcm32.aiff",
        "little16.aifc",
        "float32.aifc",
        "float64.aifc",
        "surround24.m4a",
        "surround-aac.m4a",
        "stereo-he-aac.m4a",
        "stereo-he-v2.m4a",
        "surround24.wv",
        "corrected.wv",
        "corrected384.wv",
        "surround24.ape",
        "surround32.ape",
        "surround-float.ape",
        "stereo-big-endian.ape",
        "surround-alac.mka",
        "surround-aac.mka",
        "surround-pcm.mka",
        "stereo-vorbis.mka",
        "stereo-flac.mka",
        "stereo-opus.webm",
        "stereo-pcm8.mka",
        "stereo-pcm8-be.mka",
        "stereo-mp2.mka",
        "stereo-sv7.mpc",
    ] {
        let path = root.join(name);
        let before = fs::read(&path).unwrap();
        let reference = fs::read(root.join(format!("{name}.f32"))).unwrap();
        let expected: Vec<f32> = reference
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| f32::from_le_bytes(*v))
            .collect();
        let opened = if name.starts_with("corrected") {
            PcmStreamDecoder::open_with_wavpack_correction(&path, &path.with_extension("wvc"))
        } else {
            PcmStreamDecoder::open(&path)
        };
        let mut decoder = opened.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            decoder.sample_rate,
            if name.contains("384") { 384000 } else { 48000 },
            "{name}"
        );
        assert_eq!(
            decoder.channels,
            if name.starts_with("stereo-") { 2 } else { 6 },
            "{name}"
        );
        let mut actual = Vec::new();
        while let Some(chunk) = decoder
            .next_chunk()
            .unwrap_or_else(|e| panic!("{name}: {e}"))
        {
            actual.extend(chunk);
        }
        assert_eq!(actual.len(), expected.len(), "{name}");
        let tolerance = if name.contains("opus") || name.contains("sv7") || name.contains("vorbis")
        {
            0.0002
        } else if name.contains("aac") || name.contains("he-v2") || name.contains("mp2") {
            0.000002
        } else {
            0.00000012
        };
        for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
            assert!((a - b).abs() <= tolerance, "{name} sample {i}: {a} != {b}");
        }
        assert_eq!(fs::read(path).unwrap(), before);
    }
}

#[test]
fn corrupt_selected_wavpack_correction_cannot_silently_use_lossy_pcm() {
    let source = Source::new(include_bytes!(
        "../tests/fixtures/format-parity/corrected.wv"
    ));
    let companion = source.path().with_extension("wvc");
    fs::write(&companion, b"not a WavPack correction").unwrap();
    assert!(PcmStreamDecoder::open_with_wavpack_correction(source.path(), &companion).is_err());
    assert_eq!(fs::read(&companion).unwrap(), b"not a WavPack correction");
    fs::remove_file(companion).unwrap();
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    let mut count = 0;
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        count += chunk.len();
    }
    assert_eq!(count, 10001 * 6);
}

#[test]
fn matroska_flac_unknown_sample_count_does_not_turn_container_ticks_into_pcm_frames() {
    let mut bytes = include_bytes!("../tests/fixtures/format-parity/stereo-flac.mka").to_vec();
    let marker = bytes.windows(4).position(|b| b == b"fLaC").unwrap();
    bytes[marker + 21] &= 0xf0;
    bytes[marker + 22..marker + 26].fill(0);
    let source = Source::new(&bytes);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    let mut count = 0;
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        count += chunk.len();
    }
    assert_eq!(count, 10001 * 2);
    assert_eq!(fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn truncated_pcm_waves_cannot_complete_as_shortened_tracks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for name in ["pcm16.wav", "float32.wav", "float64.wav"] {
        let original = fs::read(root.join(name)).unwrap();
        for missing in [1, 48] {
            let bytes = &original[..original.len() - missing];
            let source = Source::new(bytes);
            if let Ok(mut decoder) = PcmStreamDecoder::open(source.path()) {
                loop {
                    match decoder.next_chunk() {
                        Ok(Some(_)) => {}
                        Ok(None) => {
                            panic!("{name} with {missing} missing bytes completed successfully")
                        }
                        Err(_) => break,
                    }
                }
                assert!(decoder.next_chunk().is_err());
            }
            assert_eq!(fs::read(source.path()).unwrap(), bytes);
        }
    }
}

#[test]
fn riff_chunk_extents_and_odd_padding_are_checked_before_pcm() {
    let original = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity/float32.wav"),
    )
    .unwrap();
    // Shrinking the outer form does not repair its truncated data chunk.
    let mut short = original[..original.len() - 1].to_vec();
    let size = (short.len() - 8) as u32;
    short[4..8].copy_from_slice(&size.to_le_bytes());
    let source = Source::new(&short);
    assert!(PcmStreamDecoder::open(source.path()).is_err());
    assert_eq!(fs::read(source.path()).unwrap(), short);

    let mut padded = original;
    padded.extend(b"JUNK\x01\0\0\0\x7f\0");
    let size = (padded.len() - 8) as u32;
    padded[4..8].copy_from_slice(&size.to_le_bytes());
    let source = Source::new(&padded);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    let mut frames = 0;
    while let Some(samples) = decoder.next_chunk().unwrap() {
        frames += samples.len() / decoder.channels;
    }
    assert_eq!(frames, 10001);
    assert_eq!(fs::read(source.path()).unwrap(), padded);
    padded.pop();
    let size = (padded.len() - 8) as u32;
    padded[4..8].copy_from_slice(&size.to_le_bytes());
    let source = Source::new(&padded);
    assert!(PcmStreamDecoder::open(source.path()).is_err());
    assert_eq!(fs::read(source.path()).unwrap(), padded);

    // A complete outer form and word pad do not make partial PCM frames valid.
    let wave = crate::test_support::Wave::new(&[0.25; 64], 2);
    let mut partial = fs::read(&wave.0).unwrap();
    partial[40..44].copy_from_slice(&255_u32.to_le_bytes());
    *partial.last_mut().unwrap() = 0; // RIFF padding, outside the 255-byte payload.
    let source = Source::new(&partial);
    assert!(PcmStreamDecoder::open(source.path()).is_err());
    assert_eq!(fs::read(source.path()).unwrap(), partial);
}
#[test]
fn wave_pcm_speaker_masks_are_not_repaired_or_invented_from_channel_count() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity/float32.wav");
    let original = fs::read(path).unwrap();
    let fmt = original.windows(4).position(|b| b == b"fmt ").unwrap() + 8;
    assert_eq!(&original[fmt..fmt + 2], &[0xfe, 0xff]);
    for mask in [0u32, 7, 0x7f, 0x8000001f] {
        let mut bytes = original.clone();
        bytes[fmt + 20..fmt + 24].copy_from_slice(&mask.to_le_bytes());
        let source = Source::new(&bytes);
        assert!(PcmStreamDecoder::open(source.path()).is_err(), "{mask:x}");
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
    for tag in [1_u16, 3] {
        let mut bytes = original.clone();
        bytes[fmt..fmt + 2].copy_from_slice(&tag.to_le_bytes());
        let source = Source::new(&bytes);
        assert!(PcmStreamDecoder::open(source.path()).is_err());
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
    let mut bytes = original;
    bytes[fmt + 20..fmt + 24].copy_from_slice(&0x60f_u32.to_le_bytes());
    let source = Source::new(&bytes);
    let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
    assert_eq!(decoder.channel_mask, Some(0x60f));
    let mut samples = 0;
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        samples += chunk.len();
    }
    assert_eq!(samples, 10001 * 6);
    assert_eq!(fs::read(source.path()).unwrap(), bytes);
}

#[test]
fn aifc_float_identity_and_declared_precision_cannot_select_different_widths() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for (name, precision) in [("float32.aifc", 64_u16), ("float64.aifc", 32_u16)] {
        let mut bytes = fs::read(root.join(name)).unwrap();
        let comm = bytes.windows(4).position(|b| b == b"COMM").unwrap() + 8;
        bytes[comm + 6..comm + 8].copy_from_slice(&precision.to_be_bytes());
        let source = Source::new(&bytes);
        assert!(PcmStreamDecoder::open(source.path()).is_err(), "{name}");
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn matroska_raw_pcm_parameters_keep_the_encoded_numeric_representation() {
    use symphonia::core::sample::SampleFormat;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for (name, expected) in [
        ("stereo-pcm8.mka", SampleFormat::U8),
        ("stereo-float32.mka", SampleFormat::F32),
        ("stereo-float64.mka", SampleFormat::F64),
    ] {
        let path = root.join(name);
        let probed = probe_file(
            File::open(&path).unwrap(),
            &Hint::new(),
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            probed
                .params
                .sample_format
                .as_ref()
                .map(std::mem::discriminant),
            Some(std::mem::discriminant(&expected)),
            "{name}"
        );
        let reference = fs::read(root.join(format!("{name}.f32"))).unwrap();
        let mut decoder = PcmStreamDecoder::open(&path).unwrap();
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
            assert!((a - f32::from_le_bytes(*b)).abs() < 0.00000012, "{name}");
        }
    }
}
#[test]
fn ambisonic_wave_coefficients_cannot_be_published_as_named_speaker_pcm() {
    let original = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity/float32.wav"),
    )
    .unwrap();
    let fmt = original.windows(4).position(|b| b == b"fmt ").unwrap() + 8;
    let data = original.windows(4).position(|b| b == b"data").unwrap() + 8;
    let mut bytes = original[..data].to_vec();
    bytes[fmt + 2..fmt + 4].copy_from_slice(&4_u16.to_le_bytes());
    bytes[fmt + 8..fmt + 12].copy_from_slice(&(48000_u32 * 16).to_le_bytes());
    bytes[fmt + 12..fmt + 14].copy_from_slice(&16_u16.to_le_bytes());
    bytes[fmt + 20..fmt + 24].fill(0);
    bytes[fmt + 24..fmt + 40].copy_from_slice(&[
        3, 0, 0, 0, 0x21, 7, 0xd3, 0x11, 0x86, 0x44, 0xc8, 0xc1, 0xca, 0, 0, 0,
    ]);
    for frame in original[data..].as_chunks::<24>().0 {
        bytes.extend(&frame[..16]);
    }
    let size = (bytes.len() - data) as u32;
    bytes[data - 4..data].copy_from_slice(&size.to_le_bytes());
    let size = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    for subtype in [1_u32, 3] {
        bytes[fmt + 24..fmt + 28].copy_from_slice(&subtype.to_le_bytes());
        let source = Source::new(&bytes);
        assert!(PcmStreamDecoder::open(source.path()).is_err());
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn prefixed_aiff_keeps_its_explicit_speaker_positions() {
    let original = include_bytes!("../tests/fixtures/format-parity/pcm16.aiff");
    let position = original.windows(4).position(|b| b == b"CHAN").unwrap();
    let mut audio = original.to_vec();
    audio[position + 8..position + 12].copy_from_slice(&0x10000u32.to_be_bytes());
    audio[position + 12..position + 16].copy_from_slice(&0x60fu32.to_be_bytes());
    for prefix in fixtures::CONTAINER_PREFIXES {
        let mut bytes = prefix.to_vec();
        bytes.extend(&audio);
        let source = Source::new(&bytes);
        let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
        assert_eq!(decoder.channel_mask, Some(0x60f));
        let reference = include_bytes!("../tests/fixtures/format-parity/pcm16.aiff.f32");
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
            assert_eq!(*a, f32::from_le_bytes(*b));
        }
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn prefixed_matroska_aac_keeps_its_declared_playable_window() {
    let original = include_bytes!("../tests/fixtures/format-parity/surround-aac.mka");
    let reference = include_bytes!("../tests/fixtures/format-parity/surround-aac.mka.f32");
    for prefix in fixtures::CONTAINER_PREFIXES {
        let mut bytes = prefix.to_vec();
        bytes.extend(original);
        let source = Source::new(&bytes);
        let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
            assert!((a - f32::from_le_bytes(*b)).abs() < 0.000002);
        }
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn prefixed_wave_keeps_pcm_and_requires_explicit_speaker_positions() {
    let original = include_bytes!("../tests/fixtures/format-parity/float32.wav");
    let reference = include_bytes!("../tests/fixtures/format-parity/float32.wav.f32");
    let fmt = original.windows(4).position(|b| b == b"fmt ").unwrap() + 8;
    for prefix in fixtures::CONTAINER_PREFIXES {
        let mut audio = original.to_vec();
        audio[fmt + 20..fmt + 24].copy_from_slice(&0x60fu32.to_le_bytes());
        let mut bytes = prefix.to_vec();
        bytes.extend(&audio);
        let source = Source::new(&bytes);
        let mut decoder = PcmStreamDecoder::open(source.path()).unwrap();
        assert_eq!(decoder.channel_mask, Some(0x60f));
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
            assert_eq!(*a, f32::from_le_bytes(*b));
        }
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
        bytes[prefix.len() + fmt + 20..prefix.len() + fmt + 24].fill(0);
        let source = Source::new(&bytes);
        assert!(PcmStreamDecoder::open(source.path()).is_err());
        assert_eq!(fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn ordinary_shared_playback_rejects_a_wrong_embedded_flac_md5() {
    let mut bytes = include_bytes!("../tests/fixtures/format-parity/stereo32.flac").to_vec();
    assert_eq!(&bytes[..4], b"fLaC");
    bytes[26] ^= 1;
    let source = Wave::new(&[0., 0.], 2);
    std::fs::write(&source.0, bytes).unwrap();
    let mut decoder = PcmStreamDecoder::open_for_playback(&source.0).unwrap();
    let mut failed = false;
    loop {
        match decoder.next_chunk() {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => {
                failed = true;
                break;
            }
        }
    }
    assert!(
        failed,
        "a source MD5 mismatch cannot become natural completion"
    );
}

#[test]
fn wavpack_digest_uses_original_integer_bytes_at_all_qualified_precisions() {
    use crate::integrity::Verdict;
    for (name, expected) in [
        ("md5-pcm16.wv", "beaf0a2d01f47654d7011aee232d62f7"),
        ("md5-pcm24.wv", "4546c8d4796affe020a2e58c41822415"),
        ("md5-pcm32.wv", "d10b3797ac61ad804b947b34eb4b673d"),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/native-extra")
            .join(name);
        let mut decoder = PcmStreamDecoder::open_for_playback(&path).unwrap();
        assert_eq!(decoder.integrity().decoded_digest.verdict, Verdict::Pending);
        while decoder.next_chunk().unwrap().is_some() {}
        let report = decoder.integrity();
        assert_eq!(report.decoded_frames, 64);
        assert!(report.completed);
        assert_eq!(report.decoded_digest.verdict, Verdict::Verified);
        assert_eq!(report.decoded_digest.actual.as_deref(), Some(expected));
        assert_eq!(report.decoded_digest.actual, report.decoded_digest.expected);
    }
}

#[test]
fn a_bad_wavpack_reference_is_not_natural_completion_and_keeps_crc_separate() {
    use crate::integrity::Verdict;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-extra/md5-mismatch.wv");
    let mut decoder = PcmStreamDecoder::open_for_playback(&path).unwrap();
    let error = loop {
        match decoder.next_chunk() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("MD5 failure was ignored"),
            Err(error) => break error,
        }
    };
    assert!(error.to_string().contains("MD5"));
    let report = decoder.integrity();
    assert_eq!(report.decoded_digest.verdict, Verdict::Failed);
    assert_eq!(report.container_checksum, Verdict::Verified);
    assert_eq!(report.structure, Verdict::Verified);
}

#[test]
fn interrupted_and_unqualified_sources_never_certify_original_pcm_md5() {
    use crate::integrity::Verdict;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-extra");
    let mut reader = PcmStreamDecoder::open_for_playback(&base.join("md5-pcm24.wv")).unwrap();
    reader.next_chunk().unwrap().unwrap();
    assert_eq!(reader.integrity().decoded_digest.verdict, Verdict::Pending);
    assert!(
        reader
            .next_chunk_admitted(|| Err(DecodeError("cancelled".into())))
            .is_err()
    );
    assert_eq!(reader.integrity().decoded_digest.verdict, Verdict::Partial);
    for file in ["float32.wv", "hybrid-lossy.wv"] {
        let mut reader = PcmStreamDecoder::open_for_playback(&base.join(file)).unwrap();
        while reader.next_chunk().unwrap().is_some() {}
        assert_eq!(
            reader.integrity().decoded_digest.verdict,
            Verdict::Unsupported
        );
    }
}

#[test]
fn a_flac_without_an_embedded_md5_remains_readable_but_unverified() {
    let mut bytes = include_bytes!("../tests/fixtures/format-parity/stereo32.flac").to_vec();
    bytes[26..42].fill(0);
    let source = Wave::new(&[0., 0.], 2);
    std::fs::write(&source.0, bytes).unwrap();
    let mut decoder = PcmStreamDecoder::open_for_playback(&source.0).unwrap();
    while decoder.next_chunk().unwrap().is_some() {}
    let report = decoder.integrity();
    assert!(report.completed);
    assert_eq!(
        report.decoded_digest.verdict,
        crate::integrity::Verdict::MissingReference
    );
    assert_eq!(
        report.container_checksum,
        crate::integrity::Verdict::Verified
    );
}
