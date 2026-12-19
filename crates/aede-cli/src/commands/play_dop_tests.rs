use super::*;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

struct State {
    position: u64,
    length: u64,
    delivered: u64,
    paused: bool,
    completed: bool,
    error: Option<String>,
    cleanup_error: bool,
    closed: usize,
}
struct Mock(Rc<RefCell<State>>);
const RATE: u32 = 2_822_400;

#[test]
fn m3_audit_dop_zero_duration_visits_preserve_local_history_and_counts() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede_dop_zero_history_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let args = Args::parse([
        "play".to_owned(),
        "--data".to_owned(),
        directory.to_str().unwrap().to_owned(),
    ]);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/tone.dsf")
        .canonicalize()
        .unwrap();
    let reference = EntityRef::new(EntityKind::Track, source.to_str().unwrap());
    let personal_path = user::user_path(&directory);
    let mut retained = user::UserData::default();
    retained.entry(LOCAL_USER, &reference, 10).note = Some("Retained note".into());
    retained.record_play(Play {
        owner: "other-owner".into(),
        track: reference.clone(),
        at: 11,
        ms_played: 2000,
        position_ms: None,
        completed: true,
    });
    user::save(&retained, &personal_path).unwrap();

    let mut played = mock(0, 1);
    played.0.borrow_mut().advance(u64::from(RATE));
    let (visit, end) = drive(
        &mut played,
        &mut PlaybackClock::new(),
        0,
        || Ok(None),
        || panic!("the completed source must not wait"),
    );
    assert_eq!(end.unwrap(), PlaybackEnd::Natural);
    assert_eq!(visit.played_ms, 1000);
    assert!(visit.completed);
    record_play_selected(&args, &source, None, 12, visit.played_ms, visit.completed).unwrap();
    let before = std::fs::read(&personal_path).unwrap();
    let data = user::load(&personal_path).unwrap().unwrap();
    assert_eq!(data.play_count(LOCAL_USER, &reference), 1);
    assert_eq!(data.play_count("other-owner", &reference), 1);
    assert_eq!(data.plays.len(), 2);

    let (visit, end) = drive(
        &mut mock(0, 1),
        &mut PlaybackClock::new(),
        0,
        || Ok(Some(Action::Stop)),
        || panic!("Stop must not wait for the output"),
    );
    assert_eq!(end.unwrap(), PlaybackEnd::Stop);
    // The final in-flight callback contributes 16 bits, still below one millisecond.
    assert_eq!(visit.played_ms, 0);
    assert!(!visit.completed);
    record_play_selected(&args, &source, None, 13, visit.played_ms, visit.completed).unwrap();
    let after = std::fs::read(&personal_path).unwrap();
    let data = user::load(&personal_path).unwrap().unwrap();
    let counts = (
        data.play_count(LOCAL_USER, &reference),
        data.play_count("other-owner", &reference),
        data.plays.len(),
    );
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(counts, (1, 1, 2), "a submillisecond visit is not a listen");
    assert_eq!(
        after, before,
        "a zero-duration visit must not rewrite private data"
    );
}

#[test]
fn dop_stop_and_selection_end_never_authorize_another_native_visit() {
    let paths = [PathBuf::from("original.dsf")];
    for end in [PlaybackEnd::Stop, PlaybackEnd::Next, PlaybackEnd::Natural] {
        let mut order = PlaybackOrder::new(&paths, None, &Default::default()).unwrap();
        assert!(
            !advance_selection(&mut order, &PlaybackClock::new(), None, &paths, end, 1000,)
                .unwrap(),
            "{end:?} must end this selection"
        );
        if end == PlaybackEnd::Stop {
            assert_eq!(
                order.current(),
                Some(0),
                "the presentation cursor is retained"
            );
        }
    }
}

#[test]
fn dop_natural_repeat_and_a_real_successor_still_authorize_playback() {
    let paths = [PathBuf::from("first.dsf"), PathBuf::from("second.dsf")];
    let mut order = PlaybackOrder::new(&paths, None, &Default::default()).unwrap();
    let mut clock = PlaybackClock::new();
    assert!(advance_selection(&mut order, &clock, None, &paths, PlaybackEnd::Next, 0).unwrap());
    assert_eq!(order.current(), Some(1));
    for repeat in [Repeat::One, Repeat::All] {
        clock.repeat = repeat;
        assert!(
            advance_selection(&mut order, &clock, None, &paths, PlaybackEnd::Natural, 1000)
                .unwrap()
        );
        assert_eq!(
            order.current(),
            Some(if repeat == Repeat::One { 1 } else { 0 })
        );
    }
}

