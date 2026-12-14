use super::*;
use crate::playback::temporary_source::TemporarySource;
#[path = "network_test_support.rs"]
mod fixtures;

#[test]
fn network_floating_containers_retain_the_decoded_precision() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in [
        root.join("../aede-audio/tests/fixtures/format-parity/float32.aifc"),
        root.join("../aede-audio/tests/fixtures/format-parity/float64.aifc"),
        root.join("../aede-audio/tests/fixtures/format-parity/surround-float.ape"),
        root.join("../aede-audio/tests/fixtures/format-parity/stereo-float32.mka"),
        root.join("../aede-audio/tests/fixtures/format-parity/stereo-float64.mka"),
        root.join("tests/fixtures/float32.wv"),
    ] {
        let output = render(
            &path,
            &expected(&path),
            PlaybackProfile::neutral(),
            MAX_RENDITION_BYTES,
            || Ok(()),
        )
        .unwrap();
        assert!(output.floating_point, "{} was quantized", path.display());
        assert_eq!(output.bit_depth, 64);
        let mut source = FileDecoder::open(&path).unwrap();
        let mut decoded = FileDecoder::open(output.path()).unwrap();
        assert_eq!(source.sample_rate(), decoded.sample_rate());
        if source.channels() > 1 {
            assert_eq!(source.channel_layout(), decoded.channel_layout());
        } else {
            assert_eq!(decoded.channel_layout(), ChannelLayout::STEREO);
        }
        let read = |decoder: &mut FileDecoder| {
            let channels = usize::from(decoder.channels());
            let mut all = Vec::new();
            let mut buffer = vec![0.; channels * 4096];
            loop {
                let frames = decoder.read_frames(&mut buffer).unwrap();
                if frames == 0 {
                    break;
                }
                all.extend_from_slice(&buffer[..frames * channels]);
            }
            all
        };
        let wanted = read(&mut source);
        let wanted = if source.channels() == 1 {
            wanted.into_iter().flat_map(|v| [v, v]).collect()
        } else {
            wanted
        };
        assert_eq!(wanted, read(&mut decoded), "{}", path.display());
    }
}

#[test]
fn network_wide_pcm32_retains_each_channel_at_native_and_requested_clocks() {
    for mask in [0x3fu32, 0x63f] {
        let channels = mask.count_ones() as usize;
        for (source_rate, requested) in [
            (44_100, None),
            (96_000, None),
            (192_000, None),
            (96_000, Some(44_100)),
            (44_100, Some(96_000)),
        ] {
            let words: Vec<i32> = (0..2048)
                .flat_map(|_| (1..=channels).map(|c| c as i32 * 33554432 + 1))
                .collect();
            let data: Vec<_> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
            let input = fixtures::wav(source_rate, 32, 1, mask, &data);
            let mut profile = PlaybackProfile::neutral();
            profile.render.output_rate = requested;
            let output = render(
                input.path(),
                &expected(input.path()),
                profile,
                MAX_RENDITION_BYTES,
                || Ok(()),
            )
            .unwrap();
            let rate = requested.unwrap_or(source_rate);
            assert_eq!(output.sample_rate, rate);
            assert_eq!(output.channels as usize, channels);
            assert_eq!(output.bit_depth, 32);
            assert_eq!(
                output.frames,
                (2048u64 * u64::from(rate)).div_ceil(u64::from(source_rate))
            );
            let mut decoder = FileDecoder::open(output.path()).unwrap();
            assert_eq!(decoder.channel_layout(), ChannelLayout::Mask(mask));
            let mut samples = vec![0.; 4096 * channels];
            let mut decoded = Vec::new();
            loop {
                let n = decoder.read_frames(&mut samples).unwrap();
                if n == 0 {
                    break;
                }
                decoded.extend_from_slice(&samples[..n * channels]);
            }
            assert_eq!(decoded.len() as u64, output.frames * channels as u64);
            if requested.is_none() {
                assert_eq!(
                    decoded,
                    words
                        .iter()
                        .map(|v| f64::from(*v) / 2147483648.)
                        .collect::<Vec<_>>()
                );
            } else {
                let mut checked = 0;
                for frame in decoded.chunks_exact(channels) {
                    if frame[0].abs() < 1e-6 {
                        continue;
                    }
                    checked += 1;
                    for (c, sample) in frame.iter().enumerate() {
                        let ratio = f64::from(words[c]) / f64::from(words[0]);
                        assert!((*sample - frame[0] * ratio).abs() < 2e-8);
                    }
                }
                assert!(checked > 100);
            }
        }
    }
}

