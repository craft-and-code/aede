use super::*;

#[test]
fn an_explicit_pcm_start_ramps_once_and_leaves_the_following_join_unchanged() {
    for rate in [8000, 44100, 48000, 96000, 192000] {
        let mut transport = Transport::new(rate, Arc::default());
        transport.fade_in();
        let length = (rate / 200).max(1);
        for frame in 0..=length {
            let expected = 1. - (length - frame) as f64 / length as f64;
            assert_eq!(
                transport.sample(Some([0.75, -0.5]), false),
                [0.75 * expected, -0.5 * expected]
            );
        }
        // Neither a different waveform nor a track boundary arms a new ramp.
        for sample in [[-0.125, 0.6], [0.42, -0.75], [0., -0.], [-0.9, 0.2]] {
            assert_eq!(
                transport.sample(Some(sample), false).map(f64::to_bits),
                sample.map(f64::to_bits)
            );
        }
    }
}

#[test]
fn an_explicit_pause_keeps_the_last_value_then_reaches_exact_silence() {
    let mut transport = Transport::new(48000, Arc::default());
    let last = [0.75, -0.5];
    assert_eq!(transport.sample(Some(last), false), last);
    let mut previous = last;
    for frame in 0..=240 {
        let value = transport.sample(None, true);
        if frame == 0 {
            assert_eq!(value, last);
        }
        assert!(value[0] <= previous[0] && value[1] >= previous[1]);
        assert!((value[0] - previous[0]).abs() < 0.004);
        previous = value;
    }
    assert_eq!(previous, [0., -0.]);
    assert_eq!(transport.sample(None, true), [0., 0.]);
}

#[test]
fn a_short_queued_stop_finishes_one_envelope_and_reads_no_more_pcm() {
    let mut transport = Transport::with_ramp_ms(8000, Arc::default(), 1).unwrap();
    transport.fade_in();
    assert_eq!(transport.sample(Some([0.75; 2]), false), [0.; 2]);
    assert!(!transport.wants_stop_frame());
    assert_eq!(transport.sample(Some([0.75; 2]), false), [0.09375; 2]);
    assert!(transport.wants_stop_frame());

    assert_eq!(transport.sample(Some([-0.5; 2]), true), [-0.0625; 2]);
    assert_eq!(transport.sample(None, true), [-0.059814453125; 2]);
    assert!(!transport.wants_stop_frame());
    for _ in 2..8 {
        transport.sample(None, true);
        assert!(!transport.pause_fade_complete());
    }
    assert_eq!(transport.sample(None, true), [0.; 2]);
    assert!(transport.pause_fade_complete());
}

#[test]
fn a_continuous_pcm_album_is_bitwise_identical_across_arbitrary_track_cuts() {
    let mut whole = Transport::new(44100, Arc::default());
    let mut split = Transport::new(44100, Arc::default());
    let source: Vec<_> = (0..10007)
        .map(|i| {
            let x = ((i as f64 * 0.17).sin() * 0.8, (i as f64 * 0.31).cos() * 0.7);
            [x.0, x.1]
        })
        .collect();
    let reference: Vec<_> = source
        .iter()
        .map(|&s| whole.sample(Some(s), false).map(f64::to_bits))
        .collect();
    let mut actual = Vec::new();
    for part in [&source[..173], &source[173..4099], &source[4099..]] {
        actual.extend(
            part.iter()
                .map(|&s| split.sample(Some(s), false).map(f64::to_bits)),
        );
    }
    assert_eq!(actual, reference);
    assert_eq!(
        actual,
        source
            .iter()
            .map(|s| s.map(f64::to_bits))
            .collect::<Vec<_>>()
    );
}

#[test]
fn configurable_pcm_ramps_keep_exact_endpoints_channels_and_natural_joins() {
    for rate in [8000, 44100, 48000, 192000] {
        for ms in [0, 1, 5, 10, 100] {
            let mut transport = Transport::with_ramp_ms(rate, Arc::default(), ms).unwrap();
            transport.fade_in();
            let length = rate * ms / 1000;
            for frame in 0..=length {
                let gain = if length == 0 {
                    1.
                } else {
                    1. - (length - frame) as f64 / length as f64
                };
                assert_eq!(
                    transport.sample(Some([0.5, -0.25]), false),
                    [0.5 * gain, -0.25 * gain]
                );
            }
            assert_eq!(
                transport.sample(Some([-0.75, 0.625]), false),
                [-0.75, 0.625]
            );
            for _ in 0..=length {
                let out = transport.sample(None, true);
                assert!(out.iter().all(|s| s.is_finite()));
            }
            assert_eq!(transport.sample(None, true), [0., 0.]);
        }
    }
}
#[test]
fn invalid_pcm_ramp_configuration_is_refused_before_rendering() {
    assert!(Transport::with_ramp_ms(0, Arc::default(), 5).is_err());
    for ms in [101, u32::MAX] {
        assert!(Transport::with_ramp_ms(48000, Arc::default(), ms).is_err());
    }
}

#[test]
fn seek_resumes_after_ten_milliseconds_of_pcm_but_starvation_restores_the_full_reserve() {
    for rate in [8000, 48000, 192000] {
        let reset = Arc::new(Reset::default());
        let mut transport = Transport::new(rate, reset.clone());
        let full = rate as usize / 10;
        let quick = rate as usize / 100;
        assert!(!transport.ready(full - 1, false));
        assert!(transport.ready(full, false));
        let (_, mut consumer) = crate::ring::RingBuffer::<[f64; 2]>::new(full * 2);
        let consumed = AtomicU64::new(23);
        for _ in 0..=rate / 200 + 1 {
            transport.sample(None, true);
        }
        reset.requested.store(1, Ordering::Release);
        assert!(transport.flush(&mut consumer, &consumed));
        assert_eq!(reset.consumed.load(Ordering::Relaxed), 23);
        assert!(!transport.ready(quick - 1, false));
        assert!(
            transport.ready(quick, false),
            "seek should not wait for the full startup reserve"
        );
        transport.starved();
        assert!(transport.rebuffering());
        assert!(!transport.ready(full - 1, false));
        assert!(transport.ready(full, false));
    }
}
