use super::{
    Dsp, DspError, PcmFormat, ProcessStats, ToneControls, gain_with_headroom_db, protect_output,
};

#[test]
fn fused_output_guard_matches_separate_processing_for_tone_and_gain_ramps() {
    for rate in [8_000, 44_100, 96_000, 384_000] {
        for channels in [1, 2] {
            for tone in [
                ToneControls::FLAT,
                ToneControls::new(12.0, -12.0).unwrap(),
                ToneControls::new(-9.0, 9.0).unwrap(),
            ] {
                let format = PcmFormat::new(rate, channels).unwrap();
                let mut output = Dsp::new(format);
                output.set_tone(tone).unwrap();
                output.set_gain_db(6.0, 177).unwrap();
                let mut reference = output.clone();
                let mut source = vec![0.0, -0.0, 1.0, -1.0, f64::MIN_POSITIVE, -f64::MIN_POSITIVE];
                source.extend((0..2_042).map(|frame| (frame as f64 * 0.13).sin() * 0.9));
                for (index, block) in source.chunks(62 * usize::from(channels)).enumerate() {
                    if index == 3 {
                        output.set_gain_db(-3.0, 239).unwrap();
                        reference.set_gain_db(-3.0, 239).unwrap();
                    }
                    let mut actual = block.to_vec();
                    let mut expected = block.to_vec();
                    let actual_stats = output.process_for_output(&mut actual).unwrap();
                    let expected_stats = reference.process(&mut expected).unwrap();
                    protect_output(&mut expected).unwrap();
                    assert_eq!(actual_stats, expected_stats);
                    assert!(
                        actual
                            .iter()
                            .zip(&expected)
                            .all(|(actual, expected)| actual.to_bits() == expected.to_bits())
                    );
                }
            }
        }
    }
}

#[test]
fn headroom_caps_positive_gain_using_the_declared_peak() {
    let capped = gain_with_headroom_db(6.0, Some(0.75)).expect("valid peak");
    assert!((capped - 20.0 * (1.0_f64 / 0.75).log10()).abs() < 0.000_01);
    assert_eq!(gain_with_headroom_db(-6.0, Some(0.75)), Ok(-6.0));
}

#[test]
fn missing_peak_assumes_full_scale_and_an_overfull_peak_requires_attenuation() {
    assert_eq!(gain_with_headroom_db(12.0, None), Ok(0.0));
    assert_eq!(gain_with_headroom_db(-6.0, None), Ok(-6.0));
    let capped = gain_with_headroom_db(0.0, Some(2.0)).expect("valid peak");
    assert!((capped + 6.0206).abs() < 0.0001);
    assert_eq!(gain_with_headroom_db(12.0, Some(0.0)), Ok(12.0));
    assert_eq!(
        gain_with_headroom_db(0.0, Some(f64::NAN)),
        Err(DspError::InvalidPeak)
    );
    assert_eq!(
        gain_with_headroom_db(0.0, Some(-0.1)),
        Err(DspError::InvalidPeak)
    );
}

#[test]
fn output_guard_only_clamps_unexpected_overfull_samples() {
    let mut samples = [-1.5, -1.0, 0.25, 1.0, 1.25];
    assert_eq!(protect_output(&mut samples), Ok(2));
    assert_eq!(samples, [-1.0, -1.0, 0.25, 1.0, 1.0]);
    let mut bad = [0.25, f64::NAN, 1.5];
    assert_eq!(protect_output(&mut bad), Err(DspError::NonFiniteSample));
    assert_eq!(bad[0], 0.25);
    assert!(bad[1].is_nan());
    assert_eq!(bad[2], 1.5);
}

#[test]
fn playback_processing_returns_peak_before_its_final_safety_ceiling() {
    let mut dsp = Dsp::new(PcmFormat::new(48_000, 1).expect("format"));
    dsp.set_gain_db(20.0, 0).expect("gain");
    let mut samples = [0.05, 0.2];
    let stats = dsp.process_for_output(&mut samples).expect("valid samples");
    assert_eq!(samples, [0.5, 1.0]);
    assert_eq!(stats.sample_peak, 2.0);
    assert_eq!(stats.overfull_samples, 1);
}

#[test]
fn pcm_format_requires_a_rate_and_channels() {
    assert_eq!(PcmFormat::new(0, 2), Err(DspError::InvalidFormat));
    assert_eq!(PcmFormat::new(48_000, 0), Err(DspError::InvalidFormat));
    let format = PcmFormat::new(48_000, 2).expect("valid format");
    assert_eq!(format.sample_rate(), 48_000);
    assert_eq!(format.channels(), 2);
}

