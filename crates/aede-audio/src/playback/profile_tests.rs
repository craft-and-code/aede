use super::*;
#[test]
fn normalized_remote_pcm_and_raw_local_pcm_receive_the_same_final_level_without_double_gain() {
    let profile = PlaybackProfile {
        preamp: -2.,
        effects: effects::Profile {
            ceiling_db: Some(-1.),
            crossfeed: 0.5,
            ..Default::default()
        },
        ..PlaybackProfile::default()
    };
    let local = profile
        .prepare(
            48000,
            SourceGain::Unprocessed {
                gain_db: -6.,
                peak: Some(1.),
            },
        )
        .unwrap();
    let remote = profile
        .prepare(
            48000,
            SourceGain::AlreadyApplied {
                peak: Some(10_f32.powf(-6. / 20.)),
            },
        )
        .unwrap();
    assert_eq!(local.headroom, remote.headroom);
    assert!((local.gain_db - remote.gain_db + 6.).abs() < 1e-6);
    assert!(
        profile
            .prepare(
                48000,
                SourceGain::AlreadyApplied {
                    peak: Some(f32::NAN)
                }
            )
            .is_err()
    );
}
#[test]
fn invalid_typed_profiles_and_gain_evidence_are_refused_before_source_processing() {
    for invalid in [
        PlaybackProfile {
            preamp: f32::NAN,
            ..Default::default()
        },
        PlaybackProfile {
            bass: 13.,
            ..Default::default()
        },
    ] {
        assert!(
            invalid
                .prepare(48000, SourceGain::AlreadyApplied { peak: None })
                .is_err()
        );
    }
    assert_eq!(PlaybackProfile::neutral().normalize, Normalization::Off);
    assert!(
        PlaybackProfile::default()
            .prepare(
                48000,
                SourceGain::Unprocessed {
                    gain_db: f32::INFINITY,
                    peak: None
                }
            )
            .is_err()
    );
}

#[test]
fn measured_normalization_preserves_scope_and_conservative_peak_reserve() {
    let profile = PlaybackProfile {
        normalize: Normalization::Track,
        ..PlaybackProfile::neutral()
    };
    assert!(profile.source_gain(SourceLevels::default()).is_err());
    let source = profile
        .source_gain(SourceLevels {
            track_lufs: Some(-24.),
            ..Default::default()
        })
        .unwrap();
    let controls = profile.prepare(48000, source).unwrap();
    assert!(controls.gain_db.abs() < 1e-5);
    assert!(!controls.headroom.unwrap().measured);
    let album = PlaybackProfile {
        normalize: Normalization::Album,
        ..profile
    };
    assert!(
        album
            .source_gain(SourceLevels {
                track_lufs: Some(-24.),
                ..Default::default()
            })
            .is_err()
    );
    assert!(matches!(
        album
            .source_gain(SourceLevels {
                album_lufs: Some(-24.),
                peak: Some(0.1),
                ..Default::default()
            })
            .unwrap(),
        SourceGain::Unprocessed { gain_db: 6., .. }
    ));
    assert!(PlaybackProfile::neutral().require_original_bits().is_ok());
    assert!(album.require_original_bits().is_err());
}

#[test]
fn an_equalizer_already_selected_at_start_keeps_the_source_gain() {
    let mut corrected = PlaybackProfile::neutral();
    corrected.effects.equalizer.enabled = true;
    let bands = corrected.effects.equalizer.band_count;
    for band in corrected.effects.equalizer.bands.iter_mut().take(bands) {
        band.gain_db = -12.;
    }
    assert!(corrected.effects.filter_bound(44_100).unwrap() > 5.);

    let source = SourceGain::AlreadyApplied { peak: Some(0.2) };
    assert_eq!(corrected.prepare(44_100, source).unwrap().gain_db, 0.);
}

#[test]
fn live_filter_admission_keeps_source_clock_gain_and_protection_ownership() {
    let base = PlaybackProfile::neutral();
    let mut next = base.clone();
    next.effects.crossfeed = 0.3;
    assert!(base.live_filters(&next, 48000).unwrap().is_some());
    next.preamp = 1.;
    assert!(base.live_filters(&next, 48000).unwrap().is_none());
    next.preamp = base.preamp;
    next.effects.ceiling_db = Some(-1.);
    assert!(base.live_filters(&next, 48000).unwrap().is_none());
    next.effects.ceiling_db = base.effects.ceiling_db;
    next.render.buffer_ms = 2000;
    assert!(base.live_filters(&next, 48000).unwrap().is_none());
}

#[test]
fn pending_reopen_choices_do_not_block_filters_valid_at_the_captured_clock() {
    let mut captured = PlaybackProfile::neutral();
    captured.effects.ceiling_db = Some(-1.);
    let mut desired = captured.clone();
    desired.normalize = Normalization::Album;
    desired.preamp = -3.;
    desired.render.buffer_ms = 2000;
    desired.render.target_lufs = -24.;
    desired.render.output_rate = Some(96000);
    desired.effects.ceiling_db = Some(-6.);
    desired.effects.equalizer.enabled = true;
    desired.effects.equalizer.bands[2].gain_db = -3.;
    let effective = captured
        .live_filter_profile(&desired, 48000)
        .unwrap()
        .unwrap();
    assert_eq!(effective.render, captured.render);
    assert_eq!(effective.normalize, captured.normalize);
    assert_eq!(effective.preamp, captured.preamp);
    assert_eq!(effective.effects.ceiling_db, captured.effects.ceiling_db);
    assert_eq!(effective.effects.equalizer, desired.effects.equalizer);

    // A filter that needs the future clock is scheduled, never used at the old one.
    desired.effects.equalizer.bands[2].frequency_hz = 30000.;
    assert!(
        captured
            .live_filter_profile(&desired, 48000)
            .unwrap()
            .is_none()
    );
    desired.render.output_rate = None;
    assert!(captured.live_filter_profile(&desired, 48000).is_err());
}

