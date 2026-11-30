use super::*;

#[test]
fn a_large_cumulative_clock_does_not_truncate_the_next_final_frame() {
    let mut converter = RateConverter::new(PcmFormat::new(384000, 1).unwrap(), 192000).unwrap();
    // A long zero history has zero filter state. Align its synthetic prefix
    // to the FFT quantum, retaining the actual startup trim in its emitted clock.
    let prefix = (u64::MAX / 192000 / 1024 + 1) * 1024;
    let delay = converter.skip_frames;
    converter.input_frames = prefix;
    converter.emitted_frames = prefix / 2 - delay as u64;
    converter.skip_frames = 0;
    let output = converter.push(&[0., 0.], true).unwrap();
    assert_eq!(output, vec![0.; delay + 1]);
    assert_eq!(converter.input_frames, prefix + 2);
    assert_eq!(converter.emitted_frames, prefix / 2 + 1);
}

#[test]
fn unrepresentable_cumulative_clocks_are_refused_before_buffers_or_counts_change() {
    for (input, output, frames, source) in [
        (48000, 44100, u64::MAX, vec![0.25]),
        (48000, 96000, u64::MAX / 2 + 1, vec![]),
    ] {
        let mut converter = RateConverter::new(PcmFormat::new(input, 1).unwrap(), output).unwrap();
        converter.input_frames = frames;
        converter.output = vec![0.75];
        converter.pending = vec![0.125];
        assert!(matches!(
            converter.push(&source, false),
            Err(RateError::FrameCountOverflow)
        ));
        assert_eq!(converter.input_frames, frames);
        assert_eq!(converter.emitted_frames, 0);
        assert_eq!(converter.output, [0.75]);
        assert_eq!(converter.pending, [0.125]);
        assert!(!converter.finished);
    }
    // An impossible backend/emission clock is an internal processing failure,
    // unlike rejected input: retire it instead of allowing a wrapped retry.
    let mut converter = RateConverter::new(PcmFormat::new(48000, 1).unwrap(), 44100).unwrap();
    converter.emitted_frames = u64::MAX;
    converter.skip_frames = 0;
    assert!(matches!(
        converter.push(&vec![0.; 4096], false),
        Err(RateError::FrameCountOverflow)
    ));
    assert!(converter.finished);
    assert!(converter.output.is_empty());
    assert!(matches!(
        converter.push(&[], false),
        Err(RateError::Finished)
    ));
}

