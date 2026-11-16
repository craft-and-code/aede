use super::*;
fn profile(kind: FilterKind, frequency_hz: f32, gain_db: f32, q: f32) -> EqualizerProfile {
    EqualizerProfile {
        enabled: true,
        band_count: 1,
        bands: vec![Band {
            enabled: true,
            kind,
            frequency_hz,
            gain_db,
            q,
        }],
        ..Default::default()
    }
}
fn tone_gain(rate: u32, frequency: f64, p: &EqualizerProfile) -> f64 {
    let mut input: Vec<f32> = (0..rate * 2)
        .map(|i| {
            ((std::f64::consts::TAU * frequency * f64::from(i) / f64::from(rate)).sin() * 0.1)
                as f32
        })
        .collect();
    let reference: f64 = input[rate as usize..]
        .iter()
        .map(|v| f64::from(*v).powi(2))
        .sum();
    ParametricEqualizer::new(rate, 1, p)
        .unwrap()
        .process_interleaved(&mut input)
        .unwrap();
    let power: f64 = input[rate as usize..]
        .iter()
        .map(|v| f64::from(*v).powi(2))
        .sum();
    10. * (power / reference).log10()
}
#[test]
fn neutral_and_bypassed_bands_preserve_every_sample_bit() {
    let source = [-0., 0., -0.75, 0.25, 1.25, -1.1];
    for p in [
        EqualizerProfile::default(),
        profile(FilterKind::Bell, 12000., 0., 1.),
    ] {
        let mut eq = ParametricEqualizer::new(8000, 2, &p).unwrap();
        let mut samples = source;
        eq.process_interleaved(&mut samples).unwrap();
        assert_eq!(samples.map(f32::to_bits), source.map(f32::to_bits));
        assert_eq!(p.peak_bound(8000).unwrap(), 1.);
    }
}
#[test]
fn bell_centre_gain_matches_the_requested_db_at_multiple_clocks() {
    for rate in [8000, 48000, 192000] {
        for gain in [-12., 6., 12.] {
            let actual = tone_gain(rate, 1000., &profile(FilterKind::Bell, 1000., gain, 2.));
            assert!(
                (actual - f64::from(gain)).abs() < 0.002,
                "{rate} {gain}: {actual}"
            );
        }
    }
}
#[test]
fn q_controls_width_and_channel_histories_are_independent() {
    assert!(
        tone_gain(48000, 600., &profile(FilterKind::Bell, 1000., 6., 0.5))
            > tone_gain(48000, 600., &profile(FilterKind::Bell, 1000., 6., 8.)) + 2.
    );
    let mut eq =
        ParametricEqualizer::new(48000, 2, &profile(FilterKind::Bell, 1000., 12., 1.)).unwrap();
    let mut data = vec![0.; 4096];
    data[0] = 0.25;
    eq.process_interleaved(&mut data).unwrap();
    assert!(data.as_chunks::<2>().0.iter().all(|f| f[1] == 0.));
    assert!(data.iter().any(|v| *v != 0.));
}
#[test]
fn pass_filters_have_the_butterworth_corner_and_shelves_have_their_plateau() {
    for kind in [FilterKind::HighPass, FilterKind::LowPass] {
        let gain = tone_gain(
            48000,
            1000.,
            &profile(kind, 1000., 0., std::f32::consts::FRAC_1_SQRT_2),
        );
        assert!((gain + 3.01029995664).abs() < 0.003, "{kind:?}: {gain}");
    }
    assert!(
        (tone_gain(
            48000,
            20.,
            &profile(
                FilterKind::LowShelf,
                1000.,
                6.,
                std::f32::consts::FRAC_1_SQRT_2
            )
        ) - 6.)
            .abs()
            < 0.02
    );
    assert!(
        (tone_gain(
            48000,
            10000.,
            &profile(
                FilterKind::HighShelf,
                1000.,
                -6.,
                std::f32::consts::FRAC_1_SQRT_2
            )
        ) + 6.)
            .abs()
            < 0.02
    );
    assert!(tone_gain(48000, 1000., &profile(FilterKind::Notch, 1000., 0., 2.)) < -80.);
}
#[test]
fn changing_the_selected_count_preserves_retained_band_settings() {
    let mut p = EqualizerProfile {
        enabled: true,
        band_count: 8,
        bands: vec![Band::default(); MAX_BANDS],
        ..Default::default()
    };
    p.bands[8].gain_db = 6.;
    assert!(!p.active());
    assert!(tone_gain(48000, 1000., &p).abs() < 1e-6);
    p.band_count = 9;
    assert!((tone_gain(48000, 1000., &p) - 6.).abs() < 0.002);
    p.band_count = 8;
    assert_eq!(p.bands[8].gain_db, 6.);
    assert!(!p.active());
    for count in [1, 8, 10, 16, 32] {
        p.band_count = count;
        assert!(p.validate().is_ok());
    }
    p.band_count = 33;
    assert!(p.validate().is_err());
}
#[test]
fn packets_and_natural_track_cuts_do_not_reset_filters() {
    let p = profile(FilterKind::Bell, 400., -6., 3.);
    let source: Vec<f32> = (0..8001)
        .flat_map(|i| [(i as f32 * 0.075).sin() * 0.3, 0.])
        .collect();
    let mut whole = source.clone();
    ParametricEqualizer::new(48000, 2, &p)
        .unwrap()
        .process_interleaved(&mut whole)
        .unwrap();
    let mut split = source;
    let mut eq = ParametricEqualizer::new(48000, 2, &p).unwrap();
    for chunk in split.chunks_mut(514) {
        eq.process_interleaved(chunk).unwrap();
    }
    assert_eq!(whole, split);
}
#[test]
fn invalid_input_is_rejected_before_advancing_filter_state() {
    let p = profile(FilterKind::Bell, 1000., 6., 1.);
    let mut eq = ParametricEqualizer::new(48000, 2, &p).unwrap();
    assert!(eq.process_interleaved(&mut [0.1, f32::NAN]).is_err());
    assert!(eq.process_interleaved(&mut [0.1]).is_err());
    let mut actual = [0.25, 0.];
    eq.process_interleaved(&mut actual).unwrap();
    let mut expected = [0.25, 0.];
    ParametricEqualizer::new(48000, 2, &p)
        .unwrap()
        .process_interleaved(&mut expected)
        .unwrap();
    assert_eq!(actual, expected);
    for field in [0, 1, 2] {
        let mut bad = p.clone();
        match field {
            0 => bad.bands[0].frequency_hz = f32::NAN,
            1 => bad.bands[0].q = 0.,
            _ => bad.bands[0].gain_db = 25.,
        };
        assert!(bad.validate().is_err());
    }
    assert!(ParametricEqualizer::new(8000, 2, &profile(FilterKind::Bell, 4000., 6., 1.)).is_err());
    assert!(ParametricEqualizer::new(48000, 0, &p).is_err());
}
#[test]
fn sample_peak_reserve_covers_impulses_at_extreme_widths_and_clocks() {
    for rate in [8000, 48000, 384000] {
        for q in [0.1, 0.5, 1., 20.] {
            for kind in [
                FilterKind::Bell,
                FilterKind::LowShelf,
                FilterKind::HighShelf,
                FilterKind::HighPass,
                FilterKind::LowPass,
                FilterKind::Notch,
            ] {
                let p = profile(kind, 10., if kind.has_gain() { 12. } else { 0. }, q);
                let bound = p.peak_bound(rate).unwrap();
                let mut impulse = vec![0.; 32768];
                impulse[0] = 1.;
                ParametricEqualizer::new(rate, 1, &p)
                    .unwrap()
                    .process_interleaved(&mut impulse)
                    .unwrap();
                let sum: f64 = impulse.iter().map(|v| f64::from(v.abs())).sum();
                assert!(
                    sum <= bound * (1. + 1e-6),
                    "{rate} {q} {kind:?}: {sum} > {bound}"
                );
            }
        }
    }
}

