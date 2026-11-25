use super::*;

#[test]
fn primed_dense_stereo_fir_matches_a_full_replay_through_eq_and_the_last_tail_sample() {
    use crate::equalizer::Band;
    let input: Vec<_> = (0..5467)
        .map(|n| {
            [
                (n as f64 * 0.071).sin() * 0.3,
                (n as f64 * 0.038).cos() * 0.27,
            ]
        })
        .collect();
    let taps: Vec<_> = (0..803)
        .flat_map(|n| {
            [
                (n as f64 * 0.12).cos() * 0.001,
                (n as f64 * 0.201).sin() * 0.0007,
            ]
        })
        .collect();
    for crossfeed in [0., 0.5] {
        let profile = Profile {
            impulse: Some(Arc::new(Impulse::new(48000, 2, &taps).unwrap())),
            equalizer: EqualizerProfile {
                enabled: true,
                band_count: 1,
                bands: vec![Band {
                    gain_db: 4.0,
                    ..Default::default()
                }],
                ..Default::default()
            },
            crossfeed,
            ..Default::default()
        };
        let mut reference = Pipeline::filters(48000, &profile).unwrap();
        let mut expected = Vec::new();
        for packet in input.chunks(137) {
            expected.extend_from_slice(reference.push(packet).unwrap());
        }
        expected.extend_from_slice(reference.finish().unwrap());
        for discard in [1, 255, 256, 259, 780, 2403, 4398, 5024] {
            let mut fresh = Pipeline::filters(48000, &profile).unwrap();
            let (skipped, first) = fresh.push_skipping(&input[..4403], discard).unwrap();
            // The reference crossfeed uses IIR history even with zero explicit delay.
            let whole = discard.min(4403) as usize / 256 * 256;
            assert_eq!(skipped, if crossfeed == 0. { whole } else { 0 });
            let mut output = first.to_vec();
            for packet in input[4403..].chunks(61) {
                output.extend_from_slice(fresh.push(packet).unwrap());
            }
            output.extend_from_slice(fresh.finish().unwrap());
            assert_eq!(expected.len(), input.len() + taps.len() / 2 - 1);
            assert_eq!(
                output,
                expected[skipped..],
                "discard {discard}, crossfeed {crossfeed}"
            );
        }
    }
}
#[test]
fn profile_is_continuous_across_track_cuts_and_drains_the_convolution_tail_once() {
    let mut ir = vec![0.; 777];
    ir[0] = 1.;
    ir[776] = 0.1;
    let profile = Profile {
        ceiling_db: Some(-1.),
        crossfeed: 0.5,
        impulse: Some(Arc::new(Impulse::new(48000, 1, &ir).unwrap())),
        ..Default::default()
    };
    let input: Vec<_> = (0..6000)
        .map(|n| [(n as f64 * 0.17).sin() * 0.25, 0.])
        .collect();
    let render = |block| {
        let mut p = Pipeline::new(48000, &profile).unwrap();
        let mut out = Vec::new();
        for part in input.chunks(block) {
            out.extend_from_slice(p.push(part).unwrap());
        }
        out.extend_from_slice(p.finish().unwrap());
        assert!(p.finish().unwrap().is_empty());
        out
    };
    assert_eq!(render(197), render(1000));
    assert_eq!(render(197).len(), input.len() + 776);
}

#[test]
fn empty_and_short_programmes_keep_exact_frames_with_effects_at_high_listening_clocks() {
    for rate in [8000, 88200, 176400, 352800, 384000] {
        let impulse = Arc::new(Impulse::new(48000, 1, &[0.5, 0.2, 0.125]).unwrap());
        let tail = impulse.at_rate(rate).unwrap().frames() - 1;
        let profile = Profile {
            ceiling_db: Some(-1.),
            crossfeed: 0.5,
            impulse: Some(impulse),
            ..Default::default()
        };
        let mut empty = Pipeline::new(rate, &profile).unwrap();
        assert!(empty.push(&[]).unwrap().is_empty());
        assert!(
            empty.finish().unwrap().is_empty(),
            "{rate}: buffering cannot invent an empty programme"
        );
        assert!(empty.finish().unwrap().is_empty());
        assert_eq!(empty.push(&[[0.; 2]]), Err(Error::Finished));
        let input: Vec<_> = (0..17)
            .map(|n| {
                [
                    (n as f64 * 0.17).sin() * 0.1,
                    (n as f64 * 0.23).cos() * 0.05,
                ]
            })
            .collect();
        let render = |block, reject_invalid| {
            let mut pipeline = Pipeline::new(rate, &profile).unwrap();
            let mut out = Vec::new();
            for part in input.chunks(block) {
                if reject_invalid {
                    for invalid in [f64::NAN, f64::INFINITY, 1e13] {
                        assert_eq!(pipeline.push(&[[invalid, 0.]]), Err(Error::InvalidPcm));
                    }
                }
                out.extend_from_slice(pipeline.push(part).unwrap());
            }
            out.extend_from_slice(pipeline.finish().unwrap());
            assert!(pipeline.finish().unwrap().is_empty());
            out
        };
        let expected = render(input.len(), false);
        assert_eq!(
            expected.len(),
            input.len() + tail,
            "{rate}: only causal FIR tail extends a source"
        );
        assert_eq!(
            render(3, true),
            expected,
            "{rate}: refused input and block boundaries cannot advance valid PCM"
        );
        assert!(
            expected
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() < 1.)
        );
    }
}

