use super::*;

#[test]
fn high_rate_eight_speakers_keep_f64_words_when_quiet_and_one_linked_transient_envelope() {
    let quiet: Vec<[f64; 8]> = (0..4099)
        .map(|n| std::array::from_fn(|ch| 0.125 + ((n * 8 + ch) as f64) * 2_f64.powi(-50)))
        .collect();
    let mut limiter = LinkedLimiter::<8>::new(384_000, -1.).unwrap();
    let mut output = limiter.push(&quiet).unwrap().to_vec();
    output.extend_from_slice(limiter.finish().unwrap());
    assert_eq!(output.len(), quiet.len());
    for (actual, original) in output.iter().flatten().zip(quiet.iter().flatten()) {
        assert_eq!(actual.to_bits(), original.to_bits());
    }
    assert_eq!(limiter.stats().maximum_reduction_db, 0.);

    let source: Vec<[f64; 8]> = (0..8197)
        .map(|n| {
            let amplitude = if n % 1999 < 71 { 3. } else { 0.1 };
            let sample = amplitude * (n as f64 * 0.37).sin();
            // Power-of-two speaker ratios commute with the common gain
            // without introducing a second rounding from a fractional ratio.
            std::array::from_fn(|ch| sample * 2_f64.powi(ch as i32 - 7))
        })
        .collect();
    let render = |block| {
        let mut limiter = LinkedLimiter::<8>::new(384_000, -1.).unwrap();
        let mut output = Vec::new();
        for samples in source.chunks(block) {
            output.extend_from_slice(limiter.push(samples).unwrap());
        }
        output.extend_from_slice(limiter.finish().unwrap());
        assert_eq!(output.len(), source.len());
        assert!(limiter.stats().maximum_reduction_db > 6.);
        for frame in &output {
            for (ch, sample) in frame.iter().enumerate() {
                assert_eq!(
                    sample.to_bits(),
                    (frame[7] * 2_f64.powi(ch as i32 - 7)).to_bits()
                );
            }
        }
        let mut detector = LinkedTruePeak::<8>::new();
        for frame in &output {
            detector.push(*frame).unwrap();
        }
        assert!(detector.finish().unwrap() <= 10_f64.powf(-1. / 20.) * (1. + 1e-6));
        output
    };
    assert_eq!(render(1), render(257));
    assert_eq!(render(1024), render(source.len()));
}

#[test]
fn eight_channel_limiter_uses_one_gain_and_observes_every_speaker() {
    let source: Vec<_> = (0..997)
        .map(|n| {
            std::array::from_fn::<_, 8, _>(|ch| {
                let signal =
                    if (200..300).contains(&n) { 3. } else { 0.1 } * (n as f64 * 0.2).sin();
                signal * (ch + 1) as f64 / 8.
            })
        })
        .collect();
    let run = |size| {
        let mut limiter = LinkedLimiter::<8>::new(48000, -1.).unwrap();
        let mut output: Vec<[f64; 8]> = Vec::new();
        for chunk in source.chunks(size) {
            output.extend(limiter.push(chunk).unwrap());
        }
        output.extend(limiter.finish().unwrap());
        assert_eq!(output.len(), source.len());
        assert!(limiter.finish().unwrap().is_empty());
        assert!(limiter.stats().maximum_reduction_db > 6.);
        let mut peak = crate::effects::LinkedTruePeak::<8>::new();
        for frame in &output {
            peak.push(*frame).unwrap();
            for (ch, value) in frame.iter().take(7).enumerate() {
                assert!((*value - frame[7] * (ch + 1) as f64 / 8.).abs() < 1e-6);
            }
        }
        assert!(peak.finish().unwrap() <= 10_f64.powf(-1. / 20.) + 1e-6);
        output
    };
    assert_eq!(run(137), run(997));
}
use crate::effects::TruePeak;
#[test]
fn linked_limiter_keeps_frame_count_and_ceiling_across_block_boundaries() {
    for rate in [8000, 44100, 48000, 96000, 192000, 352800, 384000] {
        let input: Vec<_> = (0..3000)
            .map(|n| {
                let amplitude = if (700..900).contains(&n) { 3. } else { 0.2 };
                let v = amplitude
                    * (std::f64::consts::FRAC_PI_2 * (n % 4) as f64 + std::f64::consts::FRAC_PI_4)
                        .sin();
                [v, v * 0.25]
            })
            .collect();
        let render = |size| {
            let mut l = Limiter::new(rate, -1.).unwrap();
            let mut out = Vec::new();
            for p in input.chunks(size) {
                out.extend_from_slice(l.push(p).unwrap());
            }
            out.extend_from_slice(l.finish().unwrap());
            assert!(l.finish().unwrap().is_empty());
            assert!(l.stats().maximum_reduction_db > 6.);
            out
        };
        let out = render(197);
        assert_eq!(out.len(), input.len());
        assert_eq!(out, render(1000));
        let mut peak = TruePeak::new();
        for frame in &out {
            peak.push(*frame).unwrap();
            assert!((frame[0] * 0.25 - frame[1]).abs() < 1e-7);
        }
        assert!(peak.finish().unwrap() <= 10_f64.powf(-1. / 20.) + 1e-6);
    }
}
#[test]
fn quiet_audio_is_only_delayed_internally_and_invalid_input_does_not_advance() {
    let mut l = Limiter::new(48000, -1.).unwrap();
    assert!(l.push(&[[f64::NAN, 0.]]).is_err());
    let input = vec![[0.125, -0.25]; 1000];
    let mut out = l.push(&input).unwrap().to_vec();
    out.extend_from_slice(l.finish().unwrap());
    assert_eq!(out, input);
    assert_eq!(l.stats().maximum_reduction_db, 0.);
}

#[test]
fn deterministic_transient_and_phase_stress_never_exposes_an_over_ceiling_block() {
    for rate in [44100, 48000, 96000] {
        for kind in 0..8 {
            let input: Vec<_> = (0..6000)
                .map(|n| {
                    let amp = if n % 997 < 400 { 2.5 } else { 0.25 };
                    let a = match kind {
                        0 => {
                            if n % 2 == 0 {
                                amp
                            } else {
                                -amp
                            }
                        }
                        1 => {
                            if n % 1000 < 20 {
                                amp
                            } else {
                                0.
                            }
                        }
                        2 => amp,
                        _ => {
                            amp * (std::f64::consts::TAU * (0.05 * kind as f64 + 0.07) * n as f64
                                + 0.73)
                                .sin()
                        }
                    };
                    [a, if kind % 2 == 0 { a } else { -0.7 * a }]
                })
                .collect();
            let mut limiter = Limiter::new(rate, -1.).unwrap();
            let mut output = Vec::new();
            for block in input.chunks(257) {
                output.extend_from_slice(limiter.push(block).unwrap());
            }
            output.extend_from_slice(limiter.finish().unwrap());
            assert_eq!(output.len(), input.len());
            #[cfg(feature = "loudness")]
            {
                let mut meter = ebur128::EbuR128::new(2, rate, ebur128::Mode::TRUE_PEAK).unwrap();
                let mut samples: Vec<_> = output.iter().flatten().copied().collect();
                samples.extend([0.; 128]);
                meter.add_frames_f64(&samples).unwrap();
                for ch in 0..2 {
                    let peak = meter.true_peak(ch).unwrap();
                    assert!(
                        20. * peak.log10() <= -1. + 1e-5,
                        "rate {rate} kind {kind}: {peak}"
                    );
                }
            }
        }
    }
}
