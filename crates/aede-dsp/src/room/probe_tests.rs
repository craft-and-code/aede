use super::*;
#[test]
fn periodic_probe_recovers_independent_gain_and_refuses_silence_clipping_and_short_capture() {
    let probe = Probe::new();
    assert!(
        probe
            .samples
            .iter()
            .all(|v| v.abs() <= 10_f32.powf(-30. / 20.) + 1e-7)
    );
    let input: Vec<_> = probe
        .samples
        .iter()
        .cycle()
        .skip(1234)
        .take(SIZE * 3)
        .map(|v| v * 0.25)
        .collect();
    let result = probe.analyze(&input, None).unwrap();
    for point in result.points() {
        assert!((point.db - 20. * 0.25_f64.log10()).abs() < 0.01);
    }
    assert!(probe.analyze(&vec![0.; SIZE * 2], None).is_err());
    assert!(probe.analyze(&vec![1.; SIZE * 2], None).is_err());
    assert!(probe.analyze(&input[..100], None).is_err());
}

#[test]
fn measured_two_tap_transfer_matches_analytical_magnitude_and_calibration() {
    let probe = Probe::new();
    let input = (0..SIZE * 3)
        .map(|i| probe.samples[i % SIZE] + 0.5 * probe.samples[(i + SIZE - 2) % SIZE])
        .collect::<Vec<_>>();
    let calibration = Measurement::new(
        (0..32)
            .map(|i| Point {
                hz: 20. * 1000_f64.powf(f64::from(i) / 31.),
                db: 6.,
            })
            .collect(),
    )
    .unwrap();
    let result = probe.analyze(&input, Some(&calibration)).unwrap();
    for point in result.points() {
        let phase = std::f64::consts::TAU * point.hz * 2. / 48000.;
        let expected = 20.
            * ((1. + 0.5 * phase.cos()).powi(2) + (0.5 * phase.sin()).powi(2))
                .sqrt()
                .log10()
            - 6.;
        assert!(
            (point.db - expected).abs() < 0.01,
            "{}: {} != {}",
            point.hz,
            point.db,
            expected
        );
    }
}
