use super::*;
#[test]
fn unchanged_pipeline_preserves_existing_protection_and_sample_results() {
    for ceiling_db in [None, Some(-1.)] {
        let profile = Profile {
            ceiling_db,
            ..Default::default()
        };
        let input: Vec<_> = (0..3000)
            .map(|i| [(i as f32 * 0.17).sin() * 0.9, (i as f32 * 0.23).cos() * 0.7])
            .collect();
        let mut live = LivePipeline::new(48000, &profile).unwrap();
        let mut original = Pipeline::new(48000, &profile).unwrap();
        let mut a = Vec::new();
        let mut b = Vec::new();
        for part in input.chunks(37) {
            a.extend_from_slice(live.push(part).unwrap());
            b.extend_from_slice(original.push(part).unwrap());
        }
        a.extend_from_slice(live.finish().unwrap());
        b.extend_from_slice(original.finish().unwrap());
        assert_eq!(a, b);
        assert_eq!(a.len(), input.len());
    }
}
#[test]
fn impulse_transition_aligns_original_frames_across_different_filter_quanta() {
    let mut live = LivePipeline::new(48000, &Profile::default()).unwrap();
    let input: Vec<_> = (0..2200)
        .map(|i| [(i as f32 * 0.13).sin() * 0.1, (i as f32 * 0.07).cos() * 0.2])
        .collect();
    let mut actual = live.push(&input[..700]).unwrap().to_vec();
    let next = Profile {
        impulse: Some(std::sync::Arc::new(
            super::super::Impulse::new(48000, 1, &[0., 0., 1.]).unwrap(),
        )),
        ..Default::default()
    };
    live.transition_to(next).unwrap();
    for part in input[700..].chunks(17) {
        actual.extend_from_slice(live.push(part).unwrap());
    }
    actual.extend_from_slice(live.finish().unwrap());
    assert_eq!(actual.len(), 2202);
    for (n, frame) in actual.iter().enumerate() {
        let t = if n < 700 {
            0.
        } else {
            ((n - 700) as f64 / 959.).min(1.)
        };
        let old = input.get(n).copied().unwrap_or([0.; 2]);
        let new = n
            .checked_sub(2)
            .and_then(|i| input.get(i))
            .copied()
            .unwrap_or([0.; 2]);
        for ch in 0..2 {
            let expected = (f64::from(old[ch]) * (1. - t) + f64::from(new[ch]) * t) as f32;
            assert!(
                (frame[ch] - expected).abs() < 2e-6,
                "frame {n} channel {ch}"
            );
        }
    }
}
#[test]
fn short_eof_during_a_fade_does_not_add_programme_silence_or_duplicate_tail() {
    let mut live = LivePipeline::new(48000, &Profile::default()).unwrap();
    let mut actual = live.push(&[[0.1, -0.2]; 3]).unwrap().to_vec();
    live.transition_to(Profile {
        crossfeed: 0.3,
        ..Default::default()
    })
    .unwrap();
    live.transition_to(Profile {
        crossfeed: 0.6,
        ..Default::default()
    })
    .unwrap();
    actual.extend_from_slice(live.push(&[[0.1, -0.2]; 61]).unwrap());
    actual.extend_from_slice(live.finish().unwrap());
    assert_eq!(actual.len(), 64);
    assert!(actual.iter().flatten().all(|s| s.is_finite()));
    assert!(live.finish().unwrap().is_empty());
    assert!(live.transition_to(Profile::default()).is_err());
}
#[test]
fn live_updates_refuse_protector_changes_without_mutating_the_admitted_profile() {
    let mut live = LivePipeline::new(48000, &Profile::default()).unwrap();
    assert!(
        live.transition_to(Profile {
            ceiling_db: Some(-1.),
            ..Default::default()
        })
        .is_err()
    );
    assert_eq!(live.requested_profile(), &Profile::default());
}