#[test]
fn network_never_relabels_lfe_or_rear_pairs_as_front_mono_stereo() {
    for mask in [0x8u32, 0xc, 0x30] {
        let data = vec![0u8; mask.count_ones() as usize * 3 * 32];
        let input = fixtures::wav(48_000, 24, 1, mask, &data);
        assert!(
            render(
                input.path(),
                &expected(input.path()),
                PlaybackProfile::neutral(),
                MAX_RENDITION_BYTES,
                || Ok(())
            )
            .is_err(),
            "speaker mask {mask:#x} was silently relabelled"
        );
    }
}

#[test]
fn network_integer32_and_float64_never_silently_lose_source_low_bits() {
    for (bits, subtype, data, wanted) in [
        (
            32,
            3,
            [2f32.powi(-80), -2f32.powi(-90), 0.125f32, -0.25f32]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            vec![
                f64::from(2f32.powi(-80)),
                -f64::from(2f32.powi(-90)),
                0.125,
                -0.25,
            ],
        ),
        (
            32,
            1,
            [0x10000001i32, -0x10000003, 16777217, -16777219]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
            vec![
                0x10000001i32 as f64 / 2147483648.,
                -0x10000003i32 as f64 / 2147483648.,
                16777217. / 2147483648.,
                -16777219. / 2147483648.,
            ],
        ),
        (
            64,
            3,
            [
                0.125 + 2f64.powi(-40),
                -0.125 - 2f64.powi(-41),
                0.25 + 2f64.powi(-45),
                -0.25 - 2f64.powi(-46),
            ]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect(),
            vec![
                0.125 + 2f64.powi(-40),
                -0.125 - 2f64.powi(-41),
                0.25 + 2f64.powi(-45),
                -0.25 - 2f64.powi(-46),
            ],
        ),
    ] {
        let input = fixtures::wav(96_000, bits, subtype, 3, &data);
        let output = render(
            input.path(),
            &expected(input.path()),
            PlaybackProfile::neutral(),
            MAX_RENDITION_BYTES,
            || Ok(()),
        )
        .unwrap();
        let mut decoder = FileDecoder::open(output.path()).unwrap();
        let mut samples = vec![0.; wanted.len()];
        assert_eq!(decoder.sample_rate(), 96_000);
        assert_eq!(decoder.read_frames(&mut samples).unwrap(), 2);
        assert_eq!(
            samples, wanted,
            "source depth {bits} narrowed before transport"
        );
    }
}

#[test]
fn odd_multichannel_pcm24_has_riff_padding_outside_its_programme_frames() {
    let data: Vec<u8> = (1..=99i32)
        .flat_map(|v| v.to_le_bytes()[..3].to_vec())
        .collect();
    let input = fixtures::wav(48_000, 24, 1, 7, &data);
    let output = render(
        input.path(),
        &expected(input.path()),
        PlaybackProfile::neutral(),
        MAX_RENDITION_BYTES,
        || Ok(()),
    )
    .unwrap();
    let bytes = std::fs::read(output.path()).unwrap();
    assert_eq!(output.frames, 33);
    assert_eq!(
        bytes.len() % 2,
        0,
        "RIFF omitted the final chunk alignment byte"
    );
    assert_eq!(u32::from_le_bytes(bytes[64..68].try_into().unwrap()), 297);
    assert_eq!(&bytes[68..365], data.as_slice());
    assert_eq!(bytes[365], 0);
    assert_eq!(output.len(), bytes.len() as u64);
    assert_eq!(
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8,
        bytes.len()
    );
}

