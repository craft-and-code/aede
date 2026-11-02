use super::*;

#[test]
fn rendered_silence_cannot_skip_the_predicted_playback_of_the_previous_fade() {
    use std::time::Duration;
    let state = Quiescence::default();
    state.request();
    let ms = Duration::from_millis;
    state.observe(
        ms(5),
        Rendered {
            audio: true,
            silent_tail: true,
        },
        true,
        ms(8),
        ms(5),
    );
    assert!(!state.ready(ms(17)));
    assert!(state.ready(ms(18)));
    state.observe(
        ms(6),
        Rendered {
            audio: false,
            silent_tail: true,
        },
        true,
        ms(0),
        ms(1),
    );
    assert!(
        !state.ready(ms(17)),
        "a later zero-only callback cannot erase the older queued tail"
    );
    state.request();
    assert!(
        !state.ready(ms(19)),
        "a new pause needs its own callback observation"
    );
}

#[test]
fn unpaused_or_non_silent_callbacks_cannot_acknowledge_a_pause() {
    use std::time::Duration;
    let state = Quiescence::default();
    for (paused, silent_tail) in [(false, true), (true, false)] {
        state.observe(
            Duration::ZERO,
            Rendered {
                audio: false,
                silent_tail,
            },
            paused,
            Duration::ZERO,
            Duration::ZERO,
        );
        assert!(!state.ready(Duration::from_secs(1)));
    }
}

#[test]
fn unknown_driver_timing_keeps_a_conservative_host_allowance() {
    for delay in [Duration::ZERO, Duration::from_secs(11)] {
        let state = Quiescence::default();
        state.observe(
            Duration::from_millis(10),
            Rendered {
                audio: true,
                silent_tail: true,
            },
            true,
            delay,
            Duration::from_millis(5),
        );
        assert!(!state.ready(Duration::from_millis(114)));
        assert!(state.ready(Duration::from_millis(115)));
    }
}