#[test]
fn queued_dop_controls_precede_admission_and_keep_pause_across_a_manual_skip() {
    let mut clock = PlaybackClock::new();
    let mut seek = 2000;
    let mut paused = false;
    let mut keys = VecDeque::from([Some(Action::Pause), Some(Action::Next)]);
    let mut waiting = Vec::new();
    let end = before_open(&mut clock, &mut seek, &mut paused, |blocked| {
        waiting.push(blocked);
        Ok(keys.pop_front().flatten())
    })
    .unwrap();
    assert_eq!(end, Some(PlaybackEnd::Next));
    assert_eq!(waiting, [false, true]);
    assert!(paused);

    let mut keys = VecDeque::from([
        Some(Action::CycleRepeat),
        Some(Action::CycleShuffle),
        Some(Action::SeekRelative(-10_000)),
        Some(Action::Pause),
        None,
    ]);
    waiting.clear();
    let end = before_open(&mut clock, &mut seek, &mut paused, |blocked| {
        waiting.push(blocked);
        Ok(keys.pop_front().flatten())
    })
    .unwrap();
    assert_eq!(end, None);
    assert_eq!(waiting, [true, true, true, true, false]);
    assert!(!paused);
    assert_eq!(seek, 0);
    assert_eq!(clock.repeat, Repeat::One);
    assert_eq!(clock.shuffle, crate::args::PlaybackShuffle::Random);
}

#[test]
fn pending_dop_seek_saturates_and_keyboard_errors_refuse_admission() {
    let mut clock = PlaybackClock::new();
    let mut seek = u64::MAX - 100;
    let mut paused = false;
    let mut keys = VecDeque::from([Some(Action::SeekRelative(10_000)), None]);
    assert_eq!(
        before_open(&mut clock, &mut seek, &mut paused, |_| {
            Ok(keys.pop_front().flatten())
        })
        .unwrap(),
        None
    );
    assert_eq!(seek, u64::MAX);
    assert!(
        before_open(&mut clock, &mut seek, &mut paused, |_| {
            Err(std::io::Error::other("keyboard retired"))
        })
        .is_err()
    );
}

#[test]
fn paused_dop_preparation_releases_a_closed_keyboard_without_spinning() {
    let mut waiting = Vec::new();
    let mut paused = true;
    let end = before_open(&mut PlaybackClock::new(), &mut 0, &mut paused, |blocked| {
        waiting.push(blocked);
        Ok(None)
    })
    .unwrap();
    assert_eq!(end, None);
    assert_eq!(waiting, [true, false]);
    assert!(!paused);
}

impl State {
    fn advance(&mut self, samples: u64) {
        if !self.paused && self.error.is_none() {
            let count = samples.min(self.length - self.position);
            self.position += count;
            self.delivered += count;
            self.completed = self.position == self.length;
        }
    }
}
impl Transport for Mock {
    fn snapshot(&self) -> Progress {
        let state = self.0.borrow();
        Progress {
            position: state.position,
            rate: RATE,
            length: state.length,
            paused: state.paused,
            completed: state.completed,
            error: state.error.clone(),
        }
    }
    fn pause(&self) {
        self.0.borrow_mut().paused = true;
    }
    fn resume(&self) {
        self.0.borrow_mut().paused = false;
    }
    fn seek(&mut self, frame: u64) -> Result<Progress, String> {
        self.0.borrow_mut().advance(16); // final in-flight callback on old route
        let previous = self.snapshot();
        let mut state = self.0.borrow_mut();
        state.position = (frame * 16).min(state.length);
        state.completed = state.position == state.length;
        Ok(previous)
    }
    fn close(&mut self) -> Result<(), String> {
        let mut state = self.0.borrow_mut();
        state.advance(16);
        state.closed += 1;
        if state.cleanup_error {
            Err("DAC restoration failed".into())
        } else {
            Ok(())
        }
    }
}
fn mock(position: u64, seconds: u64) -> Mock {
    Mock(Rc::new(RefCell::new(State {
        position,
        length: u64::from(RATE) * seconds,
        delivered: 0,
        paused: false,
        completed: false,
        error: None,
        cleanup_error: false,
        closed: 0,
    })))
}

