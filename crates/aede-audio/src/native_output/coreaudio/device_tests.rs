use super::*;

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
        (duet, 96_000., 48_000),
        (duet, 44_100., 96_000),
        (duet, 48_000., 192_000),
        (
            "AppleUSBAudioEngine:Apogee Electronics Corp:Duet 30:1:1,2",
            48_000.,
            96_000,
        ),
        ("unrelated-device", 48_000., 96_000),
    ] {
        assert_eq!(
            pcm_clock_settling(&mut BTreeMap::new(), 1, uid, previous, next, now),
            Duration::ZERO,
        );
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
    assert_eq!(observe(1, 48_000., 96_000, 0), Duration::from_secs(6));
    assert_eq!(observe(2, 96_000., 96_000, 1), Duration::ZERO);
    assert_eq!(observe(1, 96_000., 96_000, 2), Duration::from_secs(4));
    assert_eq!(observe(1, 96_000., 96_000, 6), Duration::ZERO);
    assert_eq!(observe(1, 48_000., 96_000, 7), Duration::from_secs(6));
    assert_eq!(observe(1, 96_000., 48_000, 8), Duration::ZERO);
    assert_eq!(observe(1, 44_100., 96_000, 9), Duration::ZERO);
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