#[test]
fn multichannel_conversion_matches_independent_speakers_and_keeps_exact_frame_counts() {
    fn convert(
        rate: u32,
        target: u32,
        channels: u16,
        samples: &[f64],
        block: usize,
        quality: crate::ResamplingQuality,
    ) -> Vec<f64> {
        let mut converter =
            RateConverter::with_quality(PcmFormat::new(rate, channels).unwrap(), target, quality)
                .unwrap();
        let mut output = Vec::new();
        if block == usize::MAX {
            output.extend_from_slice(converter.push(samples, true).unwrap());
        } else {
            for samples in samples.chunks(block * usize::from(channels)) {
                assert!(converter.push(&[], false).unwrap().is_empty());
                output.extend_from_slice(converter.push(samples, false).unwrap());
            }
            output.extend_from_slice(converter.push(&[], true).unwrap());
        }
        let source_frames = samples.len() / usize::from(channels);
        assert_eq!(
            output.len() / usize::from(channels),
            (source_frames as u128 * u128::from(target)).div_ceil(u128::from(rate)) as usize
        );
        assert_eq!(converter.input_frames, source_frames as u64);
        assert!(matches!(
            converter.push(&[], true),
            Err(RateError::Finished)
        ));
        output
    }
    for (rate, target) in [
        (44100, 48000),
        (48000, 44100),
        (192000, 48000),
        (384000, 192000),
        (44101, 48000),
    ] {
        for channels in [2, 6, 8] {
            let source: Vec<_> = (0..4099)
                .flat_map(|frame| {
                    (0..channels).map(move |channel| {
                        0.1 * (f64::from(channel) + 1.)
                            * (frame as f64 * (0.003 + f64::from(channel) * 0.011)).sin()
                    })
                })
                .collect();
            for quality in [
                crate::ResamplingQuality::Standard,
                crate::ResamplingQuality::High,
            ] {
                let expected = convert(rate, target, channels, &source, usize::MAX, quality);
                assert_eq!(
                    convert(rate, target, channels, &source, 197, quality),
                    expected
                );
                for channel in 0..usize::from(channels) {
                    let mono: Vec<_> = source
                        .chunks_exact(usize::from(channels))
                        .map(|f| f[channel])
                        .collect();
                    let reference = convert(rate, target, 1, &mono, 127, quality);
                    for (frame, sample) in
                        expected.chunks_exact(usize::from(channels)).zip(reference)
                    {
                        // Rubato combines cubic sinc coefficients before the
                        // dot product for multiple channels; mono interpolates
                        // the dot products. Allow only f64 rounding between
                        // these algebraically equivalent evaluation orders.
                        assert!(
                            (frame[channel] - sample).abs() <= 128. * f64::EPSILON,
                            "{rate}/{target}/{channels}/{channel}: {} vs {sample}",
                            frame[channel]
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn conversion_retains_signal_differences_below_float32_precision() {
    for rate in [44100, 44101] {
        let convert = |sample| {
            let mut converter =
                RateConverter::new(PcmFormat::new(rate, 1).unwrap(), 48000).unwrap();
            converter.push(&vec![sample; 4099], true).unwrap().to_vec()
        };
        let delta = 2_f64.powi(-40);
        let base = convert(0.5);
        let precise = convert(0.5 + delta);
        for (base, precise) in base[1500..2500].iter().zip(&precise[1500..2500]) {
            assert!(((precise - base) / delta - 1.).abs() < 0.01);
        }
    }
}

#[test]
fn converted_stream_has_exact_frame_count_and_no_silent_boundary() {
    let input = PcmFormat::new(44_100, 2).expect("stereo");
    let mut converter = RateConverter::new(input, 48_000).expect("converter");
    let pcm = vec![0.25; 44_100 * 2];
    let mut output = Vec::new();
    for chunk in pcm.chunks(733 * 2) {
        output.extend_from_slice(converter.push(chunk, false).expect("chunk"));
    }
    output.extend_from_slice(converter.push(&[], true).expect("tail"));
    assert_eq!(output.len(), 48_000 * 2);
    assert!(
        output[8_000..80_000]
            .iter()
            .all(|sample| (*sample - 0.25).abs() < 0.001)
    );
}

#[test]
fn conversion_does_not_depend_on_source_block_boundaries() {
    let format = PcmFormat::new(48_000, 1).expect("mono");
    let pcm = (0..10_007)
        .map(|index| (index as f64 * 0.003).sin() * 0.6)
        .collect::<Vec<_>>();
    let mut one = RateConverter::new(format, 44_100).expect("converter");
    let mut split = RateConverter::new(format, 44_100).expect("converter");
    let all = one.push(&pcm, true).expect("all").to_vec();
    let mut blocks = Vec::new();
    for chunk in pcm.chunks(197) {
        blocks.extend_from_slice(split.push(chunk, false).expect("chunk"));
    }
    blocks.extend_from_slice(split.push(&[], true).expect("tail"));
    assert_eq!(all, blocks);
    assert_eq!(all.len(), 9_194);
}

#[test]
fn invalid_pcm_does_not_consume_converter_state() {
    let format = PcmFormat::new(44_100, 2).expect("stereo");
    let mut converter = RateConverter::new(format, 48_000).expect("converter");
    assert!(matches!(
        converter.push(&[0.1], false),
        Err(RateError::IncompleteFrame)
    ));
    assert!(matches!(
        converter.push(&[f64::NAN, 0.0], false),
        Err(RateError::NonFiniteSample)
    ));
    assert!(converter.push(&[0.1, 0.2], true).is_ok());
    assert!(matches!(
        converter.push(&[], true),
        Err(RateError::Finished)
    ));
}

#[test]
fn finite_extremes_are_refused_before_conversion_and_normal_pcm_still_works() {
    for input_rate in [44_100, 44_101] {
        let format = PcmFormat::new(input_rate, 1).expect("mono");
        let mut converter = RateConverter::new(format, 48_000).expect("converter");
        let samples = [1.25; 4_096];
        let mut fresh = RateConverter::new(format, 48_000).expect("fresh converter");
        converter.push(&samples[..777], false).expect("prefix");
        fresh
            .push(&samples[..777], false)
            .expect("reference prefix");
        assert!(matches!(
            converter.push(&vec![f64::MAX; 4_096], true),
            Err(RateError::SampleOverflow)
        ));
        let converted = converter
            .push(&samples[777..], true)
            .expect("normal signal");
        assert_eq!(
            converted,
            fresh.push(&samples[777..], true).expect("reference signal")
        );
        assert!(converted.iter().any(|sample| *sample > 1.0));
    }
}

#[test]
fn downsampling_preserves_passband_and_rejects_aliasing() {
    fn converted_sine(frequency: f64) -> Vec<f64> {
        let format = PcmFormat::new(48_000, 1).expect("mono");
        let mut converter = RateConverter::new(format, 16_000).expect("converter");
        let input = (0..48_000)
            .map(|frame| {
                (2.0 * std::f64::consts::PI * frequency * frame as f64 / 48_000.0).sin() * 0.5
            })
            .collect::<Vec<_>>();
        converter.push(&input, true).expect("conversion").to_vec()
    }
    fn rms(samples: &[f64]) -> f64 {
        let energy = samples.iter().map(|sample| (*sample).powi(2)).sum::<f64>();
        (energy / samples.len() as f64).sqrt()
    }
    let passband = converted_sine(1_000.0);
    let rejected = converted_sine(12_000.0);
    assert!(rms(&passband[2_000..14_000]) > 0.34);
    assert!(rms(&rejected[2_000..14_000]) < 0.005);
}

#[test]
fn uncommon_rate_pair_converts_without_an_oversized_fft() {
    let format = PcmFormat::new(44_101, 1).expect("mono");
    let mut converter = RateConverter::new(format, 48_000).expect("converter");
    let mut output = Vec::new();
    for chunk in vec![0.2; 44_101].chunks(511) {
        output.extend_from_slice(converter.push(chunk, false).expect("chunk"));
    }
    output.extend_from_slice(converter.push(&[], true).expect("tail"));
    assert_eq!(output.len(), 48_000);
    assert!(output.iter().all(|sample| sample.is_finite()));
}

#[test]
fn high_budget_conversion_preserves_frames_block_invariance_and_alias_rejection() {
    let format = PcmFormat::new(48000, 1).unwrap();
    for (frequency, maximum) in [(1000., 0.36), (12000., 0.005)] {
        let pcm = (0..48000)
            .map(|i| (2. * std::f64::consts::PI * frequency * i as f64 / 48000.).sin() * 0.5)
            .collect::<Vec<_>>();
        let mut all =
            RateConverter::with_quality(format, 16000, crate::ResamplingQuality::High).unwrap();
        let expected = all.push(&pcm, true).unwrap().to_vec();
        let mut split =
            RateConverter::with_quality(format, 16000, crate::ResamplingQuality::High).unwrap();
        let mut output = Vec::new();
        for chunk in pcm.chunks(197) {
            output.extend_from_slice(split.push(chunk, false).unwrap());
        }
        output.extend_from_slice(split.push(&[], true).unwrap());
        assert_eq!(output, expected);
        assert_eq!(output.len(), 16000);
        let rms = (output[2000..14000]
            .iter()
            .map(|v| (*v).powi(2))
            .sum::<f64>()
            / 12000.)
            .sqrt();
        assert!(rms < maximum);
        if frequency == 1000. {
            assert!(rms > 0.34);
        }
    }
}