#[test]
fn controls_arriving_during_native_open_retire_before_any_programme_or_visit() {
    for (action, end) in [
        (Action::Stop, PlaybackEnd::Stop),
        (Action::Next, PlaybackEnd::Next),
        (Action::Previous, PlaybackEnd::Previous),
    ] {
        let player = mock(0, 1);
        let state = player.0.clone();
        let keys = Rc::new(RefCell::new(VecDeque::new()));
        let during_open = keys.clone();
        let result = prepare(
            &mut PlaybackClock::new(),
            0,
            &mut false,
            |_, held| {
                if held {
                    player.pause();
                }
                during_open.borrow_mut().push_back(action);
                player.0.borrow_mut().advance(u64::from(RATE) / 10);
                Ok(player)
            },
            || Ok(keys.borrow_mut().pop_front()),
            || panic!("pending control should retire immediately"),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        assert!(matches!(result, Prepared::Control(value) if value == end));
        assert_eq!(state.borrow().delivered, 0);
        assert_eq!(state.borrow().closed, 1);
    }
}

#[test]
fn pause_arriving_during_open_holds_programme_until_the_next_toggle() {
    let player = mock(0, 1);
    let state = player.0.clone();
    let mut keys = VecDeque::from([Some(Action::Pause), None, Some(Action::Pause), None]);
    let mut waits = 0;
    let mut paused = false;
    let prepared = prepare(
        &mut PlaybackClock::new(),
        0,
        &mut paused,
        |_, held| {
            assert!(held);
            player.pause();
            Ok(player)
        },
        || Ok(keys.pop_front().flatten()),
        || {
            waits += 1;
            state.borrow_mut().advance(u64::from(RATE));
        },
    )
    .unwrap();
    let Prepared::Ready { mut player, .. } = prepared else {
        panic!("unexpected retirement")
    };
    assert_eq!(waits, 1);
    assert!(!paused);
    assert_eq!(state.borrow().delivered, 0);
    assert!(!state.borrow().paused);
    player.close().unwrap();
}

#[test]
fn held_preparation_rechecks_controls_after_seek_and_clamps_each_relative_target() {
    let player = mock(0, 10);
    let state = player.0.clone();
    let mut keys = VecDeque::from([
        Some(Action::SeekRelative(20_000)),
        Some(Action::SeekRelative(-1000)),
        None,
    ]);
    let prepared = prepare(
        &mut PlaybackClock::new(),
        0,
        &mut false,
        |_, held| {
            assert!(held);
            player.pause();
            Ok(player)
        },
        || Ok(keys.pop_front().flatten()),
        || panic!("ready route should not wait"),
    )
    .unwrap();
    let Prepared::Ready {
        mut player,
        start_sample,
    } = prepared
    else {
        panic!("unexpected retirement")
    };
    assert_eq!(
        start_sample,
        9 * u64::from(RATE),
        "backward seek starts from the clamped end"
    );
    assert_eq!(state.borrow().position, start_sample);
    assert_eq!(state.borrow().delivered, 0);
    // The held seek prefix is not counted as listening when drive starts.
    let (visit, end) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        start_sample,
        || Ok(Some(Action::Stop)),
        || panic!("stopped"),
    );
    assert_eq!(end.unwrap(), PlaybackEnd::Stop);
    assert_eq!(visit.played_ms, 0);
    assert!(!visit.completed);
}

#[test]
fn paused_preparation_observes_route_faults_and_keeps_cleanup_failures() {
    let player = mock(0, 1);
    let state = player.0.clone();
    let mut first = true;
    let result = prepare(
        &mut PlaybackClock::new(),
        0,
        &mut false,
        |_, _| {
            player.pause();
            Ok(player)
        },
        || {
            let action = first.then_some(Action::Pause);
            first = false;
            Ok(action)
        },
        || {
            let mut state = state.borrow_mut();
            state.error = Some("route disappeared".into());
            state.cleanup_error = true;
        },
    );
    assert_eq!(
        result.err().unwrap(),
        "route disappeared; DAC restoration failed"
    );
    assert_eq!(state.borrow().delivered, 0);
    assert_eq!(state.borrow().closed, 1);
}

#[test]
fn input_failure_during_open_retires_the_held_route_and_reports_restoration() {
    let player = mock(0, 1);
    let state = player.0.clone();
    state.borrow_mut().cleanup_error = true;
    let result = prepare(
        &mut PlaybackClock::new(),
        0,
        &mut false,
        |_, _| {
            player.pause();
            Ok(player)
        },
        || Err(std::io::Error::other("keyboard failed")),
        || panic!("input failed"),
    );
    assert_eq!(
        result.err().unwrap(),
        "keyboard failed; DAC restoration failed"
    );
    assert_eq!(state.borrow().delivered, 0);
    assert_eq!(state.borrow().closed, 1);
}