#[test]
fn editing_a_bell_changes_the_selected_frequency_without_lowering_quiet_off_band_pcm() {
    use crate::equalizer::{Band, PointEdit};

    const RATE: u32 = 44_100;
    let oscillator =
        |frame: usize, hz: f64| (std::f64::consts::TAU * hz * frame as f64 / f64::from(RATE)).sin();
    let input = (0..13_230)
        .map(|frame| [(0.04 * (oscillator(frame, 1000.) + oscillator(frame, 8000.))) as f32; 2])
        .collect::<Vec<_>>();
    let magnitude = |frames: &[[f32; 2]], hz: f64| {
        let end = frames.len();
        let begin = end - 4410;
        let (real, imaginary) =
            frames[begin..]
                .iter()
                .enumerate()
                .fold((0., 0.), |(real, imaginary), (i, frame)| {
                    let phase = std::f64::consts::TAU * hz * (begin + i) as f64 / f64::from(RATE);
                    let sample = f64::from(frame[0]);
                    (
                        real + sample * phase.cos(),
                        imaginary + sample * phase.sin(),
                    )
                });
        2. * real.hypot(imaginary) / 4410.
    };
    for ceiling_db in [None, Some(-1.)] {
        let mut base = Profile {
            ceiling_db,
            ..Default::default()
        };
        base.equalizer.bands[0] = Band::default();
        for db in [-6., 6.] {
            let mut live = LivePipeline::new(RATE, &base).unwrap();
            let mut output = live.push(&input[..4410]).unwrap().to_vec();
            let next = Profile {
                equalizer: base
                    .equalizer
                    .edit_curve_point(
                        RATE,
                        0,
                        0,
                        PointEdit::Position {
                            x: None,
                            y: Some((24. - db) / 48.),
                        },
                    )
                    .unwrap(),
                ..base.clone()
            };
            live.transition_to(next).unwrap();
            for chunk in input[4410..].chunks(257) {
                output.extend_from_slice(live.push(chunk).unwrap());
            }
            output.extend_from_slice(live.finish().unwrap());
            assert_eq!(output.len(), input.len());
            let off_band_db = 20. * (magnitude(&output, 8000.) / 0.04).log10();
            assert!(
                off_band_db.abs() < 0.2,
                "{db:+} dB: off-band {off_band_db:+.2} dB"
            );
            let center_db = 20. * (magnitude(&output, 1000.) / 0.04).log10();
            assert!(
                (center_db - db).abs() < 0.1,
                "expected {db:+} dB, heard {center_db:+.2} dB"
            );
            assert_eq!(live.guarded_samples(), 0);
        }
    }
}

#[test]
fn live_eq_boosts_are_limited_only_when_the_rendered_signal_needs_it() {
    use crate::equalizer::Band;

    const RATE: u32 = 48_000;
    let input: Vec<_> = (0..4800)
        .map(|i| {
            let sample = 0.8 * (std::f64::consts::TAU * f64::from(i) / 48.).sin() as f32;
            [sample, -sample]
        })
        .collect();
    for ceiling_db in [None, Some(-1.)] {
        let base = Profile {
            ceiling_db,
            ..Default::default()
        };
        let mut profile = base.clone();
        profile.equalizer.enabled = true;
        profile.equalizer.bands[0] = Band {
            gain_db: 12.,
            ..Band::default()
        };
        let mut live = LivePipeline::new(RATE, &base).unwrap();
        let passage = live.push(&input[..960]).unwrap().len();
        live.transition_to(profile).unwrap();
        let mut follows = Vec::new();
        for block in input[960..].chunks(256) {
            follows.extend_from_slice(live.push(block).unwrap());
        }
        follows.extend_from_slice(live.finish().unwrap());
        assert_eq!(passage + follows.len(), input.len());
        let peak = follows.iter().flatten().map(|v| v.abs()).fold(0., f32::max);
        if let Some(ceiling) = ceiling_db {
            assert!(peak <= 10_f32.powf(ceiling / 20.));
            assert!(live.stats().unwrap().maximum_reduction_db > 6.);
            assert_eq!(live.guarded_samples(), 0);
        } else {
            assert_eq!(peak, 1.);
            assert!(live.guarded_samples() > 0);
        }
    }
}