#[test]
#[cfg(feature = "profiles-json")]
fn live_broad_controls_keep_captured_lifecycle_and_album_evidence_until_reopen() {
    let mut before = PlaybackProfile::neutral();
    before.normalize = Normalization::Album;
    let album = super::super::AlbumProfile::from_profile(&PlaybackProfile {
        preamp: -2.,
        ..PlaybackProfile::neutral()
    })
    .unwrap();
    let mut next = before.clone();
    next.bass = 6.;
    next.preamp = -3.;
    let gain = SourceGain::AlreadyApplied { peak: Some(0.25) };
    let prepared = before
        .live_source_controls(&next, 48000, gain, Some(&album))
        .unwrap()
        .unwrap();
    let expected = next.prepare_album(48000, gain, Some(&album)).unwrap();
    assert_eq!(prepared.tone, expected.tone);
    assert_eq!(prepared.gain_db, expected.gain_db);
    let mut pending = next.clone();
    pending.normalize = Normalization::Track;
    let mut legacy = next.clone();
    legacy.legacy = !before.legacy;
    let mut render = next.clone();
    render.render.target_lufs = -24.;
    render.render.buffer_ms = 2000;
    render.render.output_rate = Some(96000);
    let mut routed = next.clone();
    let mut channels =
        crate::dsp::multichannel::Profile::identity(crate::dsp::ChannelLayout::STEREO).unwrap();
    channels.enabled = true;
    channels.channels[0].gain_db = -6.;
    routed.pre_downmix = Some(std::sync::Arc::new(channels));
    let mut protection = next.clone();
    protection.effects.ceiling_db = Some(-12.);
    protection.effects.crossfeed = 0.5;
    for desired in [pending, legacy, render, routed, protection] {
        let actual = before
            .live_source_controls(&desired, 48000, gain, Some(&album))
            .unwrap()
            .expect("pending reopen settings must not block live tone/preamp controls");
        assert_eq!(actual.tone, expected.tone);
        assert_eq!(actual.gain_db, expected.gain_db);
        assert_eq!(actual.headroom, expected.headroom);
    }
    assert_eq!(before.bass, 0.);
    assert_eq!(before.preamp, 0.);
}

#[test]
fn measured_or_unknown_source_peaks_do_not_cancel_tone_or_preamp_intent() {
    for legacy in [false, true] {
        let profile = PlaybackProfile {
            legacy,
            bass: 6.,
            treble: 6.,
            preamp: 3.,
            ..PlaybackProfile::neutral()
        };
        for peak in [Some(0.1), Some(1.), None] {
            let controls = profile
                .prepare(48000, SourceGain::AlreadyApplied { peak })
                .unwrap();
            assert_eq!(controls.gain_db, 3., "source peak {peak:?}");
            assert_eq!(controls.tone.bass_db(), 6.);
            assert_eq!(controls.tone.treble_db(), 6.);
            assert_eq!(controls.headroom.unwrap().measured, peak.is_some());
        }
    }
}

#[test]
fn prepared_shelf_controls_boost_the_requested_band_without_cutting_the_other_band_when_safe() {
    use std::f64::consts::TAU;
    for (bass, treble, preamp, frequency, expected) in [
        (6., 0., 0., 40., 6.),
        (-6., 0., 0., 40., -6.),
        (6., 0., 0., 12000., 0.),
        (0., 6., 0., 100., 0.),
        (0., 6., 0., 16000., 6.),
        (0., -6., 0., 16000., -6.),
        (0., 0., 6., 40., 6.),
        (0., 0., 6., 16000., 6.),
        (0., 0., -6., 40., -6.),
        (0., 0., -6., 16000., -6.),
    ] {
        let profile = PlaybackProfile {
            bass,
            treble,
            preamp,
            ..PlaybackProfile::neutral()
        };
        let source = SourceGain::AlreadyApplied { peak: None };
        let prepared = profile.prepare(48000, source).unwrap();
        #[cfg(feature = "profiles-json")]
        {
            let live = PlaybackProfile::neutral()
                .live_source_controls(&profile, 48000, source, None)
                .unwrap()
                .unwrap();
            assert_eq!(live.tone, prepared.tone);
            assert_eq!(live.gain_db, prepared.gain_db);
        }
        let mut dsp = crate::dsp::Dsp::new(crate::dsp::PcmFormat::new(48000, 1).unwrap());
        dsp.transition_controls(prepared.tone, prepared.gain_db)
            .unwrap();
        let input = (0..48000)
            .map(|i| (0.1 * (TAU * frequency * i as f64 / 48000.).sin()) as f32)
            .collect::<Vec<_>>();
        let mut output = input.clone();
        dsp.process(&mut output).unwrap();
        let energy = |samples: &[f32]| {
            samples[24000..]
                .iter()
                .map(|v| f64::from(*v).powi(2))
                .sum::<f64>()
        };
        let gain = 10. * (energy(&output) / energy(&input)).log10();
        assert!(
            (gain - expected).abs() < 0.5,
            "bass={bass}, treble={treble}, preamp={preamp}, frequency={frequency}: {gain} dB"
        );
    }
}