struct DuringSeek {
    player: Mock,
    keys: Rc<RefCell<VecDeque<Action>>>,
    action: Option<Action>,
}
impl Transport for DuringSeek {
    fn snapshot(&self) -> Progress {
        self.player.snapshot()
    }
    fn pause(&self) {
        self.player.pause();
    }
    fn resume(&self) {
        self.player.resume();
    }
    fn close(&mut self) -> Result<(), String> {
        self.player.close()
    }
    fn seek(&mut self, frame: u64) -> Result<Progress, String> {
        let old = self.player.seek(frame)?;
        if let Some(action) = self.action.take() {
            self.keys.borrow_mut().push_back(action);
        }
        // A callback runs on the replacement before native seek returns.
        self.player.0.borrow_mut().advance(u64::from(RATE) / 10);
        Ok(old)
    }
}

#[test]
fn controls_arriving_during_runtime_seek_retire_a_silent_replacement() {
    for (action, end) in [
        (Action::Stop, PlaybackEnd::Stop),
        (Action::Next, PlaybackEnd::Next),
        (Action::Previous, PlaybackEnd::Previous),
    ] {
        let player = mock(0, 10);
        let state = player.0.clone();
        let keys = Rc::new(RefCell::new(VecDeque::from([Action::SeekRelative(1000)])));
        let mut player = DuringSeek {
            player,
            keys: keys.clone(),
            action: Some(action),
        };
        let (visit, result) = drive(
            &mut player,
            &mut PlaybackClock::new(),
            0,
            || Ok(keys.borrow_mut().pop_front()),
            || panic!("pending control should retire immediately"),
        );
        assert_eq!(result.unwrap(), end);
        assert!(
            state.borrow().delivered <= 16,
            "replacement emitted programme during native seek"
        );
        assert_eq!(visit.played_ms, 0);
        assert!(!visit.completed);
        assert!(
            !visit.paused,
            "the temporary hold must not pause the next selection"
        );
        assert_eq!(state.borrow().closed, 1);
    }
}

#[test]
fn pause_received_during_seek_is_preserved_when_skipping_the_held_replacement() {
    let player = mock(0, 10);
    let state = player.0.clone();
    let keys = Rc::new(RefCell::new(VecDeque::from([Action::SeekRelative(1000)])));
    let mut player = DuringSeek {
        player,
        keys: keys.clone(),
        action: Some(Action::Pause),
    };
    let (visit, result) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        0,
        || Ok(keys.borrow_mut().pop_front()),
        || {
            assert!(state.borrow().paused);
            state.borrow_mut().advance(u64::from(RATE));
            keys.borrow_mut().push_back(Action::Next);
        },
    );
    assert_eq!(result.unwrap(), PlaybackEnd::Next);
    assert!(visit.paused);
    assert_eq!(state.borrow().delivered, 0);
    assert_eq!(visit.played_ms, 0);
}

#[test]
fn another_seek_received_during_preparation_does_not_enter_listening_history() {
    let player = mock(0, 10);
    let state = player.0.clone();
    let keys = Rc::new(RefCell::new(VecDeque::from([Action::SeekRelative(1000)])));
    let mut player = DuringSeek {
        player,
        keys: keys.clone(),
        action: Some(Action::SeekRelative(2000)),
    };
    let (visit, result) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        0,
        || Ok(keys.borrow_mut().pop_front()),
        || {
            assert_eq!(state.borrow().position, 3 * u64::from(RATE));
            assert_eq!(state.borrow().delivered, 0);
            state.borrow_mut().advance(u64::from(RATE));
            keys.borrow_mut().push_back(Action::Stop);
        },
    );
    assert_eq!(result.unwrap(), PlaybackEnd::Stop);
    assert_eq!(visit.played_ms, 1000);
    assert_eq!(visit.position_ms, 4000);
    assert!(!visit.completed);
    assert!(!visit.paused);
}

#[test]
fn relative_dop_seeks_preserve_the_fractional_source_cursor_across_admission() {
    let player = mock(0, 10);
    player.0.borrow_mut().advance(32);
    let state = player.0.clone();
    let keys = Rc::new(RefCell::new(VecDeque::from([Action::SeekRelative(1000)])));
    let mut player = DuringSeek {
        player,
        keys: keys.clone(),
        action: Some(Action::SeekRelative(2000)),
    };
    let (visit, result) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        0,
        || Ok(keys.borrow_mut().pop_front()),
        || {
            assert_eq!(state.borrow().position, 3 * u64::from(RATE) + 32);
            state.borrow_mut().advance(2752);
            keys.borrow_mut().push_back(Action::Stop);
        },
    );
    assert_eq!(result.unwrap(), PlaybackEnd::Stop);
    assert_eq!(state.borrow().delivered, 2800);
    assert_eq!(visit.played_ms, 0);
    assert!(!visit.completed);
}

