use super::*;

fn paths() -> Vec<PathBuf> {
    ["one.wav", "two.wav", "one.wav"]
        .map(PathBuf::from)
        .to_vec()
}

#[test]
fn the_driver_retains_playlist_occurrences_and_bypasses_repeat_one_on_next() {
    let paths = paths();
    let options = PlaybackOptions {
        repeat: Repeat::One,
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).expect("order");
    assert_eq!(order.current(), Some(0));
    assert_eq!(order.advance(PlaybackEnd::Natural, 5_000).unwrap(), Some(0));
    assert_eq!(order.advance(PlaybackEnd::Next, 5_000).unwrap(), Some(1));
    assert_eq!(
        order.advance(PlaybackEnd::Previous, 3_001).unwrap(),
        Some(1)
    );
    assert_eq!(
        order.advance(PlaybackEnd::Previous, 1_000).unwrap(),
        Some(0)
    );
}

#[test]
fn runtime_shuffle_preserves_played_prefix_current_track_and_all_remaining_entries() {
    let paths = paths();
    let mut order = PlaybackOrder::new(&paths, None, &PlaybackOptions::default()).unwrap();
    order.advance(PlaybackEnd::Natural, 1_000).unwrap();
    let mut clock = PlaybackClock::new();
    clock.shuffle = PlaybackShuffle::Random;
    clock.shuffle_revision = 1;
    order.sync(&clock, None, &paths).unwrap();
    assert_eq!(order.current(), Some(1));
    assert_eq!(&order.queue.order()[..2], [0, 1]);
    let mut occurrences = order.queue.order().to_vec();
    occurrences.sort_unstable();
    assert_eq!(occurrences, [0, 1, 2]);
    clock.shuffle = PlaybackShuffle::Off;
    clock.shuffle_revision = 2;
    order.sync(&clock, None, &paths).unwrap();
    assert_eq!(order.queue.order(), [0, 1, 2]);
}

