use super::*;

// Scalar pre-optimization reconstruction: preserve every multiply/add and the
// normalization order as an oracle for SIMD-friendly storage/loop changes.
fn scalar_taps() -> [[f64; HISTORY]; PHASES] {
    let mut taps = [[0.; HISTORY]; PHASES];
    let length = PHASES * HISTORY;
    for (p, phase) in taps.iter_mut().enumerate() {
        for (k, tap) in phase.iter_mut().enumerate() {
            let n = k * PHASES + p;
            let x = (n as f64 - (length - 1) as f64 * 0.5) / PHASES as f64;
            let sinc = if x.abs() < 1e-12 {
                1.
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            let angle = std::f64::consts::TAU * n as f64 / (length - 1) as f64;
            *tap = sinc * (0.42 - 0.5 * angle.cos() + 0.08 * (2. * angle).cos());
        }
        let sum: f64 = phase.iter().sum();
        for tap in phase {
            *tap /= sum;
        }
    }
    taps
}

fn matches_scalar<const N: usize>(sparse: bool) {
    let taps = scalar_taps();
    let mut delay = [[0.; HISTORY]; N];
    let mut detector = LinkedTruePeak::<N>::new();
    let mut state = 0xa2e1_673b_9048_efc9u64;
    let mut cumulative = 0_f64;
    for index in 0..(4096 + HISTORY) {
        let frame = std::array::from_fn(|ch| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if sparse && (index + 17 * ch) % (3 * HISTORY) > 2 {
                // Different channels wake, drain and sleep on both sides of the wrap.
                return -0.;
            }
            match index {
                0..64 => (index == ch) as u8 as f64,
                64..128 => f64::from_bits(1 + ch as u64),
                128..4096 => (state as i64 as f64 / i64::MAX as f64) * 3.,
                _ => 0.,
            }
        });
        let mut expected = 0_f64;
        for (ch, &value) in frame.iter().enumerate() {
            delay[ch].copy_within(0..HISTORY - 1, 1);
            delay[ch][0] = value;
            expected = expected.max(value.abs());
            for phase in &taps {
                let value: f64 = phase.iter().zip(&delay[ch]).map(|(a, b)| a * b).sum();
                expected = expected.max(value.abs());
            }
        }
        cumulative = cumulative.max(expected);
        assert_eq!(detector.push(frame).unwrap().to_bits(), expected.to_bits());
        assert_eq!(detector.peak().to_bits(), cumulative.to_bits());
    }
    assert_eq!(detector.finish().unwrap().to_bits(), cumulative.to_bits());
}

#[test]
fn reconstruction_retains_scalar_bits_in_every_channel_and_finite_tail() {
    matches_scalar::<1>(false);
    matches_scalar::<2>(false);
    matches_scalar::<6>(false);
    matches_scalar::<8>(false);
    matches_scalar::<8>(true);
}

#[test]
fn oversampling_recovers_hidden_crest_and_resolves_the_real_end() {
    let mut p = TruePeak::new();
    for n in 0..4096 {
        let x = (std::f64::consts::FRAC_PI_2 * (n % 4) as f64 + std::f64::consts::FRAC_PI_4).sin()
            * 0.98;
        p.push([x, x]).unwrap();
    }
    assert!((p.peak() - 0.98).abs() < 0.01, "{}", p.peak());
    let mut p = TruePeak::new();
    p.push([0.9, 0.9]).unwrap();
    p.push([0.9, 0.9]).unwrap();
    assert!(p.finish().unwrap() > 1.05);
    let before = p.peak();
    assert!(p.push([f64::NAN, 0.]).is_err());
    assert_eq!(p.peak(), before);
}

#[test]
fn analytic_high_band_tones_do_not_hide_more_than_point_two_db() {
    for frequency in [0.01, 0.25, 0.4, 20000. / 44100., 0.45] {
        let mut peak = TruePeak::new();
        for n in 0..16000 {
            let edge = (n.min(15999 - n) as f64 / 1024.).min(1.);
            let window = (edge * std::f64::consts::FRAC_PI_2).sin().powi(2);
            let value = 0.98 * window * (std::f64::consts::TAU * frequency * n as f64 + 0.37).sin();
            peak.push([value, value]).unwrap();
        }
        let measured = peak.finish().unwrap();
        let error = 20. * (measured / 0.98).log10();
        assert!(
            (-0.2..=0.2).contains(&error),
            "frequency {frequency}: error {error} dB"
        );
    }
}

#[test]
fn a_half_sample_shifted_bandlimited_pulse_recovers_its_hidden_peak() {
    for cutoff in [20000. / 48000., 20000. / 44100., 0.45, 0.49] {
        let mut peak = TruePeak::new();
        for n in 0..4096 {
            let x = 2. * cutoff * (n as f64 - 2048.5);
            let value = 0.98 * (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x);
            peak.push([value, value]).unwrap();
        }
        let measured = peak.finish().unwrap();
        let error = 20. * (measured / 0.98).log10();
        assert!((-0.2..=0.2).contains(&error), "cutoff {cutoff}: {error} dB");
    }
}

#[cfg(feature = "loudness")]
#[test]
fn synthesized_ebu_3341_true_peak_tones_15_through_19_meet_the_published_tolerances() {
    // Independently generated from Tech 3341 Table 1; no official archive/WAV is reused.
    // Cases 20-23 and full EBU meter conformance remain separate qualification.
    for rate in [44100, 48000, 96000, 192000] {
        for (divisor, phase, amplitude, expected) in [
            (4., 0., 0.5, -6.),
            (4., 45., 0.5, -6.),
            (6., 60., 0.5, -6.),
            (8., 67.5, 0.5, -6.),
            (4., 45., 1.41, 3.),
        ] {
            let frames = rate as usize / 5;
            let samples = crate::reference_signals::sine(
                rate,
                frames,
                amplitude,
                f64::from(rate) / divisor,
                phase,
            );
            let mut detector = TruePeak::new();
            for (index, sample) in samples.into_iter().enumerate() {
                let edge =
                    ((index.min(frames - 1 - index)) as f64 / (f64::from(rate) * 0.01)).min(1.);
                let taper = 0.5 - 0.5 * (std::f64::consts::PI * edge).cos();
                detector.push([sample * taper; 2]).unwrap();
            }
            let actual = 20. * detector.finish().unwrap().log10();
            assert!(
                (expected - 0.4..=expected + 0.2).contains(&actual),
                "rate={rate}, fs/{divisor}, phase={phase}: {actual} dBTP"
            );
        }
    }
}
