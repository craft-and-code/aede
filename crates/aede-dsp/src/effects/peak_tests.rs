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