#[test]
fn stronger_filters_keep_one_final_protector_and_report_extra_headroom() {
    let base = Profile {
        ceiling_db: Some(-1.),
        ..Default::default()
    };
    let mut live = LivePipeline::new(48000, &base).unwrap();
    let mut output = live.push(&[[0.7, -0.7]; 1100]).unwrap().to_vec();
    let next = Profile {
        impulse: Some(std::sync::Arc::new(
            super::super::Impulse::new(48000, 1, &[2.]).unwrap(),
        )),
        ..base
    };
    live.transition_to(next).unwrap();
    output.extend_from_slice(live.push(&[[0.7, -0.7]; 3000]).unwrap());
    let d = live.diagnostics();
    assert!((d.live_filter_headroom_db + 6.0206).abs() < 0.001);
    output.extend_from_slice(live.finish().unwrap());
    assert_eq!(output.len(), 4100);
    let peak = output
        .iter()
        .flatten()
        .map(|s| s.abs())
        .fold(0_f32, f32::max);
    assert!(peak <= 10_f32.powf(-1. / 20.));
    assert_eq!(live.guarded_samples(), 0);
    assert_eq!(live.diagnostics().output_frames, 4100);
}

#[test]
#[ignore = "explicit optimized worker-budget observation; not a hardware deadline guarantee"]
fn maximum_ir_preparation_and_steady_processing_remain_bounded() {
    let mut live = LivePipeline::new(48000, &Profile::default()).unwrap();
    for _ in 0..257 {
        live.push(&[[0.1, -0.1]; 256]).unwrap();
    }
    let mut impulse = vec![0.; 65_536];
    impulse[0] = 1.;
    impulse[65_535] = 0.1;
    let profile = Profile {
        impulse: Some(std::sync::Arc::new(
            super::super::Impulse::new(48000, 1, &impulse).unwrap(),
        )),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    live.transition_to(profile).unwrap();
    let preparation = started.elapsed();
    let processing = std::time::Instant::now();
    for _ in 0..100 {
        live.push(&[[0.1, -0.1]; 256]).unwrap();
    }
    eprintln!(
        "maximum IR preparation: {:?}; 100 steady blocks (533 ms programme): {:?}",
        preparation,
        processing.elapsed()
    );
    assert!(live.history.len() <= HISTORY);
    assert!(live.output.iter().flatten().all(|v| v.is_finite()));
}
#[test]
fn a_delayed_crossfeed_selected_before_eof_keeps_its_causal_tail_during_the_fade() {
    for rate in [8000, 48000, 384000] {
        let mut p = LivePipeline::new(rate, &Profile::default()).unwrap();
        p.push(&[[0.; 2]; 64]).unwrap();
        let next = Profile {
            crossfeed: 1.,
            crossfeed_config: super::super::CrossfeedConfig {
                delay_us: 2000.,
                slope_db_oct: 24,
                ..Default::default()
            },
            ..Default::default()
        };
        let tail = Pipeline::new(rate, &next).unwrap().tail_frames();
        p.transition_to(next).unwrap();
        let mut out = p.push(&[[0.25, 0.]]).unwrap().to_vec();
        out.extend_from_slice(p.finish().unwrap());
        assert_eq!(out.len(), 1 + tail);
        assert!(out.iter().any(|frame| frame[1] != 0.));
        assert!(p.finish().unwrap().is_empty());
        assert_eq!(p.diagnostics().input_frames, 65);
    }
}
#[test]
fn the_latest_coalesced_filter_target_is_not_lost_when_eof_arrives_mid_transition() {
    let mut p = LivePipeline::new(48000, &Profile::default()).unwrap();
    p.push(&[[0.; 2]; 64]).unwrap();
    p.transition_to(Profile {
        crossfeed: 0.5,
        ..Default::default()
    })
    .unwrap();
    p.push(&[[0.25, 0.]]).unwrap();
    let mut ir = vec![0.; 256];
    ir[255] = 0.25;
    let latest = Profile {
        impulse: Some(std::sync::Arc::new(
            super::super::Impulse::new(48000, 1, &ir).unwrap(),
        )),
        ..Default::default()
    };
    let expected_tail = Pipeline::new(48000, &latest).unwrap().tail_frames();
    p.transition_to(latest.clone()).unwrap();
    let out = p.finish().unwrap().to_vec();
    assert_eq!(out.len(), expected_tail);
    assert!(out.iter().flatten().any(|value| *value != 0.));
    assert_eq!(p.requested_profile(), &latest);
    assert!(p.finish().unwrap().is_empty());
}