#[test]
fn near_critical_bell_cuts_keep_a_finite_conservative_impulse_bound() {
    for gain in [-11.99, -12., -12.01] {
        let p = profile(FilterKind::Bell, 31.25, gain, 1.);
        let rate = 44_100;
        let bound = p.peak_bound(rate).unwrap();
        let mut impulse = vec![0.; 16_384];
        impulse[0] = 1.;
        ParametricEqualizer::new(rate, 1, &p)
            .unwrap()
            .process_interleaved(&mut impulse)
            .unwrap();
        let measured: f64 = impulse.iter().map(|sample| f64::from(sample.abs())).sum();
        assert!(measured <= bound * (1. + 1e-6));
        assert!(bound < 4., "{gain} dB: impulse bound {bound}");
    }
}

#[test]
fn unrounded_controls_cannot_cross_a_band_boundary_or_hide_an_inapplicable_gain() {
    for (frequency, gain, q) in [
        (9.99999999, 0., 1.),
        (96000.0001, 0., 1.),
        (1000., 24.000000001, 1.),
        (1000., -24.000000001, 1.),
        (1000., 0., 0.099999999),
        (1000., 0., 20.0000001),
    ] {
        assert!(Band::new(FilterKind::Bell, frequency, gain, q).is_err());
    }
    assert!(Band::new(FilterKind::Notch, 1000., 1e-100, 1.).is_err());
    for (frequency, gain, q) in [(10., -24., 0.1), (96000., 24., 20.)] {
        assert!(
            Band::new(FilterKind::Bell, frequency, gain, q)
                .unwrap()
                .validate()
                .is_ok()
        );
    }
}