#[test]
fn unity_gain_preserves_samples_and_reports_peak() {
    let mut dsp = Dsp::new(PcmFormat::new(44_100, 2).expect("format"));
    let mut samples = [0.25, -0.5, 1.25, -1.0];
    let stats = dsp.process(&mut samples).expect("valid samples");
    assert_eq!(samples, [0.25, -0.5, 1.25, -1.0]);
    assert_eq!(
        stats,
        ProcessStats {
            sample_peak: 1.25,
            overfull_samples: 1,
        }
    );
}

#[test]
fn gain_change_reaches_target_across_blocks_with_equal_channel_gain() {
    let mut dsp = Dsp::new(PcmFormat::new(48_000, 2).expect("format"));
    dsp.set_gain_db(20.0, 4).expect("gain");
    let mut first = [0.1, -0.1, 0.1, -0.1];
    let mut second = [0.1, -0.1, 0.1, -0.1];
    dsp.process(&mut first).expect("first block");
    dsp.process(&mut second).expect("second block");
    for (actual, expected) in first.into_iter().zip([0.325, -0.325, 0.55, -0.55]) {
        assert!((actual - expected).abs() < 0.000_001);
    }
    for (actual, expected) in second.into_iter().zip([0.775, -0.775, 1.0, -1.0]) {
        assert!((actual - expected).abs() < 0.000_001);
    }
}

#[test]
fn negative_gain_attenuates_without_clipping() {
    let mut dsp = Dsp::new(PcmFormat::new(44_100, 1).expect("format"));
    dsp.set_gain_db(-6.020_6, 0).expect("gain");
    let mut samples = [1.0, -0.5];
    let stats = dsp.process(&mut samples).expect("valid samples");
    assert!((samples[0] - 0.5).abs() < 0.000_001);
    assert!((samples[1] + 0.25).abs() < 0.000_001);
    assert_eq!(stats.overfull_samples, 0);
}

#[test]
fn a_new_gain_ramp_starts_at_the_current_level() {
    let mut dsp = Dsp::new(PcmFormat::new(48_000, 1).expect("format"));
    dsp.set_gain_db(20.0, 4).expect("first gain");
    let mut first = [0.1];
    dsp.process(&mut first).expect("first step");
    dsp.set_gain_db(0.0, 2).expect("replacement gain");
    let mut remainder = [0.1, 0.1];
    dsp.process(&mut remainder).expect("replacement ramp");
    assert!((remainder[0] - 0.2125).abs() < 0.000_001);
    assert_eq!(remainder[1], 0.1);
}

#[test]
fn rejected_buffer_does_not_change_samples_or_advance_ramp() {
    let mut dsp = Dsp::new(PcmFormat::new(48_000, 2).expect("format"));
    dsp.set_gain_db(20.0, 2).expect("gain");
    let mut incomplete = [0.1];
    assert_eq!(dsp.process(&mut incomplete), Err(DspError::IncompleteFrame));
    assert_eq!(incomplete, [0.1]);
    let mut bad = [0.1, f64::NAN];
    assert_eq!(dsp.process(&mut bad), Err(DspError::NonFiniteSample));
    assert_eq!(bad[0], 0.1);
    assert!(bad[1].is_nan());
    let mut good = [0.1, -0.1];
    dsp.process(&mut good).expect("ramp still starts here");
    assert_eq!(good, [0.55, -0.55]);
}

#[test]
fn invalid_gain_keeps_previous_setting() {
    let mut dsp = Dsp::new(PcmFormat::new(48_000, 1).expect("format"));
    dsp.set_gain_db(20.0, 0).expect("gain");
    assert_eq!(dsp.set_gain_db(f64::NAN, 0), Err(DspError::InvalidGain));
    assert_eq!(dsp.set_gain_db(10000.0, 0), Err(DspError::InvalidGain));
    let mut samples = [0.1];
    dsp.process(&mut samples).expect("previous gain remains");
    assert_eq!(samples, [1.0]);
}

#[test]
fn overflow_is_rejected_before_any_sample_is_changed() {
    let mut dsp = Dsp::new(PcmFormat::new(48_000, 1).expect("format"));
    dsp.set_gain_db(20.0, 0).expect("gain");
    let mut samples = [0.1, f64::MAX];
    assert_eq!(dsp.process(&mut samples), Err(DspError::SampleOverflow));
    assert_eq!(samples, [0.1, f64::MAX]);
}

