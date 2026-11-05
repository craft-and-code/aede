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
#[cfg(feature = "profiles-json")]
fn live_broad_controls_keep_album_evidence_and_refuse_a_changed_source_lifecycle() {
    let mut before = PlaybackProfile::neutral();
    before.normalize = Normalization::Album;
    let mut next = before.clone();
    next.bass = 6.;
    next.preamp = -3.;
    let gain = SourceGain::AlreadyApplied { peak: Some(0.25) };
    let prepared = before
        .live_source_controls(&next, 48000, gain, None)
        .unwrap()
        .unwrap();
    let expected = next.prepare(48000, gain).unwrap();
    assert_eq!(prepared.tone, expected.tone);
    assert_eq!(prepared.gain_db, expected.gain_db);
    next.normalize = Normalization::Track;
    assert!(
        before
            .live_source_controls(&next, 48000, gain, None)
            .unwrap()
            .is_none()
    );
    assert_eq!(before.bass, 0.);
    assert_eq!(before.preamp, 0.);
}
