use super::*;

#[test]
#[cfg(feature = "device-events")]
fn pcm_eof_silence_targets_only_the_qualified_duet_3_clocks() {
    let uid = "AppleUSBAudioEngine:Apogee Electronics Corp:Duet 3:1:1,2";
    assert_eq!(pcm_eof_silence(uid, 44_100), Duration::from_millis(270));
    assert_eq!(pcm_eof_silence(uid, 96_000), Duration::from_millis(270));
    for (device, rate) in [
        (uid, 48_000),
        (uid, 192_000),
        (
            "AppleUSBAudioEngine:Apogee Electronics Corp:Duet 30:1:1,2",
            96_000,
        ),
        ("other-device", 44_100),
        ("other-device", 96_000),
    ] {
        assert_eq!(pcm_eof_silence(device, rate), Duration::ZERO);
    }
}

#[test]
#[cfg(feature = "device-events")]
fn shared_pcm_clock_preparation_cannot_retune_an_exclusively_owned_device() {
    for rate in [8000, 44100, 48000, 176400, 192000, 384000] {
        assert!(admit_shared_clock(rate, None).is_ok());
        assert!(admit_shared_clock(rate, Some(-1)).is_ok());
        for owner in [0, 1, std::process::id() as i32] {
            assert!(admit_shared_clock(rate, Some(owner)).is_err());
        }
    }
    for rate in [0, 7999, 384001, u32::MAX] {
        assert!(admit_shared_clock(rate, None).is_err());
    }
}

#[test]
#[cfg(feature = "device-events")]
fn pcm_settling_covers_only_the_qualified_duet_clock_change() {
    let duet = "AppleUSBAudioEngine:Apogee Electronics Corp:Duet 3:1:1,2";
    let now = Instant::now();
    for (uid, previous, next) in [
        (duet, 96_000., 96_000),
        (duet, 44_100., 48_000),
        (duet, 44_100., 96_000),
        (duet, 48_000., 44_100),
        (duet, 48_000., 192_000),
        (
            "AppleUSBAudioEngine:Apogee Electronics Corp:Duet 30:1:1,2",
            48_000.,
            96_000,
        ),
        ("unrelated-device", 48_000., 96_000),
    ] {
        assert!(matches!(
            pcm_clock_settling(&mut BTreeMap::new(), 1, uid, previous, next, now),
            PcmClockWarmup::None,
        ));
    }
    let mut deadlines = BTreeMap::new();
    let mut observe = |device, previous, next, seconds| {
        pcm_clock_settling(
            &mut deadlines,
            device,
            duet,
            previous,
            next,
            now + Duration::from_secs(seconds),
        )
    };
    assert_eq!(
        observe(1, 48_000., 96_000, 0).duration(),
        Duration::from_secs(6)
    );
    assert!(matches!(
        observe(2, 96_000., 96_000, 1),
        PcmClockWarmup::None
    ));
    assert_eq!(
        observe(1, 96_000., 96_000, 2).duration(),
        Duration::from_secs(4)
    );
    assert!(matches!(
        observe(1, 96_000., 96_000, 6),
        PcmClockWarmup::None
    ));
    assert_eq!(
        observe(1, 48_000., 96_000, 7).duration(),
        Duration::from_secs(6)
    );
    assert!(matches!(
        observe(1, 96_000., 48_000, 8),
        PcmClockWarmup::DuetPilot { .. }
    ));
    assert!(matches!(
        observe(1, 48_000., 44_100, 9),
        PcmClockWarmup::None
    ));
}

#[test]
#[cfg(feature = "device-events")]
fn duet_pcm_pilot_holds_the_programme_at_the_requested_clock() {
    let uid = "AppleUSBAudioEngine:Apogee Electronics Corp:Duet 3:1:1,2";
    let now = Instant::now();
    for (before, after, duration_seconds) in [(96_000., 44_100, 2), (96_000., 48_000, 6)] {
        let mut deadlines = BTreeMap::new();
        let PcmClockWarmup::DuetPilot { silence, pilot } =
            pcm_clock_settling(&mut deadlines, 1, uid, before, after, now)
        else {
            panic!("missing initial pilot for {before} -> {after}");
        };
        assert_eq!(silence, Duration::from_secs(duration_seconds));
        assert_eq!(pilot.duration(), Duration::from_secs(duration_seconds));
        let reopen = |deadlines: &mut _, seconds| {
            pcm_clock_settling(
                deadlines,
                1,
                uid,
                f64::from(after),
                after,
                now + Duration::from_secs(seconds),
            )
        };
        assert_eq!(
            reopen(&mut deadlines, duration_seconds - 1).duration(),
            Duration::from_secs(1)
        );
        let PcmClockWarmup::DuetPilot {
            silence,
            pilot: reopened,
        } = reopen(&mut deadlines, duration_seconds + 1)
        else {
            panic!("elapsed silence must not acknowledge an interrupted pilot");
        };
        assert_eq!(silence, Duration::ZERO);
        reopened.mark_complete();
        assert!(pilot.complete());
        assert!(matches!(
            reopen(&mut deadlines, duration_seconds + 2),
            PcmClockWarmup::None
        ));
    }
}

#[test]
fn exclusive_inventory_and_admission_require_the_same_dedicated_stream_topology() {
    assert!(dedicated_streams(&[42], &[], 42, false));
    for (outputs, inputs, selected) in [
        (vec![42], vec![43], 42),
        (vec![42], vec![42], 42),
        (vec![42, 43], vec![], 42),
        (vec![], vec![], 42),
        (vec![42], vec![], 43),
    ] {
        assert!(!dedicated_streams(&outputs, &inputs, selected, false));
    }
}

#[test]
fn pcm_can_disable_one_independent_input_without_relaxing_output_order_or_dop() {
    assert!(dedicated_streams(&[42], &[43], 42, true));
    assert!(dedicated_streams(&[42], &[], 42, true));
    assert!(!dedicated_streams(&[42], &[43], 42, false));
    for (outputs, inputs, selected) in [
        (vec![42], vec![42], 42),
        (vec![42], vec![43, 44], 42),
        (vec![42, 44], vec![43], 42),
        (vec![], vec![43], 42),
        (vec![42], vec![43], 44),
    ] {
        assert!(!dedicated_streams(&outputs, &inputs, selected, true));
    }
}

#[test]
fn integer_pcm_preserves_device_listening_controls_while_dop_still_requires_unity() {
    for volume in [0.0, 0.390625, 1.0] {
        for mute in [0, 1] {
            assert!(admit_controls(true, Some(volume), Some(mute)).is_ok());
            assert_eq!(
                admit_controls(false, Some(volume), Some(mute)).is_ok(),
                volume == 1. && mute == 0
            );
        }
    }
    assert!(admit_controls(true, None, None).is_ok());
    assert!(admit_controls(false, None, None).is_ok());
    for volume in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
        assert!(admit_controls(true, Some(volume), None).is_err());
        assert!(admit_controls(false, Some(volume), None).is_err());
    }
    assert!(admit_controls(true, None, Some(2)).is_err());
}

#[cfg(feature = "device-events")]
#[test]
fn the_unprimed_preview_keeps_the_current_duet_clock_on_warmup_transitions() {
    for (from, to) in [(48_000., 96_000), (96_000., 44_100), (96_000., 48_000)] {
        assert!(admit_unprimed_duet_clock(from, to).is_err());
    }
    assert!(admit_unprimed_duet_clock(96_000., 96_000).is_ok());
    assert!(admit_unprimed_duet_clock(44_100., 48_000).is_ok());
}