#[test]
fn network_multichannel_wav_retains_six_speakers_native_clock_and_shared_gain() {
    let mut wav = b"RIFF".to_vec();
    let words: Vec<i32> = (1..=192).map(|n| n * 4096).collect();
    let data: Vec<u8> = words
        .iter()
        .flat_map(|v| v.to_le_bytes()[..3].to_vec())
        .collect();
    wav.extend_from_slice(&(60 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&40u32.to_le_bytes());
    wav.extend_from_slice(&0xfffeu16.to_le_bytes());
    wav.extend_from_slice(&6u16.to_le_bytes());
    wav.extend_from_slice(&96000u32.to_le_bytes());
    wav.extend_from_slice(&(96000u32 * 18).to_le_bytes());
    wav.extend_from_slice(&18u16.to_le_bytes());
    wav.extend_from_slice(&24u16.to_le_bytes());
    wav.extend_from_slice(&22u16.to_le_bytes());
    wav.extend_from_slice(&24u16.to_le_bytes());
    wav.extend_from_slice(&0x3fu32.to_le_bytes());
    wav.extend_from_slice(&[
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend(data);
    let source = TemporarySource::wav(&wav);
    let mut profile = PlaybackProfile::neutral();
    profile.preamp = -6.;
    let output = render(
        source.path(),
        &expected(source.path()),
        profile,
        MAX_RENDITION_BYTES,
        || Ok(()),
    )
    .unwrap();
    assert_eq!(output.channels, 6);
    assert_eq!(output.sample_rate, 96000);
    assert_eq!(output.frames, 32);
    let bytes = std::fs::read(output.path()).unwrap();
    assert_eq!(bytes.len() as u64, output.len());
    assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 0x3f);
    let mut decoder = FileDecoder::open(output.path()).unwrap();
    assert_eq!(decoder.channel_layout(), ChannelLayout::Mask(0x3f));
    let mut samples = vec![0.; 192];
    assert_eq!(decoder.read_frames(&mut samples).unwrap(), 32);
    for (sample, word) in samples.iter().zip(words) {
        assert!((*sample - word as f64 / 8388608. * 10f64.powf(-6. / 20.)).abs() < 2e-7);
    }
}

fn source(rate: u32) -> TemporarySource {
    let samples: Vec<_> = (0..4096)
        .map(|i| if i % 2 == 0 { 8192i16 } else { -4096 })
        .collect();
    let data: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    TemporarySource::wav(&wav)
}
fn expected(path: &Path) -> PlaybackSource {
    PlaybackSource::from_metadata(&std::fs::metadata(path).unwrap()).unwrap()
}

#[test]
fn network_pcm_applies_shared_gain_preserves_clock_and_cleans_private_rendition() {
    for rate in [44_100, 96_000, 192_000] {
        let input = source(rate);
        let original = std::fs::read(input.path()).unwrap();
        let mut profile = PlaybackProfile::neutral();
        profile.preamp = -6.;
        let output = render(
            input.path(),
            &expected(input.path()),
            profile,
            MAX_RENDITION_BYTES,
            || Ok(()),
        )
        .unwrap();
        let path = output.path().to_owned();
        assert_eq!(output.sample_rate, rate);
        assert_eq!(output.frames, 2048);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len() as u64, output.len());
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 24);
        let mut decoder = FileDecoder::open(&path).unwrap();
        let mut samples = vec![0.; 4096];
        let count = decoder.read_frames(&mut samples).unwrap();
        assert!(count > 1000);
        let gain = 10f64.powf(-6. / 20.);
        assert!((samples[2000] - 0.25 * gain).abs() < 2e-7);
        assert!((samples[2001] + 0.125 * gain).abs() < 2e-7);
        assert_eq!(std::fs::read(input.path()).unwrap(), original);
        drop(decoder);
        drop(output);
        assert!(!path.exists());
    }
}

#[test]
fn network_render_refuses_changed_sources_cancellation_and_byte_overruns() {
    let input = source(44_100);
    let expected = expected(input.path());
    let profile = PlaybackProfile::neutral();
    assert!(
        render(input.path(), &expected, profile.clone(), 44, || Ok(()))
            .err()
            .unwrap()
            .contains("budget")
    );
    assert!(
        render(
            input.path(),
            &expected,
            profile.clone(),
            MAX_RENDITION_BYTES,
            || Err("cancelled".into())
        )
        .err()
        .unwrap()
        .contains("cancelled")
    );
    let mut wrong = expected;
    wrong.size += 1;
    assert!(
        render(
            input.path(),
            &wrong,
            profile,
            MAX_RENDITION_BYTES,
            || Ok(())
        )
        .err()
        .unwrap()
        .contains("changed")
    );
}

#[test]
fn network_wav_includes_the_shared_convolution_tail_without_resetting_the_filter() {
    let input = source(44100);
    let mut profile = PlaybackProfile::neutral();
    profile.effects.impulse = Some(std::sync::Arc::new(
        aede_dsp::effects::Impulse::new(44100, 1, &[0.5, 0.25]).unwrap(),
    ));
    let output = render(
        input.path(),
        &expected(input.path()),
        profile,
        MAX_RENDITION_BYTES,
        || Ok(()),
    )
    .unwrap();
    assert_eq!(output.frames, 2049);
    let bytes = std::fs::read(output.path()).unwrap();
    let sample = |frame: usize, channel: usize| {
        let at = 44 + frame * 6 + channel * 3;
        i32::from_le_bytes([0, bytes[at], bytes[at + 1], bytes[at + 2]]) >> 8
    };
    // FFT rounding may move a filtered sample by one PCM24 quantization step.
    for (frame, channel, expected) in [
        (0, 0, 1_048_576),
        (100, 0, 1_572_864),
        (2048, 0, 524_288),
        (2048, 1, -262_144),
    ] {
        let actual = sample(frame, channel);
        assert!(
            actual.abs_diff(expected) <= 1,
            "frame {frame}, channel {channel}: got {actual}, expected {expected} ± 1"
        );
    }
}

