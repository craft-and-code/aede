use super::*;
#[test]
fn bypass_is_exact_and_reference_dc_feed_is_45_db_with_unity_mono_sum() {
    let mut bypass = Crossfeed::new(48000, 0.).unwrap();
    let mut signal = [[0.125, -0.5]; 32];
    bypass.process(&mut signal).unwrap();
    assert_eq!(signal, [[0.125, -0.5]; 32]);
    for rate in [8000, 44100, 48000, 96000, 192000] {
        let mut c = Crossfeed::new(rate, 1.).unwrap();
        let mut signal = vec![[1., 0.]; rate as usize / 10];
        c.process(&mut signal).unwrap();
        let last = signal.last().unwrap();
        assert!((20. * (last[1] / last[0]).log10() + 4.5).abs() < 0.0001);
        assert!((last[0] + last[1] - 1.).abs() < 1e-6);
        assert!(
            signal
                .iter()
                .flatten()
                .all(|v| f64::from(v.abs()) <= Crossfeed::peak_bound(1.))
        );
    }
}

#[test]
fn advanced_presets_keep_dc_mono_unity_and_the_requested_opposite_channel_ratio() {
    for (_, config) in super::CrossfeedConfig::PRESETS {
        for rate in [8000, 44100, 192000, 384000] {
            let mut crossfeed = Crossfeed::with_config(rate, 1., config).unwrap();
            let mut mono = vec![[0.25, 0.25]; rate as usize / 2];
            crossfeed.process(&mut mono).unwrap();
            for value in mono.last().unwrap() {
                assert!((value - 0.25).abs() < 1e-6);
            }
            let mut crossfeed = Crossfeed::with_config(rate, 1., config).unwrap();
            let mut one = vec![[0.25, 0.]; rate as usize / 2];
            crossfeed.process(&mut one).unwrap();
            let last = one.last().unwrap();
            let feed = 20. * (last[1] / last[0]).log10();
            assert!((feed + config.feed_db).abs() < 1e-4);
        }
    }
}
#[test]
fn default_advanced_configuration_preserves_pcm_from_the_previous_reference() {
    let mut frames = vec![
        [1., 0.],
        [0., -0.5],
        [0.25, 0.75],
        [-0.2, 0.4],
        [0., 0.],
        [0., 0.],
        [0., 0.],
        [0., 0.],
    ];
    Crossfeed::with_config(48000, 0.7, super::CrossfeedConfig::default())
        .unwrap()
        .process(&mut frames)
        .unwrap();
    // Captured from the previous committed 700 Hz / 4.5 dB processor.
    let expected = [
        [1062879706, 1018916355],
        [3167722526, 3201274252],
        [1045734449, 1059835952],
        [3190652015, 1052090028],
        [999022109, 1005076828],
        [998937218, 1004438050],
        [998772139, 1003770479],
        [998544589, 1003086981],
    ];
    assert_eq!(
        frames
            .iter()
            .map(|f| f.map(f32::to_bits))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn manual_crossfeed_rejects_an_active_shelf_above_the_actual_clock() {
    let config = super::CrossfeedConfig {
        cutoff_hz: 2000.,
        feed_db: 3.,
        direct_db: Some(0.5),
        ..Default::default()
    };
    assert!(Crossfeed::with_config(8000, 1., config).is_err());
    assert!(Crossfeed::with_config(8000, 0., config).is_ok());
    assert!(Crossfeed::with_config(48000, 1., config).is_ok());
    let mut bad = config;
    bad.direct_db = Some(f32::NAN);
    assert!(Crossfeed::with_config(48000, 0., bad).is_err());
}

#[test]
fn opposite_ear_delay_preserves_the_direct_path_and_is_independent_of_block_splits() {
    for rate in [8000, 48000, 192000, 384000] {
        for delay_us in [0., 250., 375.5, 2000.] {
            for slope_db_oct in [6, 12, 24] {
                let config = CrossfeedConfig {
                    delay_us,
                    slope_db_oct,
                    ..Default::default()
                };
                let mut input = vec![[0.; 2]; rate as usize / 20];
                input[0] = [0.25, 0.];
                let mut reference = input.clone();
                Crossfeed::with_config(
                    rate,
                    1.,
                    CrossfeedConfig {
                        slope_db_oct,
                        ..Default::default()
                    },
                )
                .unwrap()
                .process(&mut reference)
                .unwrap();
                let mut output = input.clone();
                Crossfeed::with_config(rate, 1., config)
                    .unwrap()
                    .process(&mut output)
                    .unwrap();
                let shift = f64::from(delay_us) * f64::from(rate) / 1e6;
                let whole = shift.floor() as usize;
                let fraction = shift.fract();
                for n in 0..output.len() {
                    assert_eq!(output[n][0], reference[n][0]);
                    let a = if n >= whole {
                        f64::from(reference[n - whole][1])
                    } else {
                        0.
                    };
                    let b = if n > whole {
                        f64::from(reference[n - whole - 1][1])
                    } else {
                        0.
                    };
                    assert!(
                        (f64::from(output[n][1]) - a * (1. - fraction) - b * fraction).abs() < 2e-8
                    );
                }
                let mut split = input;
                let mut p = Crossfeed::with_config(rate, 1., config).unwrap();
                for chunk in split.chunks_mut(17) {
                    p.process(chunk).unwrap();
                }
                assert_eq!(output, split);
            }
        }
    }
}
#[test]
fn steeper_head_shadow_rejects_more_treble_and_respects_its_actual_impulse_bound() {
    let rate = 96000;
    let mut amplitudes = Vec::new();
    for slope_db_oct in [6, 12, 24] {
        let config = CrossfeedConfig {
            slope_db_oct,
            delay_us: 700.,
            ..Default::default()
        };
        let bound = config.peak_bound(rate, 1.).unwrap();
        let mut p = Crossfeed::with_config(rate, 1., config).unwrap();
        let mut impulse = vec![[0.; 2]; rate as usize / 5];
        impulse[0] = [1., 0.];
        p.process(&mut impulse).unwrap();
        let absolute: f64 = impulse
            .iter()
            .map(|f| f64::from(f[0].abs() + f[1].abs()))
            .sum();
        assert!(absolute <= bound + 1e-5);
        let mut p = Crossfeed::with_config(
            rate,
            1.,
            CrossfeedConfig {
                delay_us: 0.,
                ..config
            },
        )
        .unwrap();
        let mut sine: Vec<_> = (0..rate / 5)
            .map(|n| {
                [
                    (std::f64::consts::TAU * 5600. * f64::from(n) / f64::from(rate)).sin() as f32
                        * 0.1,
                    0.,
                ]
            })
            .collect();
        p.process(&mut sine).unwrap();
        amplitudes.push(
            sine[sine.len() / 2..]
                .iter()
                .map(|f| f64::from(f[1]).powi(2))
                .sum::<f64>(),
        );
    }
    assert!(amplitudes[1] < amplitudes[0] / 10.);
    assert!(amplitudes[2] < amplitudes[1] / 100.);
    for bad in [
        CrossfeedConfig {
            delay_us: f32::NAN,
            ..Default::default()
        },
        CrossfeedConfig {
            delay_us: 2001.,
            ..Default::default()
        },
        CrossfeedConfig {
            slope_db_oct: 18,
            ..Default::default()
        },
    ] {
        assert!(Crossfeed::with_config(rate, 0., bad).is_err());
    }
}
