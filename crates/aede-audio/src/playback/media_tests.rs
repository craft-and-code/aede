use super::*;
use crate::playback::{PlaybackProfile, SourceGain};

#[test]
fn disabled_source_controls_do_not_block_or_modify_live_media() {
    for mask in [0x3, 0x3f, 0x63f] {
        let mut profile = PlaybackProfile::neutral();
        let mut inactive =
            crate::dsp::multichannel::Profile::identity(crate::dsp::ChannelLayout::Mask(mask))
                .unwrap();
        inactive.channels[0].delay_ms = 8.5;
        inactive.matrix[0][1] = 0.5;
        inactive.channels[0].equalizer.enabled = true;
        inactive.channels[0].equalizer.bands[0].gain_db = 6.;
        assert!(!inactive.enabled);
        profile.pre_downmix = Some(std::sync::Arc::new(inactive));
        let mut processor = MediaProcessor::new(48000, 48000, profile, 1.).unwrap();
        let input: Vec<_> = (0..257)
            .map(|n| [0.125 + n as f64 * 2_f64.powi(-45), -0.25])
            .collect();
        let actual = processor.push(&input, 1.).unwrap();
        assert_eq!(actual, input);
    }
}

#[test]
fn live_media_retains_float64_low_bits_and_matches_the_catalogue_processor() {
    let profile = PlaybackProfile::default();
    let input = vec![[0.5 + 2_f64.powi(-40), -0.25 - 2_f64.powi(-41)]; 2048];
    let mut live = MediaProcessor::new(48000, 48000, profile.clone(), 1.).unwrap();
    let actual = live.push(&input, 1.).unwrap();
    let mut catalogue = crate::playback::PlaybackSession::new(
        crate::dsp::PcmFormat::new(48000, 2).unwrap(),
        48000,
        PlaybackProfile {
            legacy: false,
            ..profile
        },
        1.,
    )
    .unwrap();
    catalogue
        .begin_track(
            0,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )
        .unwrap();
    let samples: Vec<_> = input.iter().flatten().copied().collect();
    let expected = catalogue
        .push_source(&samples, 1.)
        .unwrap()
        .samples
        .to_vec();
    assert_eq!(
        actual.iter().flatten().copied().collect::<Vec<_>>(),
        expected
    );
    assert_eq!(actual, input);
    assert_ne!(actual[0][0], f64::from(actual[0][0] as f32));
}

#[test]
fn live_media_refuses_invalid_blocks_without_consuming_source_or_poisoning_the_next_block() {
    let mut processor = MediaProcessor::new(48000, 48000, Default::default(), 1.).unwrap();
    assert!(processor.push(&[[f64::NAN, 0.]], 1.).is_err());
    assert!(processor.push(&[[0.1, 0.2]], 1.1).is_err());
    assert!(processor.push(&vec![[0.; 2]; 8193], 1.).is_err());
    assert_eq!(processor.push(&[[0.1, 0.2]], 1.).unwrap(), [[0.1, 0.2]]);
    assert_eq!(processor.diagnostics().source_gain_db, Some(0.));
    assert!(!processor.diagnostics().measured_peak);
}

#[test]
fn live_media_applies_shared_tone_filters_and_supports_a_smoothed_filter_update() {
    let profile = PlaybackProfile {
        bass: 6.,
        ..Default::default()
    };
    let mut processor = MediaProcessor::new(48000, 48000, profile.clone(), 1.).unwrap();
    let input: Vec<_> = (0..8192)
        .map(|i| {
            let sample = 0.01 * (std::f64::consts::TAU * 60. * f64::from(i) / 48000.).sin();
            [sample; 2]
        })
        .collect();
    let first = processor.push(&input, 1.).unwrap();
    assert_ne!(first, input);
    let next = PlaybackProfile {
        bass: 0.,
        preamp: -6.,
        ..profile
    };
    processor.update(next).unwrap();
    for _ in 0..10 {
        processor.push(&input, 1.).unwrap();
    }
    assert!(processor.diagnostics().source_gain_db.unwrap() <= -6.);
    assert!(
        processor
            .push(&input, 1.)
            .unwrap()
            .iter()
            .flatten()
            .all(|v| v.is_finite())
    );
}

