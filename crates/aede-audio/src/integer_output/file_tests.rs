use super::super::super::test_support::{Record, factory};
use super::*;
fn controls(seek: u64) -> Controls {
    Controls {
        accepting: AtomicBool::new(true),
        cancel: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        seek: AtomicU64::new(seek),
        state: Mutex::new(FileSnapshot {
            output: Snapshot {
                supplied_frames: 0,
                consumed_frames: 0,
                queued_frames: 0,
                admitted: false,
                completed: false,
                stopped: false,
                error: None,
            },
            position_frames: 0,
            epoch: 0,
            source_integrity: None,
        }),
    }
}
#[test]
fn local_file_and_seek_suffix_use_the_shared_native_queue_without_losing_32_bit_values() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/integer32/pcm32-2ch.wav");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[36..40], b"data");
    let expected = &bytes[44..];
    for seek in [u64::MAX, 31] {
        let reader = IntegerFileDecoder::open(&path).unwrap();
        let info = Info {
            format: reader.format(),
            total_frames: reader.total_frames(),
        };
        assert_eq!(info.total_frames, Some((expected.len() / 8) as u64));
        drop(reader);
        let record = Arc::new(Record::default());
        let settings = Settings {
            buffer_ms: 250,
            prefill_ms: 2,
        };
        let f = factory(record.clone(), settings);
        let ctl = controls(seek);
        let identity = Identity::capture(&path).unwrap();
        run_with(
            Visit {
                path: &path,
                device: "fixture",
                settings,
                info,
                identity,
            },
            &ctl,
            &|| Ok(()),
            &|fmt, _, s| StreamOutput::with_factory(fmt, s, f.clone()),
        )
        .unwrap();
        let offset = if seek == u64::MAX {
            0
        } else {
            seek as usize * 8
        };
        assert_eq!(*record.bytes.lock().unwrap(), expected[offset..]);
        assert_eq!(record.opened.load(Ordering::SeqCst), 1);
        assert_eq!(record.closed.load(Ordering::SeqCst), 1);
        let snapshot = ctl.state.lock().unwrap();
        assert!(snapshot.output.completed);
        assert_eq!(snapshot.position_frames, info.total_frames.unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}
#[test]
fn a_source_changed_during_seek_is_refused_before_opening_the_native_visit() {
    use std::cell::Cell;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/integer32/pcm32-2ch.wav");
    let wave = crate::test_support::Wave::new(&[], 2);
    std::fs::copy(fixture, &wave.0).unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&wave.0)
        .unwrap();
    let length = file.metadata().unwrap().len();
    let reader = IntegerFileDecoder::open(&wave.0).unwrap();
    let info = Info {
        format: reader.format(),
        total_frames: reader.total_frames(),
    };
    drop(reader);
    let identity = Identity::capture(&wave.0).unwrap();
    let ctl = controls(31);
    let checks = Cell::new(0);
    let open_calls = Cell::new(0);
    let result = run_with(
        Visit {
            path: &wave.0,
            device: "fixture",
            settings: Settings::default(),
            info,
            identity,
        },
        &ctl,
        &|| {
            let check = checks.get();
            checks.set(check + 1);
            if check == 1 {
                file.set_len(length + 1).unwrap();
            }
            Ok(())
        },
        &|_, _, _| {
            open_calls.set(open_calls.get() + 1);
            Err("native output must not open for the changed source".into())
        },
    );
    assert!(matches!(result, Err(error) if error.contains("Audio source changed")));
    assert_eq!(open_calls.get(), 0);
    assert_eq!(ctl.state.lock().unwrap().output.supplied_frames, 0);
}

#[test]
fn an_owner_retired_during_native_preparation_never_admits_programme_frames() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/integer32/pcm32-2ch.wav");
    let reader = IntegerFileDecoder::open(&path).unwrap();
    let info = Info {
        format: reader.format(),
        total_frames: reader.total_frames(),
    };
    drop(reader);
    let record = Arc::new(Record::default());
    record.retire_on_open.store(true, Ordering::Release);
    let settings = Settings {
        buffer_ms: 250,
        prefill_ms: 2,
    };
    let f = factory(record.clone(), settings);
    let ctl = controls(u64::MAX);
    let identity = Identity::capture(&path).unwrap();
    let result = run_with(
        Visit {
            path: &path,
            device: "fixture",
            settings,
            info,
            identity,
        },
        &ctl,
        &|| {
            if record.retired.load(Ordering::Acquire) {
                Err("owner retired".into())
            } else {
                Ok(())
            }
        },
        &|fmt, _, s| StreamOutput::with_factory(fmt, s, f.clone()),
    );
    assert!(result.is_err());
    assert_eq!(record.opened.load(Ordering::SeqCst), 1);
    assert_eq!(record.closed.load(Ordering::SeqCst), 1);
    assert!(record.bytes.lock().unwrap().is_empty());
    assert!(!ctl.state.lock().unwrap().output.completed);
}

#[test]
fn an_accepted_seek_cannot_inherit_completion_or_be_lost_to_terminal_retirement() {
    let ctl = Arc::new(controls(u64::MAX));
    ctl.state.lock().unwrap().output.completed = true;
    let other = ctl.clone();
    let worker = std::thread::spawn(move || {
        while !other.cancel.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    });
    let mut player = super::super::FilePlayer {
        info: Info {
            format: IntegerPcmFormat::new(8000, crate::dsp::ChannelLayout::STEREO, 32).unwrap(),
            total_frames: Some(100),
        },
        controls: ctl.clone(),
        worker: Some(worker),
        close_error: None,
    };
    player.seek_frame(31).unwrap();
    assert!(!player.snapshot().unwrap().output.completed);
    assert!(!try_complete(&ctl).unwrap());
    assert!(ctl.accepting.load(Ordering::Acquire));
    assert_eq!(ctl.seek.swap(u64::MAX, Ordering::AcqRel), 31);
    assert!(try_complete(&ctl).unwrap());
    assert!(player.seek_frame(32).is_err());
    assert_eq!(ctl.seek.load(Ordering::Acquire), u64::MAX);
    player.close().unwrap();
    assert!(player.snapshot().unwrap().output.stopped);
}

#[test]
fn closing_a_file_player_keeps_the_first_native_retirement_error() {
    let ctl = Arc::new(controls(u64::MAX));
    let other = ctl.clone();
    let worker = std::thread::spawn(move || {
        while !other.cancel.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("device restoration failed".to_owned())
    });
    let mut player = super::super::FilePlayer {
        info: Info {
            format: IntegerPcmFormat::new(8000, crate::dsp::ChannelLayout::STEREO, 32).unwrap(),
            total_frames: Some(100),
        },
        controls: ctl,
        worker: Some(worker),
        close_error: None,
    };

    let first = player.close().unwrap_err();
    assert_eq!(first, "device restoration failed");
    let snapshot = player.snapshot().unwrap();
    assert!(snapshot.output.stopped);
    assert!(!snapshot.output.completed);
    assert_eq!(snapshot.output.error.as_deref(), Some(first.as_str()));
    assert_eq!(player.close().unwrap_err(), first);
}
