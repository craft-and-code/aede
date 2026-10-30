use super::*;
use crate::equalizer::{Mode, ParametricEqualizer};
#[test]
fn graphic_modes_retain_controls_and_share_bell_coefficients() {
    let mut profile = EqualizerProfile {
        enabled: true,
        ..Default::default()
    };
    profile.bands[0].gain_db = 3.;
    profile.graphic.octave[5] = 6.;
    profile.graphic.third[17] = -4.;
    for (mode, count, q) in [
        (Mode::Graphic10, 10, 2_f64.sqrt()),
        (
            Mode::Graphic15,
            15,
            2_f64.powf(1. / 3.) / (2_f64.powf(2. / 3.) - 1.),
        ),
        (
            Mode::Graphic31,
            31,
            2_f64.powf(1. / 6.) / (2_f64.powf(1. / 3.) - 1.),
        ),
    ] {
        profile.mode = mode;
        let bands = profile.bands_for_channel(0);
        assert_eq!(bands.len(), count);
        assert!((f64::from(bands[0].q) - q).abs() < 1e-6);
        assert!(profile.peak_bound(48000).unwrap() >= 1.);
    }
    profile.mode = Mode::Parametric;
    assert_eq!(profile.bands_for_channel(0)[0].gain_db, 3.);
    assert_eq!(profile.graphic.octave[5], 6.);
}
#[test]
fn unlinked_channels_have_independent_histories_and_matching_analytical_response() {
    let right = EqualizerProfile {
        enabled: true,
        ..Default::default()
    };
    let mut profile = EqualizerProfile {
        enabled: true,
        mode: Mode::Graphic10,
        channels_linked: false,
        right: Some(Box::new(right)),
        ..Default::default()
    };
    profile.graphic.octave[5] = 6.;
    let mut processor = ParametricEqualizer::new(48000, 2, &profile).unwrap();
    let mut pcm = (0..96000)
        .flat_map(|i| {
            let sample = (std::f64::consts::TAU * 1000. * f64::from(i) / 48000.).sin() as f32 * 0.1;
            [sample, sample]
        })
        .collect::<Vec<_>>();
    let reference = pcm.clone();
    processor.process_interleaved(&mut pcm).unwrap();
    assert!(
        pcm.iter()
            .skip(96000)
            .step_by(2)
            .zip(reference.iter().skip(96000).step_by(2))
            .all(|(actual, original)| (actual - original * 10_f32.powf(6. / 20.)).abs() < 1e-5)
    );
    assert!(
        pcm.iter()
            .skip(1)
            .step_by(2)
            .zip(reference.iter().skip(1).step_by(2))
            .all(|(a, b)| a == b)
    );
    let curve = profile.frequency_response(48000, 256).unwrap();
    assert!(curve.channels[1].sum_db.iter().all(|v| *v == 0.));
    let nearest = curve
        .frequencies_hz
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - 1000.).abs()).total_cmp(&(*b - 1000.).abs()))
        .unwrap()
        .0;
    assert!((curve.channels[0].sum_db[nearest] - 6.).abs() < 0.03);
    profile.channels_linked = true;
    assert_eq!(
        profile.frequency_response(48000, 32).unwrap().channels[0].sum_db,
        profile.frequency_response(48000, 32).unwrap().channels[1].sum_db
    );
    assert!(profile.right.is_some());
}
#[test]
fn inactive_settings_survive_bypass_but_active_nyquist_errors_are_shared() {
    let mut p = EqualizerProfile {
        mode: Mode::Graphic31,
        ..Default::default()
    };
    p.graphic.third[30] = 3.;
    assert!(
        p.frequency_response(32000, 64).unwrap().channels[0]
            .sum_db
            .iter()
            .all(|v| *v == 0.)
    );
    p.enabled = true;
    assert!(p.frequency_response(32000, 64).is_err());
    assert!(ParametricEqualizer::new(32000, 2, &p).is_err());
    assert!(p.frequency_response(48000, 15).is_err());
    p.graphic.octave[0] = f32::NAN;
    assert!(p.validate().is_err());
}

#[test]
fn plotted_cascade_matches_the_dft_of_the_rendered_impulse_at_multiple_clocks() {
    use crate::equalizer::{Band, FilterKind};
    let profile = EqualizerProfile {
        enabled: true,
        band_count: 3,
        bands: vec![
            Band::new(FilterKind::LowShelf, 120., 4.5, 0.7).unwrap(),
            Band::new(FilterKind::Notch, 1600., 0., 1.2).unwrap(),
            Band::new(FilterKind::HighShelf, 6800., -3., 0.7).unwrap(),
        ],
        ..Default::default()
    };
    for rate in [44100, 96000, 192000] {
        let mut impulse = vec![0.; 65536];
        impulse[0] = 1.;
        ParametricEqualizer::new(rate, 1, &profile)
            .unwrap()
            .process_interleaved(&mut impulse)
            .unwrap();
        let curve = profile.frequency_response(rate, 16).unwrap();
        for (i, frequency) in curve.frequencies_hz.iter().enumerate() {
            let w = std::f64::consts::TAU * frequency / f64::from(rate);
            let (real, imaginary) =
                impulse
                    .iter()
                    .enumerate()
                    .fold((0., 0.), |(r, im), (n, &v)| {
                        (
                            r + f64::from(v) * (w * n as f64).cos(),
                            im - f64::from(v) * (w * n as f64).sin(),
                        )
                    });
            let actual = 10. * (real * real + imaginary * imaginary).log10();
            assert!(
                (actual - curve.channels[0].sum_db[i]).abs() < 0.01,
                "{rate} Hz, {frequency} Hz: {actual}"
            );
        }
    }
}