#[test]
fn live_media_reuses_catalogue_src_fir_and_final_gain_across_split_blocks() {
    use crate::dsp::{PcmFormat, effects::Impulse};
    use crate::playback::PlaybackSession;
    let mut profile = PlaybackProfile {
        legacy: false,
        normalize: Normalization::Off,
        ..Default::default()
    };
    profile.effects.impulse = Some(std::sync::Arc::new(
        Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
    ));
    let mut live = MediaProcessor::new(44100, 48000, profile.clone(), 0.4).unwrap();
    let mut catalogue =
        PlaybackSession::new(PcmFormat::new(44100, 2).unwrap(), 48000, profile, 0.4).unwrap();
    catalogue
        .begin_track(
            0,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )
        .unwrap();
    for block in 0..4 {
        let input: Vec<_> = (0..4096)
            .map(|n| {
                let value = ((block * 4096 + n) as f64 * 0.1).sin() * 0.05;
                [value, -value]
            })
            .collect();
        let samples: Vec<_> = input.iter().flatten().copied().collect();
        let expected = catalogue
            .push_source(&samples, 0.4)
            .unwrap()
            .samples
            .to_vec();
        let actual: Vec<_> = live
            .push(&input, 0.4)
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(actual.len(), expected.len());
        let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
        assert!(
            mismatch.is_none(),
            "block {block}: first mismatch {:?}",
            mismatch.map(|i| (i, actual[i], expected[i]))
        );
        assert!(actual.iter().all(|v| v.is_finite() && v.abs() < 0.05));
    }
}

#[test]
fn rejected_extreme_frames_do_not_advance_live_filter_or_output_history() {
    let profile = PlaybackProfile {
        bass: 6.,
        ..Default::default()
    };
    let mut live = MediaProcessor::new(48000, 48000, profile.clone(), 1.).unwrap();
    let mut reference = MediaProcessor::new(48000, 48000, profile, 1.).unwrap();
    assert!(live.push(&[[0.1, 0.2], [1e13, 0.]], 1.).is_err());
    let valid = vec![[0.1, -0.1]; 1024];
    assert_eq!(
        live.push(&valid, 1.).unwrap(),
        reference.push(&valid, 1.).unwrap()
    );
}

#[test]
fn live_fir_edits_keep_one_captured_headroom_reserve_instead_of_attenuating_twice() {
    use crate::dsp::effects::Impulse;
    let profile = PlaybackProfile::default();
    let mut live = MediaProcessor::new(48000, 48000, profile.clone(), 1.).unwrap();
    let block = vec![[0.125, -0.125]; 4096];
    live.push(&block, 1.).unwrap();
    let mut next = profile.clone();
    next.effects.impulse = Some(std::sync::Arc::new(Impulse::new(48000, 1, &[2.]).unwrap()));
    live.update(next).unwrap();
    for _ in 0..4 {
        live.push(&block, 1.).unwrap();
    }
    let settled = live.push(&block, 1.).unwrap();
    assert!(
        (settled.last().unwrap()[0] - 0.125).abs() < 1e-12,
        "settled sample: {:?}",
        settled.last()
    );
    assert_eq!(live.diagnostics().source_gain_db, Some(0.));
    live.update(profile).unwrap();
    for _ in 0..4 {
        live.push(&block, 1.).unwrap();
    }
    assert!((live.push(&block, 1.).unwrap().last().unwrap()[0] - 0.125).abs() < 1e-12);
}

#[test]
fn pending_clock_and_limiter_edits_do_not_interrupt_current_media_filters() {
    let profile = PlaybackProfile::default();
    let mut live = MediaProcessor::new(48000, 48000, profile.clone(), 1.).unwrap();
    let mut next = profile;
    next.render.output_rate = Some(96000);
    next.effects.ceiling_db = Some(-2.);
    next.bass = 3.;
    live.update(next.clone()).unwrap();
    let pcm = live.push(&vec![[0.01; 2]; 4096], 1.).unwrap();
    assert!(!pcm.is_empty() && pcm.iter().flatten().all(|v| v.is_finite()));
    assert_eq!(live.output_rate(), 48000);
    assert_eq!(live.active_profile().bass, 3.);
    assert_eq!(live.active_profile().render.output_rate, None);
    assert_eq!(live.active_profile().effects.ceiling_db, None);
    assert_eq!(live.diagnostics().limiter_latency_frames, 0);
    next.effects.equalizer.enabled = true;
    next.effects.equalizer.bands[0] =
        crate::dsp::equalizer::Band::new(crate::dsp::equalizer::FilterKind::Bell, 30000., 3., 1.)
            .unwrap();
    live.update(next).unwrap(); // valid at the pending clock: defer its filters until reopen
    assert!(!live.active_profile().effects.equalizer.active());
    assert!(live.push(&vec![[0.01; 2]; 4096], 1.).is_ok());
}

#[test]
fn external_media_refuses_a_profile_clock_not_negotiated_by_its_output() {
    let mut profile = PlaybackProfile::default();
    profile.render.output_rate = Some(96000);
    assert!(MediaProcessor::new(48000, 48000, profile, 1.).is_err());
}
