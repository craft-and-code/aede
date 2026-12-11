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

#[test]
fn terminal_silence_extends_the_last_audio_deadline_without_delaying_an_empty_stream() {
    let ms = Duration::from_millis;
    let state = Quiescence::default();
    let silent = Rendered {
        audio: false,
        silent_tail: true,
    };
    state.observe(ms(1), silent, true, ms(5), ms(5));
    assert!(state.ready_after(ms(1), ms(270)));

    state.observe(
        ms(5),
        Rendered {
            audio: true,
            silent_tail: false,
        },
        false,
        ms(8),
        ms(5),
    );
    assert!(!state.ready_after(ms(288), ms(270)));
    state.observe(ms(10), silent, true, ms(8), ms(5));
    assert!(
        state.ready(ms(18)),
        "the ordinary pause deadline is unchanged"
    );
    assert!(!state.ready_after(ms(287), ms(270)));
    assert!(state.ready_after(ms(288), ms(270)));

    state.observe(
        ms(22),
        Rendered {
            audio: true,
            silent_tail: true,
        },
        true,
        ms(8),
        ms(5),
    );
    assert!(!state.ready_after(ms(304), ms(270)));
    assert!(state.ready_after(ms(305), ms(270)));
}
