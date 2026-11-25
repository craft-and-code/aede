use super::*;
#[test]
fn shorter_reserve_reduces_processed_queue_without_shrinking_source_window() {
    let short = RenderSettings {
        buffer_ms: 100,
        ..RenderSettings::default()
    };
    assert_eq!(short.buffer_frames(48000).unwrap(), 4800);
    assert_eq!(short.prefill_frames(48000).unwrap(), 2400);
    assert_eq!(short.transport_window_ms(), 1000);
    assert!(
        RenderSettings {
            buffer_ms: 99,
            ..short
        }
        .validate()
        .is_err()
    );
}

#[test]
fn live_render_ahead_is_independent_of_the_source_reserve_and_adapts_to_the_device_period() {
    for buffer_ms in [100, 500, 4000] {
        let render = RenderSettings {
            buffer_ms,
            ..Default::default()
        };
        for (rate, floor) in [(8000, 320), (44100, 1764), (48000, 1920), (192000, 7680)] {
            let capacity = render.buffer_frames(rate).unwrap();
            assert_eq!(RenderSettings::live_output_frames(rate, capacity, 0), floor);
            assert_eq!(
                RenderSettings::live_output_frames(rate, capacity, floor / 3),
                floor
            );
            assert_eq!(
                RenderSettings::live_output_frames(rate, capacity, floor),
                (3 * floor).min(capacity)
            );
            assert_eq!(
                RenderSettings::live_output_frames(rate, capacity, usize::MAX),
                capacity
            );
        }
    }
    assert_eq!(RenderSettings::live_output_frames(48000, 0, 512), 0);
}
#[test]
fn defaults_preserve_the_prior_reference_clock_and_buffer_budget() {
    let defaults = RenderSettings::default();
    assert_eq!(defaults.target_lufs, -18.);
    assert_eq!(defaults.output_rate, None);
    assert_eq!(defaults.buffer_frames(48000).unwrap(), 24000);
    assert_eq!(defaults.prefill_frames(48000).unwrap(), 4800);
    let robust = RenderSettings {
        buffer_ms: 2000,
        ..defaults
    };
    assert_eq!(robust.buffer_frames(192000).unwrap(), 384000);
    assert_eq!(robust.prefill_frames(192000).unwrap(), 76800);
    assert!(
        RenderSettings {
            output_rate: Some(47999),
            ..defaults
        }
        .validate()
        .is_err()
    );
}
#[test]
fn local_and_server_normalized_sources_use_the_same_requested_target_without_double_gain() {
    use crate::playback::{Normalization, PlaybackProfile, SourceLevels};
    let mut profile = PlaybackProfile::neutral();
    profile.normalize = Normalization::Album;
    profile.render.target_lufs = -23.;
    let local = profile
        .source_gain(SourceLevels {
            album_lufs: Some(-25.),
            peak: Some(0.1),
            ..Default::default()
        })
        .unwrap();
    let gain = profile.reference_gain(Some(7.), Some(0.1), -18.).unwrap();
    let normalized = profile.prepare(48000, gain).unwrap();
    let received = profile
        .received_gain(
            Some(0.1 * 10_f64.powf(normalized.gain_db / 20.)),
            Some(-23.),
        )
        .unwrap();
    let a = profile.prepare(48000, local).unwrap();
    let b = profile.prepare(48000, received).unwrap();
    assert!((a.gain_db - 2.).abs() < 1e-5);
    assert_eq!(b.gain_db, 0.);
    assert!(profile.received_gain(None, None).is_err());
    assert!(profile.received_gain(None, Some(-18.)).is_err());
}

#[test]
fn an_explicit_matching_remote_reference_preserves_legacy_gain_semantics() {
    let p = crate::playback::PlaybackProfile::default();
    assert_eq!(
        p.received_gain(Some(2.), Some(-18.)).unwrap(),
        crate::playback::SourceGain::AlreadyApplied { peak: Some(2.) }
    );
}

#[test]
fn an_unavailable_source_gain_is_unity_instead_of_an_invented_loudness_measurement() {
    let mut p = crate::playback::PlaybackProfile::neutral();
    p.render.target_lufs = -23.;
    p.normalize = crate::playback::Normalization::Album;
    assert_eq!(
        p.reference_gain(None, Some(0.5), -18.).unwrap(),
        crate::playback::SourceGain::Unprocessed {
            gain_db: 0.,
            peak: Some(0.5)
        }
    );
}

#[test]
fn a_fractional_reference_round_trips_through_wire_number_precision() {
    let mut profile = crate::playback::PlaybackProfile::neutral();
    profile.normalize = crate::playback::Normalization::Album;
    profile.render.target_lufs = -23.3;
    assert!(profile.received_gain(None, Some(-23.3)).is_ok());
    assert!(profile.received_gain(None, Some(-23.4)).is_err());
}