#[test]
fn network_observation_records_executed_format_and_gain_not_requested_defaults() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/format-parity/pcm32.wav");
    let mut profile = PlaybackProfile::neutral();
    profile.preamp = -6.;
    let output = render(
        &path,
        &expected(&path),
        profile,
        MAX_RENDITION_BYTES,
        || Ok(()),
    )
    .unwrap();
    let observed = &output.observation;
    assert_eq!(observed["scope"], "prepared_pcm");
    assert_eq!(observed["precision"], 64);
    assert_eq!(observed["input"]["rate"], 48_000);
    assert_eq!(observed["output"]["rate"], output.sample_rate);
    assert_eq!(observed["output"]["channels"], 6);
    assert_eq!(observed["output"]["mask"], 0x3f);
    assert_eq!(observed["output"]["bits"], 32);
    assert_eq!(observed["effects"], serde_json::json!(["gain"]));
    assert_eq!(observed["renderedFrames"], output.frames);
    assert_eq!(observed["diagnostics"]["sample_rate"], output.sample_rate);
    assert_eq!(observed["consumedFrames"], serde_json::Value::Null);
    assert!(!observed.to_string().contains("pcm32.wav"));
}

#[test]
fn network_dsd_pcm_retains_decoded_words_without_reporting_one_bit_pcm() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures");
    for name in ["tone.dsf", "dst/surround6-64.dff"] {
        let path = root.join(name);
        let original = std::fs::read(&path).unwrap();
        let output = render(
            &path,
            &expected(&path),
            PlaybackProfile::neutral(),
            MAX_RENDITION_BYTES,
            || Ok(()),
        )
        .unwrap();
        assert!(
            output.floating_point,
            "derived DSD PCM was narrowed: {name}"
        );
        assert_eq!(output.bit_depth, 64);
        assert_eq!(output.observation["input"]["bits"], serde_json::Value::Null);
        assert_eq!(output.observation["source"]["codec"], "dsd");
        assert_eq!(output.observation["source"]["bits"], 1);
        let mut source = FileDecoder::open(&path).unwrap();
        let mut decoded = FileDecoder::open(output.path()).unwrap();
        assert_eq!(decoded.sample_rate(), source.sample_rate());
        assert_eq!(
            decoded.channel_layout(),
            if source.channels() == 1 {
                ChannelLayout::STEREO
            } else {
                source.channel_layout()
            }
        );
        assert_eq!(output.observation["output"]["bits"], 53);
        loop {
            let mut input = vec![0.; 4096 * usize::from(source.channels())];
            let mut rendered = vec![0.; 4096 * usize::from(decoded.channels())];
            let frames = source.read_frames(&mut input).unwrap();
            if frames == 0 {
                assert_eq!(decoded.read_frames(&mut rendered).unwrap(), 0);
                break;
            }
            rendered.truncate(frames * usize::from(decoded.channels()));
            let mut received = 0;
            while received < frames {
                let offset = received * usize::from(decoded.channels());
                let count = decoded.read_frames(&mut rendered[offset..]).unwrap();
                assert!(count > 0);
                received += count;
            }
            let samples = frames * usize::from(source.channels());
            let wanted = if source.channels() == 1 {
                input[..samples]
                    .iter()
                    .flat_map(|v| [*v, *v])
                    .collect::<Vec<_>>()
            } else {
                input[..samples].to_vec()
            };
            assert_eq!(wanted, rendered, "{name}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}

#[test]
fn empty_network_source_cannot_establish_a_prepared_dsp_stream() {
    let source = fixtures::wav(48000, 16, 1, 3, &[]);
    for limited in [false, true] {
        let mut profile = PlaybackProfile::neutral();
        if limited {
            profile.effects.ceiling_db = Some(-1.);
        }
        let result = render(
            source.path(),
            &expected(source.path()),
            profile,
            MAX_RENDITION_BYTES,
            || Ok(()),
        );
        assert!(
            result.is_err(),
            "a header-only WAV was admitted as rendered audio"
        );
    }
    let silent = fixtures::wav(48000, 16, 1, 3, &[0; 4]);
    let rendered = render(
        silent.path(),
        &expected(silent.path()),
        PlaybackProfile::neutral(),
        MAX_RENDITION_BYTES,
        || Ok(()),
    )
    .unwrap();
    assert_eq!(
        rendered.frames, 1,
        "actual silent programme must remain valid"
    );
    assert_eq!(rendered.sample_rate, 48000);
    assert_eq!(rendered.channels, 2);
}
