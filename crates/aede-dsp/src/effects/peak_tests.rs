use super::*;
#[test]
fn oversampling_recovers_hidden_crest_and_resolves_the_real_end() {
    let mut p = TruePeak::new();
    for n in 0..4096 {
        let x = (std::f64::consts::FRAC_PI_2 * (n % 4) as f64 + std::f64::consts::FRAC_PI_4).sin()
            as f32
            * 0.98;
        p.push([x, x]).unwrap();
    }
    assert!((p.peak() - 0.98).abs() < 0.01, "{}", p.peak());
    let mut p = TruePeak::new();
    p.push([0.9, 0.9]).unwrap();
    p.push([0.9, 0.9]).unwrap();
    assert!(p.finish().unwrap() > 1.05);
    let before = p.peak();
    assert!(p.push([f32::NAN, 0.]).is_err());
    assert_eq!(p.peak(), before);
}

#[test]
fn analytic_high_band_tones_do_not_hide_more_than_point_two_db() {
    for frequency in [0.01, 0.25, 0.4, 20000. / 44100., 0.45] {
        let mut peak = TruePeak::new();
        for n in 0..16000 {
            let edge = (n.min(15999 - n) as f64 / 1024.).min(1.);
            let window = (edge * std::f64::consts::FRAC_PI_2).sin().powi(2);
            let value =
                (0.98 * window * (std::f64::consts::TAU * frequency * n as f64 + 0.37).sin())
                    as f32;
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
            peak.push([value as f32, value as f32]).unwrap();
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
                detector.push([sample * taper as f32; 2]).unwrap();
            }
            let actual = 20. * detector.finish().unwrap().log10();
            assert!(
                (expected - 0.4..=expected + 0.2).contains(&actual),
                "rate={rate}, fs/{divisor}, phase={phase}: {actual} dBTP"
            );
        }
    }
}