#[test]
fn live_tone_changes_are_frame_linked_smoothed_and_keep_the_last_queued_target() {
    let mut dsp = Dsp::new(PcmFormat::new(48000, 2).unwrap());
    let mut warm = vec![0.1; 2000];
    dsp.process(&mut warm).unwrap();
    dsp.transition_tone(ToneControls::new(6., 0.).unwrap())
        .unwrap();
    let mut first = vec![0.1; 2];
    dsp.process(&mut first).unwrap();
    assert!((first[0] - 0.1).abs() < 0.002);
    assert_eq!(first[0], first[1]);
    dsp.transition_tone(ToneControls::new(-6., 0.).unwrap())
        .unwrap();
    let mut rest = vec![0.1; 10000];
    dsp.process(&mut rest).unwrap();
    assert!(rest.iter().all(|v| v.is_finite()));
    assert!((rest[9999] - 0.1 * 10_f64.powf(-6. / 20.)).abs() < 1e-5);
}

#[test]
fn gain_only_profile_edits_preserve_the_existing_filter_tail_and_ramp() {
    let format = PcmFormat::new(48000, 2).unwrap();
    let tone = ToneControls::new(6., -3.).unwrap();
    let mut dsp = Dsp::new(format);
    dsp.set_tone(tone).unwrap();
    let mut impulse = [0.2, -0.2];
    dsp.process(&mut impulse).unwrap();
    dsp.transition_controls(tone, 6.).unwrap();
    let mut tail = vec![0.; 120 * 2];
    dsp.process(&mut tail).unwrap();
    assert!(tail.iter().any(|sample| sample.abs() > 0.0001));
    // The absolute gain continues through a hard tone reset; it is not reset
    // to unity when the filter history is intentionally cleared.
    dsp.set_tone(ToneControls::FLAT).unwrap();
    let mut rest = vec![0.1; 360 * 2];
    dsp.process(&mut rest).unwrap();
    let target = 0.1 * 10_f64.powf(6. / 20.);
    assert!((rest.last().unwrap() - target).abs() < 0.000001);
    assert!(
        rest.as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0] == frame[1])
    );
}

#[test]
fn rejected_joint_profiles_and_buffers_leave_all_fade_branches_unchanged() {
    let mut dsp = Dsp::new(PcmFormat::new(48000, 2).unwrap());
    dsp.transition_controls(ToneControls::new(12., 0.).unwrap(), -12.)
        .unwrap();
    dsp.process(&mut [0.1; 34]).unwrap();
    dsp.transition_controls(ToneControls::new(-6., 3.).unwrap(), 0.)
        .unwrap();
    let mut reference = dsp.clone();
    for gain in [f64::NAN, f64::INFINITY, 10000.] {
        assert_eq!(
            dsp.transition_controls(ToneControls::FLAT, gain),
            Err(DspError::InvalidGain),
        );
    }
    let mut incomplete = [0.1];
    assert_eq!(dsp.process(&mut incomplete), Err(DspError::IncompleteFrame));
    let mut invalid = [0.1, f64::NAN];
    assert_eq!(dsp.process(&mut invalid), Err(DspError::NonFiniteSample));
    let mut overflow = [0.1, f64::MAX];
    assert_eq!(dsp.process(&mut overflow), Err(DspError::SampleOverflow));
    assert_eq!(overflow, [0.1, f64::MAX]);
    let mut actual = vec![0.1; 2000];
    let mut expected = actual.clone();
    dsp.process(&mut actual).unwrap();
    reference.process(&mut expected).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn joint_profile_fades_are_frame_linked_across_eight_channels_and_block_splits() {
    let mut whole = Dsp::new(PcmFormat::new(48000, 8).unwrap());
    whole.set_tone(ToneControls::new(12., 0.).unwrap()).unwrap();
    whole.set_gain_db(-12., 0).unwrap();
    whole.process(&mut vec![0.8; 48000 * 8]).unwrap();
    whole.transition_controls(ToneControls::FLAT, 0.).unwrap();
    let mut split = whole.clone();
    let mut actual = vec![0.8; 600 * 8];
    let mut expected = actual.clone();
    whole.process(&mut expected).unwrap();
    for block in actual.chunks_mut(17 * 8) {
        split.process(block).unwrap();
    }
    assert_eq!(actual, expected);
    assert!(actual.iter().all(|sample| (*sample - 0.8).abs() < 0.0001));
}

#[test]
fn an_unrepresentable_source_gain_rebase_leaves_every_branch_unchanged() {
    for target_gain in [-100., -6000.] {
        let mut dsp = Dsp::new(PcmFormat::new(48000, 2).unwrap());
        dsp.transition_controls(ToneControls::new(6., 0.).unwrap(), target_gain)
            .unwrap();
        dsp.process(&mut [0.1; 34]).unwrap();
        let mut reference = dsp.clone();
        assert_eq!(dsp.set_gain_db(10000., 0), Err(DspError::InvalidGain));
        let mut actual = vec![0.1; 2000];
        let mut expected = actual.clone();
        dsp.process(&mut actual).unwrap();
        reference.process(&mut expected).unwrap();
        assert_eq!(actual, expected);
    }
}