#[test]
fn repeat_all_new_seed_and_previous_restore_the_actual_cycle() {
    let paths = paths();
    let options = PlaybackOptions {
        repeat: Repeat::All,
        shuffle: PlaybackShuffle::Random,
        seed: Some(42),
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let first = order.queue.order().to_vec();
    for _ in 0..paths.len() {
        order.advance(PlaybackEnd::Natural, 1_000).unwrap();
    }
    let second_first = order.current();
    assert_ne!(order.queue.seed(), Some(42));
    assert_eq!(
        order.advance(PlaybackEnd::Previous, 1_000).unwrap(),
        first.last().copied()
    );
    assert_eq!(
        order.advance(PlaybackEnd::Next, 1_000).unwrap(),
        second_first
    );
}

#[test]
fn explicit_smart_mode_without_catalog_fails_before_any_audio_is_opened() {
    let options = PlaybackOptions {
        shuffle: PlaybackShuffle::Smart,
        ..Default::default()
    };
    assert!(PlaybackOrder::new(&paths(), None, &options).is_err());
}

#[test]
fn interrupting_preparation_of_a_new_cycle_returns_to_the_active_cycle() {
    let paths = paths();
    let options = PlaybackOptions {
        repeat: Repeat::All,
        shuffle: PlaybackShuffle::Random,
        seed: Some(42),
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let old_last = *order.queue.order().last().unwrap();
    for _ in 0..paths.len() {
        order.advance(PlaybackEnd::Natural, 1_000).unwrap();
    }
    let next_first = order.current();
    let next_seed = order.queue.seed();
    order.focus(old_last).unwrap();
    assert_eq!(order.queue.seed(), Some(42));
    assert_eq!(order.advance(PlaybackEnd::Next, 1_000).unwrap(), next_first);
    assert_eq!(order.queue.seed(), next_seed);
}

#[test]
fn shuffle_change_and_previous_resolve_the_active_cycle_without_a_native_cursor() {
    let paths = paths();
    let options = PlaybackOptions {
        repeat: Repeat::All,
        shuffle: PlaybackShuffle::Random,
        seed: Some(42),
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let original = order.queue.order().to_vec();
    let active = *original.last().unwrap();
    for _ in 0..paths.len() {
        order.advance(PlaybackEnd::Natural, 1_000).unwrap();
    }
    let mut clock = PlaybackClock::new();
    clock.repeat = Repeat::All;
    clock.shuffle = PlaybackShuffle::Off;
    clock.shuffle_revision = 1;

    order
        .sync_for_command(&clock, None, &paths, active, None)
        .unwrap();
    assert_eq!(order.current(), Some(active));
    assert_eq!(order.queue.order(), original);
    assert_eq!(order.queue.seed(), None);
    assert_eq!(
        order.advance(PlaybackEnd::Previous, 1_000).unwrap(),
        Some(original[original.len() - 2])
    );
}

#[test]
fn m3_audit_order_checkpoints_share_a_cycle_and_repeat_one_visits() {
    let paths = paths();
    let options = PlaybackOptions {
        repeat: Repeat::All,
        shuffle: PlaybackShuffle::Random,
        seed: Some(42),
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let checkpoint = order.checkpoint();
    order.advance(PlaybackEnd::Natural, 1000).unwrap();
    order.activated();
    assert!(Arc::ptr_eq(&checkpoint, &order.checkpoint()));
    let mut clock = PlaybackClock::new();
    clock.shuffle = PlaybackShuffle::Random;
    clock.repeat = Repeat::One;
    order.sync(&clock, None, &paths).unwrap();
    let repeated = order.current();
    for _ in 0..4 {
        assert_eq!(order.advance(PlaybackEnd::Natural, 1000).unwrap(), repeated);
        order.activated();
        assert!(Arc::ptr_eq(&checkpoint, &order.checkpoint()));
    }
    clock.repeat = Repeat::All;
    order.sync(&clock, None, &paths).unwrap();
    order.advance(PlaybackEnd::Natural, 1000).unwrap();
    order.activated();
    assert!(Arc::ptr_eq(&checkpoint, &order.checkpoint()));
    order.advance(PlaybackEnd::Natural, 1000).unwrap();
    order.activated();
    assert!(!Arc::ptr_eq(&checkpoint, &order.checkpoint()));
}

#[test]
fn m3_audit_order_checkpoint_restores_the_heard_shuffled_cycle_and_its_neighbors() {
    let paths = paths();
    let options = PlaybackOptions {
        repeat: Repeat::All,
        shuffle: PlaybackShuffle::Random,
        seed: Some(42),
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let checkpoint = order.checkpoint();
    let first = order.queue.order().to_vec();
    for _ in 1..paths.len() {
        order.advance(PlaybackEnd::Natural, 1000).unwrap();
        order.activated();
    }
    assert!(Arc::ptr_eq(&checkpoint, &order.checkpoint()));
    order.advance(PlaybackEnd::Natural, 1000).unwrap();
    order.activated();
    let forward = order.queue.order().to_vec();
    let forward_seed = order.queue.seed();
    for _ in 0..paths.len() * 3 {
        order.advance(PlaybackEnd::Natural, 1000).unwrap();
        order.activated();
    }
    assert_ne!(order.queue.seed(), Some(42));
    let heard = *first.last().unwrap();
    order
        .restore_checkpoint(&checkpoint, heard, None, &paths)
        .unwrap();
    assert_eq!(order.current(), Some(heard));
    assert_eq!(order.queue.order(), first);
    assert_eq!(order.queue.seed(), Some(42));
    assert!(!order.preparing_advance);
    assert_eq!(order.last_active, Some(heard));
    assert_eq!(
        order.advance(PlaybackEnd::Previous, 1000).unwrap(),
        Some(first[first.len() - 2])
    );
    assert_eq!(order.advance(PlaybackEnd::Next, 1000).unwrap(), Some(heard));
    assert_eq!(
        order.advance(PlaybackEnd::Next, 1000).unwrap(),
        Some(forward[0])
    );
    assert_eq!(order.queue.order(), forward);
    assert_eq!(order.queue.seed(), forward_seed);
    assert_eq!(
        order.advance(PlaybackEnd::Previous, 1000).unwrap(),
        Some(heard)
    );
    assert_eq!(
        order.advance(PlaybackEnd::Next, 1000).unwrap(),
        Some(forward[0])
    );
    assert_eq!(order.queue.seed(), forward_seed);
}

#[test]
fn m3_audit_order_checkpoint_preserves_newer_shuffle_and_repeat_intentions() {
    let paths: Vec<_> = (0..6)
        .map(|index| PathBuf::from(format!("{index}.wav")))
        .collect();
    let options = PlaybackOptions {
        repeat: Repeat::All,
        shuffle: PlaybackShuffle::Random,
        seed: Some(42),
        ..Default::default()
    };
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let checkpoint = order.checkpoint();
    let first = order.queue.order().to_vec();
    let heard = first[1];
    for _ in 0..paths.len() {
        order.advance(PlaybackEnd::Natural, 1000).unwrap();
        order.activated();
    }
    let mut clock = PlaybackClock::new();
    clock.repeat = Repeat::All;
    clock.shuffle = PlaybackShuffle::Off;
    clock.shuffle_revision = 1;
    order.sync(&clock, None, &paths).unwrap();
    clock.shuffle = PlaybackShuffle::Random;
    clock.shuffle_revision = 2;
    order.sync(&clock, None, &paths).unwrap();
    let chosen_seed = order.seed;
    for _ in 0..paths.len() * 2 {
        order.advance(PlaybackEnd::Natural, 1000).unwrap();
        order.activated();
    }
    assert_ne!(order.seed, chosen_seed);
    clock.repeat = Repeat::One;
    order.sync(&clock, None, &paths).unwrap();
    order
        .restore_checkpoint(&checkpoint, heard, None, &paths)
        .unwrap();
    let prefix = &first[..2];
    let shuffled = Queue::new((0..paths.len() as Id).collect(), Some(chosen_seed));
    let expected: Vec<_> = prefix
        .iter()
        .copied()
        .chain(
            shuffled
                .order()
                .iter()
                .copied()
                .filter(|index| !prefix.contains(index)),
        )
        .collect();
    assert_eq!(order.queue.order(), expected);
    assert_eq!(order.current(), Some(heard));
    assert_eq!(order.mode, PlaybackShuffle::Random);
    assert_eq!(order.revision, 2);
    assert_eq!(order.seed, chosen_seed);
    assert_eq!(order.queue.repeat(), Repeat::One);

    let current = order.checkpoint();
    clock.repeat = Repeat::Off;
    order.sync(&clock, None, &paths).unwrap();
    order.advance(PlaybackEnd::Natural, 1000).unwrap();
    order
        .restore_checkpoint(&current, heard, None, &paths)
        .unwrap();
    assert_eq!(order.queue.repeat(), Repeat::Off);
    assert_eq!(order.revision, 2);
    assert_eq!(order.seed, chosen_seed);

    clock.shuffle = PlaybackShuffle::Off;
    clock.shuffle_revision = 3;
    order.sync(&clock, None, &paths).unwrap();
    order
        .restore_checkpoint(&checkpoint, heard, None, &paths)
        .unwrap();
    let expected: Vec<_> = prefix
        .iter()
        .copied()
        .chain((0..paths.len()).filter(|index| !prefix.contains(index)))
        .collect();
    assert_eq!(order.queue.order(), expected);
    assert_eq!(order.mode, PlaybackShuffle::Off);
    assert_eq!(order.revision, 3);
    assert_eq!(order.queue.seed(), None);
    assert_eq!(order.queue.repeat(), Repeat::Off);
}