#[test]
fn relative_dop_seek_to_partial_end_stops_before_replaying_the_final_word() {
    // At 2.8224 MHz, a one-millisecond move covers 2,822.4 source bits.
    let source = Progress {
        position: 0,
        rate: RATE,
        length: 2822,
        paused: true,
        completed: false,
        error: None,
    };
    assert_eq!(relative_seek_frame(&source, 1), 177);
    assert_eq!(relative_seek_frame(&source, i64::MAX), 177);
    assert_eq!(relative_seek_frame(&source, i64::MIN), 0);
}

#[test]
fn natural_dop_history_uses_consumed_original_bits_and_confirmed_close() {
    let mut player = mock(0, 1);
    let state = player.0.clone();
    let (visit, end) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        0,
        || Ok(None),
        || state.borrow_mut().advance(u64::from(RATE) / 10),
    );
    assert_eq!(end.unwrap(), PlaybackEnd::Natural);
    assert_eq!(visit.played_ms, 1000);
    assert_eq!(visit.position_ms, 1000);
    assert!(visit.completed);
    assert_eq!(state.borrow().closed, 1);
}

#[test]
fn initial_and_runtime_seeks_exclude_skipped_bits_and_retain_pause() {
    let mut player = mock(u64::from(RATE) * 2, 10);
    player.0.borrow_mut().advance(16); // callback before the CLI starts polling
    let state = player.0.clone();
    let mut actions = VecDeque::from([
        Some(Action::Pause),
        Some(Action::SeekRelative(1000)),
        None,
        Some(Action::Pause),
        None,
        Some(Action::SeekRelative(-1000)),
        None,
        Some(Action::Stop),
    ]);
    let (visit, end) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        2 * u64::from(RATE),
        || Ok(actions.pop_front().flatten()),
        || state.borrow_mut().advance(u64::from(RATE) / 10),
    );
    assert_eq!(end.unwrap(), PlaybackEnd::Stop);
    assert!(!visit.completed);
    assert_eq!(
        visit.played_ms,
        milliseconds(u128::from(state.borrow().delivered), RATE)
    );
    assert_eq!(
        visit.position_ms,
        milliseconds(u128::from(state.borrow().position), RATE)
    );
    assert_eq!(state.borrow().closed, 1);
}

#[test]
fn next_previous_and_stop_keep_final_callback_counts_without_completion() {
    for (action, expected) in [
        (Action::Next, PlaybackEnd::Next),
        (Action::Previous, PlaybackEnd::Previous),
        (Action::Stop, PlaybackEnd::Stop),
    ] {
        let mut player = mock(0, 10);
        player.0.borrow_mut().advance(u64::from(RATE));
        let (visit, end) = drive(
            &mut player,
            &mut PlaybackClock::new(),
            0,
            || Ok(Some(action)),
            || panic!("transport should have stopped"),
        );
        assert_eq!(end.unwrap(), expected);
        assert_eq!(visit.played_ms, 1000);
        assert!(!visit.completed);
        assert_eq!(player.0.borrow().closed, 1);
    }
}

#[test]
fn paused_route_faults_remain_observable_without_waiting_for_a_keyboard_action() {
    let mut player = mock(0, 1);
    player.pause();
    let state = player.0.clone();
    let (visit, end) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        0,
        || Ok(None),
        || {
            state.borrow_mut().error = Some("route disappeared".into());
        },
    );
    assert!(end.unwrap_err().to_string().contains("route disappeared"));
    assert_eq!(visit.played_ms, 0);
    assert!(!visit.completed);
    assert_eq!(state.borrow().closed, 1);
}

#[test]
fn failed_restoration_cannot_publish_a_complete_dop_listen() {
    let mut player = mock(0, 1);
    player.0.borrow_mut().advance(u64::from(RATE));
    player.0.borrow_mut().cleanup_error = true;
    let (visit, end) = drive(
        &mut player,
        &mut PlaybackClock::new(),
        0,
        || Ok(None),
        || {},
    );
    assert!(end.unwrap_err().to_string().contains("restoration failed"));
    assert!(!visit.completed);
    assert_eq!(visit.played_ms, 1000);
}