#[cfg(feature = "loudness")]
#[test]
fn parametric_boost_is_protected_and_does_not_add_programme_frames() {
    use crate::equalizer::{Band, EqualizerProfile};
    let profile = Profile {
        ceiling_db: Some(-1.),
        equalizer: EqualizerProfile {
            enabled: true,
            band_count: 1,
            bands: vec![Band {
                gain_db: 12.,
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pipeline = Pipeline::new(48000, &profile).unwrap();
    let mut output = Vec::new();
    let input: Vec<_> = (0..48000)
        .map(|i| {
            let v = (std::f64::consts::TAU * 1000. * f64::from(i) / 48000.).sin() * 0.8;
            [v, v]
        })
        .collect();
    for block in input.chunks(197) {
        output.extend_from_slice(pipeline.push(block).unwrap());
    }
    output.extend_from_slice(pipeline.finish().unwrap());
    assert_eq!(output.len(), input.len());
    assert!(pipeline.stats().unwrap().maximum_reduction_db > 10.);
    let mut meter = ebur128::EbuR128::new(2, 48000, ebur128::Mode::TRUE_PEAK).unwrap();
    meter.add_frames_f64(output.as_flattened()).unwrap();
    for channel in [0, 1] {
        assert!(meter.true_peak(channel).unwrap() <= 10f64.powf(-1. / 20.) + 1e-6);
    }
    assert!(profile.filter_bound(48000).unwrap() > 1.);
}

#[test]
fn preventive_bound_uses_the_actual_adapted_ir_including_its_ringing() {
    let impulse = std::sync::Arc::new(super::Impulse::new(48000, 1, &[0., 1., 0.]).unwrap());
    let expected = impulse.at_rate(96000).unwrap().peak_bound();
    assert!(expected > impulse.peak_bound());
    let profile = Profile {
        impulse: Some(impulse),
        ..Default::default()
    };
    assert!((profile.filter_bound(96000).unwrap() - expected).abs() < 1e-12);
}
#[test]
fn produced_diagnostics_count_real_output_and_final_tail_once() {
    let mut pipeline = Pipeline::new(
        48000,
        &Profile {
            impulse: Some(std::sync::Arc::new(
                super::Impulse::new(48000, 1, &[0., 0.5]).unwrap(),
            )),
            ..Default::default()
        },
    )
    .unwrap();
    pipeline.push(&vec![[1., -0.5]; 1000]).unwrap();
    pipeline.finish().unwrap();
    pipeline.finish().unwrap();
    let observed = pipeline.diagnostics();
    assert_eq!(observed.input_frames, 1000);
    assert_eq!(observed.output_frames, 1001);
    assert_eq!(observed.input_peak, [1., 0.5]);
    for (actual, expected) in observed.output_peak.into_iter().zip([0.5, 0.25]) {
        assert!((actual - expected).abs() < 1e-14);
    }
    assert_eq!(observed.convolution_tail_frames, 1);
    assert!(observed.input_rms[0] > observed.output_rms[0]);
}

#[test]
fn rms_window_uses_pcm_time_and_is_independent_of_packet_boundaries() {
    let mut whole = Pipeline::new(48000, &Profile::default()).unwrap();
    let mut split = Pipeline::new(48000, &Profile::default()).unwrap();
    let input = vec![[0.25, -0.25]; 4800];
    whole.push(&input).unwrap();
    for chunk in input.chunks(17) {
        split.push(chunk).unwrap();
    }
    let expected = 0.25 * (1. - (-1_f64).exp()).sqrt();
    assert!((whole.diagnostics().input_rms[0] - expected).abs() < 1e-7);
    assert_eq!(whole.diagnostics().input_rms, split.diagnostics().input_rms);
    whole.push(&vec![[0., 0.]; 4800]).unwrap();
    assert!((whole.diagnostics().input_rms[0] - expected * (-0.5_f64).exp()).abs() < 1e-7);
    assert_eq!(whole.diagnostics().input_peak, [0.25, 0.25]);
}
#[test]
fn delayed_crossfeed_drains_the_last_opposite_ear_frame_once_and_not_for_an_empty_programme() {
    let profile = Profile {
        crossfeed: 1.,
        crossfeed_config: CrossfeedConfig {
            delay_us: 2000.,
            slope_db_oct: 24,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut p = Pipeline::new(48000, &profile).unwrap();
    assert!(p.finish().unwrap().is_empty());
    let mut p = Pipeline::new(48000, &profile).unwrap();
    let mut out = p.push(&[[0.25, 0.]]).unwrap().to_vec();
    assert_eq!(out[0][1], 0.);
    let tail = p.tail_frames();
    out.extend_from_slice(p.finish().unwrap());
    assert_eq!(out.len(), 1 + tail);
    assert!(out[97..].iter().any(|f| f[1] != 0.));
    assert!(p.finish().unwrap().is_empty());
}
