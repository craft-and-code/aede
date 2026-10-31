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
    };
    assert!(Crossfeed::with_config(8000, 1., config).is_err());
    assert!(Crossfeed::with_config(8000, 0., config).is_ok());
    assert!(Crossfeed::with_config(48000, 1., config).is_ok());
    let mut bad = config;
    bad.direct_db = Some(f32::NAN);
    assert!(Crossfeed::with_config(48000, 0., bad).is_err());
}
