use std::io;

use super::*;

#[test]
fn image_member_labels_stay_on_one_line_and_have_a_filename_fallback() {
    let path = "album/02 Piano\tsolo.flac";
    assert_eq!(
        playback_member_label(Some("Piano\nsolo\tlive"), path),
        "Piano solo live"
    );
    assert_eq!(
        playback_member_label(Some(" \n\t "), path),
        "02 Piano solo.flac"
    );
    assert_eq!(playback_member_label(None, path), "02 Piano solo.flac");
}

struct CannotResume;

impl Write for CannotResume {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for CannotResume {
    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Err(io::Error::other("output refused to resume").into())
    }
}

struct UnsupportedPause;

impl Write for UnsupportedPause {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for UnsupportedPause {
    fn pause(&self) -> Res {
        Err(io::Error::new(io::ErrorKind::Unsupported, "pause unavailable").into())
    }

    fn resume(&self) -> Res {
        panic!("an unsupported pause must leave the clock playing")
    }
}

#[test]
fn an_unsupported_pause_leaves_playback_active() {
    let mut clock = PlaybackClock::new();
    for _ in 0..2 {
        clock.toggle_pause(&UnsupportedPause).unwrap();
        assert!(clock.paused_since.is_none());
        assert_eq!(clock.paused_duration, Duration::ZERO);
    }
}

#[test]
fn failed_resume_preserves_the_pause_boundary_in_partial_history() {
    let format = PcmFormat::new(48_000, 2).unwrap();
    let (sender, received) = mpsc::sync_channel(4);
    let mut records = PlaybackRecords::new(&sender);
    let mut clock = PlaybackClock::new();
    let anchor = Instant::now();
    clock.started = anchor;
    clock.paused_since = Some(anchor);
    records
        .begin(1, 0, Path::new("paused.flac"), format)
        .unwrap();
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 19_200 * 2 * 8,
            active_ms: 0,
        })
        .unwrap();
    // 400 ms is queued, but only 100 ms preceded a five-second pause.
    clock.started = anchor - Duration::from_millis(5100);
    clock.paused_since = Some(anchor - Duration::from_millis(5000));
    assert_eq!(clock.active_ms(), 100);
    let paused_since = clock.paused_since;
    assert_eq!(
        clock.toggle_pause(&CannotResume).unwrap_err().to_string(),
        "output refused to resume"
    );
    records.finish(false, clock.active_ms()).unwrap();
    let PlaybackRecord::History(history) = received.try_recv().unwrap() else {
        panic!("expected a partial listening event");
    };
    assert_eq!(history.path, Path::new("paused.flac"));
    assert_eq!(history.played_ms, 100, "paused time is never listened time");
    assert!(!history.completed);
    assert!(received.try_recv().is_err());
    assert_eq!(clock.paused_since, paused_since);
    assert_eq!(clock.active_ms(), 100);

    let paused_for = clock.paused_since.unwrap().elapsed();
    clock.toggle_pause(&Vec::<u8>::new()).unwrap();
    assert!(clock.paused_since.is_none());
    assert!(clock.paused_duration >= paused_for);
}

#[test]
fn ffplay_history_excludes_time_spent_retiring_the_output() {
    let format = PcmFormat::new(48_000, 2).unwrap();
    for seek in [false, true] {
        let (sender, received) = mpsc::sync_channel(4);
        let mut records = PlaybackRecords::new(&sender);
        let mut clock = PlaybackClock::new();
        let anchor = Instant::now();
        clock.started = anchor;
        clock.paused_since = Some(anchor);
        records
            .begin(1, 0, Path::new("buffered.flac"), format)
            .unwrap();
        records
            .submitted(Submitted::Bytes {
                token: 1,
                count: 19_200 * 2 * 8,
                active_ms: 0,
            })
            .unwrap();
        // 400 ms were submitted. The interruption arrived after 100 ms,
        // and retiring the process delayed history publication by 500 ms.
        clock.paused_since = Some(anchor + Duration::from_millis(100));
        let interrupted_at_ms = clock.active_ms();
        clock.paused_since = Some(anchor + Duration::from_millis(600));
        assert_eq!(clock.active_ms(), 600);
        if seek {
            records.carry_seek(Some(1), 0, interrupted_at_ms).unwrap();
            assert!(received.try_recv().is_err());
            records.finish_resume().unwrap();
        } else {
            records.finish(false, interrupted_at_ms).unwrap();
        }
        let PlaybackRecord::History(history) = received.try_recv().unwrap() else {
            panic!("expected a partial listening event");
        };
        assert_eq!(history.played_ms, 100, "seek={seek}");
        assert!(!history.completed);
        assert!(received.try_recv().is_err());
    }
}

#[test]
fn a_paused_device_failure_surfaces_without_another_key_press() {
    struct FaultingDevice;

    impl Write for FaultingDevice {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("a paused device must not receive PCM")
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl PlaybackOutput for FaultingDevice {
        fn check_device(&mut self) -> Res {
            Err("audio device disconnected".into())
        }

        fn pause(&self) -> Res {
            Ok(())
        }

        fn resume(&self) -> Res {
            panic!("the failed device must not resume")
        }
    }

    let mut waits = 0;
    let error = wait_for_pause_action(&mut FaultingDevice, || {
        waits += 1;
        assert_eq!(waits, 1);
        Ok(controls::WaitResult::TimedOut)
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "audio device disconnected");

    let mut keys = [
        controls::WaitResult::TimedOut,
        controls::WaitResult::Ready(Some(Action::Stop)),
    ]
    .into_iter();
    let action = wait_for_pause_action(&mut Vec::<u8>::new(), || Ok(keys.next().unwrap())).unwrap();
    assert_eq!(action, Some(Action::Stop));
}

struct PartialThenBroken {
    accepted_bytes: usize,
    first_write_bytes: usize,
}

impl Write for PartialThenBroken {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.accepted_bytes == 0 {
            let count = self.first_write_bytes.min(bytes.len());
            self.accepted_bytes = count;
            Ok(count)
        } else {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for PartialThenBroken {
    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

struct InterruptedThenAccepted {
    interrupted: bool,
    accepted_bytes: Vec<u8>,
}

impl Write for InterruptedThenAccepted {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.interrupted {
            self.interrupted = true;
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        self.accepted_bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for InterruptedThenAccepted {
    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

#[test]
fn interrupted_partial_submission_keeps_accepted_frames_in_incomplete_history() {
    let format = PcmFormat::new(48_000, 2).expect("format");
    let mut session = PcmSession::new(format, 48_000, ToneControls::FLAT).expect("session");
    let token = 7;
    session.begin_track(token, 0.0).expect("track");
    let (sender, receive) = mpsc::sync_channel(64);
    let mut records = PlaybackRecords::new(&sender);
    let mut clock = PlaybackClock::new();
    records
        .begin(token, 0, Path::new("partial.wav"), format)
        .expect("track record");
    let mut output = PartialThenBroken {
        accepted_bytes: 0,
        first_write_bytes: 64 * 2 * 8,
    };
    let result = submit_block(
        session.push_source(&[0.25; 128 * 2]).expect("source"),
        &mut output,
        None,
        &mut clock,
        |event| records.submitted(event),
    );
    assert!(result.is_err());
    assert_eq!(output.accepted_bytes, 64 * 2 * 8);
    let record = records.pending.get(&token).expect("pending listen");
    assert_eq!(record.frames, 64);
    assert_eq!(record.meter.snapshot().expect("meter").frames, 0);
    let interrupted_at = clock.active_ms() + 1_000;
    records
        .finish(false, interrupted_at)
        .expect("incomplete history");
    let PlaybackRecord::History(history) = receive.try_recv().expect("history event") else {
        panic!("expected a listening history event");
    };
    assert_eq!(history.path, Path::new("partial.wav"));
    assert_eq!(history.played_ms, 64 * 1000 / 48_000);
    assert!(!history.completed);
    assert!(receive.try_recv().is_err());
}

#[test]
fn native_pcm_submission_times_out_only_when_consumption_stops_and_keeps_heard_history() {
    struct BackpressuredOutput {
        attempts: usize,
        consumed: u64,
        recovers: bool,
    }

    impl Write for BackpressuredOutput {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.attempts += 1;
            match self.attempts {
                1 => Ok(800 * 8),
                4 | 7 if self.recovers => {
                    self.consumed += 80;
                    Err(io::ErrorKind::WouldBlock.into())
                }
                9 if self.recovers => Ok(bytes.len()),
                _ => Err(io::ErrorKind::WouldBlock.into()),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl PlaybackOutput for BackpressuredOutput {
        fn consumed_frames(&self) -> Option<u64> {
            Some(self.consumed)
        }

        fn pause(&self) -> Res {
            Ok(())
        }

        fn resume(&self) -> Res {
            Ok(())
        }
    }

    let format = PcmFormat::new(8_000, 1).unwrap();
    for recovers in [false, true] {
        let (sender, received) = mpsc::sync_channel(4);
        let mut records = PlaybackRecords::new(&sender);
        records
            .begin(1, 0, Path::new("queued.wav"), format)
            .unwrap();
        let mut session = PcmSession::new(format, 8_000, ToneControls::FLAT).unwrap();
        session.begin_track(1, 0.).unwrap();
        let mut output = BackpressuredOutput {
            attempts: 0,
            consumed: 80,
            recovers,
        };
        let active_ms = std::cell::Cell::new(0);
        let mut clock = PlaybackClock::new();
        let result = submit_block_with_wait(
            session.push_source(&[0.125; 1_600]).unwrap(),
            &mut output,
            None,
            &mut clock,
            |event| records.submitted(event),
            |_| active_ms.get(),
            || {
                let next = active_ms.get() + 1_000;
                assert!(next <= 8_000, "write loop ignored a stalled native queue");
                active_ms.set(next);
            },
        );
        records.observe_consumption(&output).unwrap();
        if recovers {
            assert_eq!(result.unwrap(), PlaybackEnd::Natural);
            assert_eq!(records.pending[&1].frames, 1_600);
        } else {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("PCM submission stalled")
            );
            assert_eq!(records.pending[&1].frames, 800);
            records.finish(false, active_ms.get()).unwrap();
            assert!(
                matches!(received.try_recv().unwrap(), PlaybackRecord::History(item)
                if item.played_ms == 10 && !item.completed)
            );
            assert!(received.try_recv().is_err());
        }
    }
}

#[test]
fn an_interrupted_write_is_retried_before_accounting_the_submitted_span() {
    let format = PcmFormat::new(48_000, 2).expect("format");
    let mut session = PcmSession::new(format, 48_000, ToneControls::FLAT).expect("session");
    session.begin_track(8, 0.0).expect("track");
    let mut output = InterruptedThenAccepted {
        interrupted: false,
        accepted_bytes: Vec::new(),
    };
    let mut accepted_frames = 0;
    let mut submitted_bytes = 0;
    let result = submit_block(
        session.push_source(&[0.25; 128 * 2]).expect("source"),
        &mut output,
        None,
        &mut PlaybackClock::new(),
        |event| {
            match event {
                Submitted::Bytes { token, count, .. } => {
                    assert_eq!(token, 8);
                    submitted_bytes += count;
                }
                Submitted::Padding { .. } => panic!("Legacy sessions must not invent padding"),
                Submitted::Complete { span, samples } => {
                    assert_eq!(span.token, 8);
                    accepted_frames += samples.len() / 2;
                }
            }
            Ok(())
        },
    );
    assert_eq!(result.expect("write retries"), PlaybackEnd::Natural);
    assert!(output.interrupted);
    assert_eq!(output.accepted_bytes.len(), 128 * 2 * 8);
    assert_eq!(accepted_frames, 128);
    assert_eq!(submitted_bytes, 128 * 2 * 8);
}

#[test]
fn delayed_src_frames_keep_the_previous_tracks_listening_identity() {
    let input = PcmFormat::new(44_100, 2).expect("source format");
    let mut session = PcmSession::new(input, 48_000, ToneControls::FLAT).expect("session");
    let format = session.output_format();
    let (sender, receive) = mpsc::sync_channel(64);
    let mut records = PlaybackRecords::new(&sender);
    let mut clock = PlaybackClock::new();
    let mut output = Vec::new();
    session.begin_track(10, 0.0).expect("first track");
    records
        .begin(10, 0, Path::new("first.wav"), format)
        .expect("track record");
    submit_block(
        session.push_source(&[0.25; 120 * 2]).expect("first source"),
        &mut output,
        None,
        &mut clock,
        |event| records.submitted(event),
    )
    .expect("first submission");
    records
        .source_finished(10, source_duration_ms(0, 120, 44_100), None)
        .expect("first source ended");
    submit_block(
        session.end_track().expect("first source boundary"),
        &mut output,
        None,
        &mut clock,
        |event| records.submitted(event),
    )
    .expect("first track sealed");
    assert!(output.is_empty());
    assert!(receive.try_recv().is_err());

    session.begin_track(11, 0.0).expect("second track");
    records
        .begin(11, 1, Path::new("second.wav"), format)
        .expect("track record");
    submit_block(
        session
            .push_source(&[0.25; 5_000 * 2])
            .expect("second source"),
        &mut output,
        None,
        &mut clock,
        |event| records.submitted(event),
    )
    .expect("second source submission");
    let PlaybackRecord::History(first) = receive.try_recv().expect("first history") else {
        panic!("expected first listening history");
    };
    let first_frames = (120u64 * 48_000).div_ceil(44_100);
    assert_eq!(first.path, Path::new("first.wav"));
    assert_eq!(first.played_ms, first_frames * 1000 / 48_000);
    assert!(first.completed);
    assert!(receive.try_recv().is_err());
    records
        .source_finished(11, source_duration_ms(0, 5_000, 44_100), None)
        .expect("second source ended");
    submit_block(
        session.end_track().expect("second source boundary"),
        &mut output,
        None,
        &mut clock,
        |event| records.submitted(event),
    )
    .expect("second track sealed");
    submit_block(
        session.finish().expect("converter tail"),
        &mut output,
        None,
        &mut clock,
        |event| records.submitted(event),
    )
    .expect("tail submission");
    assert!(receive.try_recv().is_err());
    records
        .finish(true, clock.active_ms())
        .expect("drained output history");
    let PlaybackRecord::History(second) = receive.try_recv().expect("second history") else {
        panic!("expected second listening history");
    };
    let total_frames = (5_120u64 * 48_000).div_ceil(44_100);
    assert_eq!(output.len() as u64, total_frames * 2 * 8);
    assert_eq!(second.path, Path::new("second.wav"));
    assert_eq!(
        second.played_ms,
        (total_frames - first_frames) * 1000 / 48_000
    );
    assert!(second.completed);
    assert!(receive.try_recv().is_err());
}

struct DirectPcmOutput {
    maximum_bytes: usize,
    calls: Vec<(Vec<f64>, Vec<u8>, usize)>,
    accepted_samples: Vec<f64>,
}

impl Write for DirectPcmOutput {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        panic!("direct PCM output must receive the original samples");
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for DirectPcmOutput {
    fn write_pcm(
        &mut self,
        samples: &[f64],
        f64le: &[u8],
        byte_offset: usize,
    ) -> io::Result<usize> {
        self.calls
            .push((samples.to_vec(), f64le.to_vec(), byte_offset));
        assert!(byte_offset.is_multiple_of(8));
        let remaining = &samples[byte_offset / 8..];
        let count = remaining.len().min(self.maximum_bytes / 8);
        self.accepted_samples.extend_from_slice(&remaining[..count]);
        Ok(count * 8)
    }

    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

#[test]
fn direct_pcm_submission_preserves_original_samples_and_each_tracks_progress() {
    let format = PcmFormat::new(48_000, 2).expect("format");
    let first = [0.25, -0.5].repeat(48);
    let second = [0.75, -1.0].repeat(96);
    let samples = [first.clone(), second.clone()].concat();
    // These bytes encode NaN rather than the original PCM. A direct output
    // must use the samples; a byte-only output would receive the sentinel.
    let sentinel = vec![0xff; samples.len() * 8];
    let spans = [
        TrackSpan {
            token: 21,
            samples: 0..first.len(),
            stats: aede_dsp::ProcessStats {
                sample_peak: 1.1,
                overfull_samples: 2,
            },
            complete: true,
        },
        TrackSpan {
            token: 22,
            samples: first.len()..samples.len(),
            stats: aede_dsp::ProcessStats {
                sample_peak: 1.4,
                overfull_samples: 4,
            },
            complete: true,
        },
    ];
    let (sender, receive) = mpsc::sync_channel(64);
    let mut records = PlaybackRecords::new(&sender);
    let mut clock = PlaybackClock::new();
    records
        .begin(21, 0, Path::new("first-direct.wav"), format)
        .expect("track record");
    records
        .begin(22, 1, Path::new("second-direct.wav"), format)
        .expect("track record");
    let mut output = DirectPcmOutput {
        maximum_bytes: 32,
        calls: Vec::new(),
        accepted_samples: Vec::new(),
    };
    let mut progress = BTreeMap::<usize, usize>::new();
    let mut complete = Vec::new();
    let result = submit_block(
        SessionBlock {
            samples: &samples,
            f64le: &sentinel,
            spans: &spans,
        },
        &mut output,
        None,
        &mut clock,
        |event| {
            match &event {
                Submitted::Bytes { token, count, .. } => {
                    *progress.entry(*token).or_default() += count;
                }
                Submitted::Padding { .. } => panic!("Legacy sessions must not invent padding"),
                Submitted::Complete { span, samples } => {
                    complete.push((span.token, samples.to_vec(), span.stats));
                }
            }
            records.submitted(event)
        },
    );
    assert_eq!(result.expect("direct submission"), PlaybackEnd::Natural);
    assert_eq!(output.accepted_samples, samples);
    assert_eq!(progress.get(&21), Some(&(first.len() * 8)));
    assert_eq!(progress.get(&22), Some(&(second.len() * 8)));
    let first_calls = first.len() * 8 / output.maximum_bytes;
    for (call, (values, bytes, offset)) in output.calls.iter().enumerate() {
        let (expected, local_call) = if call < first_calls {
            (&first, call)
        } else {
            (&second, call - first_calls)
        };
        assert_eq!(values, expected);
        assert_eq!(bytes, &vec![0xff; expected.len() * 8]);
        assert_eq!(*offset, local_call * output.maximum_bytes);
    }
    assert_eq!(complete.len(), 2);
    assert_eq!(complete[0], (21, first, spans[0].stats));
    assert_eq!(complete[1], (22, second, spans[1].stats));
    let second_record = records.pending.get(&22).expect("second pending listen");
    assert_eq!(second_record.frames, 96);
    let meter = second_record.meter.sample_peak_snapshot();
    assert_eq!(meter.frames, 96);
    assert_eq!(meter.output_sample_peak, 1.0);
    assert_eq!(meter.pre_guard_sample_peak, 1.4);
    assert_eq!(meter.guarded_samples, 4);
    let PlaybackRecord::History(first_history) = receive.try_recv().expect("first history") else {
        panic!("expected first listening history");
    };
    assert_eq!(first_history.path, Path::new("first-direct.wav"));
    assert_eq!(first_history.played_ms, 1);
    assert!(first_history.completed);
    records
        .finish(true, clock.active_ms())
        .expect("complete second history");
    let PlaybackRecord::History(second_history) = receive.try_recv().expect("second history")
    else {
        panic!("expected second listening history");
    };
    assert_eq!(second_history.path, Path::new("second-direct.wav"));
    assert_eq!(second_history.played_ms, 2);
    assert!(second_history.completed);
    assert!(receive.try_recv().is_err());
}

struct BytePrefixOutput {
    prefixes: std::collections::VecDeque<usize>,
    fail_after_prefixes: bool,
    calls: Vec<Vec<u8>>,
    accepted_bytes: Vec<u8>,
}

impl Write for BytePrefixOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.calls.push(bytes.to_vec());
        let count = match self.prefixes.pop_front() {
            Some(prefix) => prefix.min(bytes.len()),
            None if self.fail_after_prefixes => {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            None => bytes.len(),
        };
        self.accepted_bytes.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for BytePrefixOutput {
    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

#[test]
fn byte_fallback_preserves_pcm_after_writes_ending_inside_samples() {
    let format = PcmFormat::new(48_000, 2).expect("format");
    let mut session = PcmSession::new(format, 48_000, ToneControls::FLAT).expect("session");
    session.begin_track(30, 0.0).expect("track");
    let samples = [0.25, -0.5].repeat(128);
    let block = session.push_source(&samples).expect("source");
    let expected = block.f64le.to_vec();
    let mut output = BytePrefixOutput {
        prefixes: [1, 2, 5, 9].into(),
        fail_after_prefixes: false,
        calls: Vec::new(),
        accepted_bytes: Vec::new(),
    };
    let mut submitted_bytes = 0;
    let mut complete_count = 0;
    let result = submit_block(
        block,
        &mut output,
        None,
        &mut PlaybackClock::new(),
        |event| {
            match event {
                Submitted::Bytes { token, count, .. } => {
                    assert_eq!(token, 30);
                    submitted_bytes += count;
                }
                Submitted::Padding { .. } => panic!("Legacy sessions must not invent padding"),
                Submitted::Complete {
                    span,
                    samples: accepted,
                } => {
                    assert_eq!(span.token, 30);
                    assert_eq!(accepted, samples);
                    complete_count += 1;
                }
            }
            Ok(())
        },
    );
    assert_eq!(
        result.expect("byte fallback submission"),
        PlaybackEnd::Natural
    );
    assert_eq!(output.accepted_bytes, expected);
    assert_eq!(submitted_bytes, expected.len());
    assert_eq!(complete_count, 1);
    assert_eq!(output.calls.len(), 5);
    for (call, offset) in output.calls.iter().zip([0, 1, 3, 8, 17]) {
        assert_eq!(call, &expected[offset..]);
    }
}

#[test]
fn byte_fallback_failure_keeps_only_complete_frames_of_the_exact_accepted_prefix() {
    let format = PcmFormat::new(48_000, 2).expect("format");
    let mut session = PcmSession::new(format, 48_000, ToneControls::FLAT).expect("session");
    session.begin_track(31, 0.0).expect("track");
    let block = session
        .push_source(&[0.25, -0.5].repeat(128))
        .expect("source");
    let expected = block.f64le.to_vec();
    let (sender, receive) = mpsc::sync_channel(64);
    let mut records = PlaybackRecords::new(&sender);
    let mut clock = PlaybackClock::new();
    records
        .begin(31, 0, Path::new("odd-prefix.wav"), format)
        .expect("track record");
    let mut output = BytePrefixOutput {
        prefixes: [3, 1023, 5].into(),
        fail_after_prefixes: true,
        calls: Vec::new(),
        accepted_bytes: Vec::new(),
    };
    let result = submit_block(block, &mut output, None, &mut clock, |event| {
        records.submitted(event)
    });
    assert!(result.is_err());
    assert_eq!(output.accepted_bytes, expected[..1031]);
    assert_eq!(output.calls.len(), 4);
    for (call, offset) in output.calls.iter().zip([0, 3, 1026, 1031]) {
        assert_eq!(call, &expected[offset..]);
    }
    let record = records.pending.get(&31).expect("pending listen");
    assert_eq!(record.submitted_bytes, 1031);
    assert_eq!(record.frames, 64);
    assert_eq!(record.meter.sample_peak_snapshot().frames, 0);
    let interrupted_at = clock.active_ms() + 1_000;
    records
        .finish(false, interrupted_at)
        .expect("incomplete history");
    let PlaybackRecord::History(history) = receive.try_recv().expect("history") else {
        panic!("expected listening history");
    };
    assert_eq!(history.path, Path::new("odd-prefix.wav"));
    assert_eq!(history.played_ms, 1);
    assert!(!history.completed);
    assert!(receive.try_recv().is_err());
}

#[test]
fn repeated_tiny_seek_segments_are_rounded_once_when_the_listen_is_saved() {
    let (sender, receive) = mpsc::sync_channel(64);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 1).unwrap();
    for token in 1..=8 {
        records
            .begin(token, 0, Path::new("tiny.wav"), format)
            .unwrap();
        records
            .submitted(Submitted::Bytes {
                token,
                count: 8,
                active_ms: 0,
            })
            .unwrap();
        records.carry_seek(None, 0, 1).unwrap();
    }
    records.finish_resume().unwrap();
    let PlaybackRecord::History(listen) = receive
        .try_recv()
        .expect("eight frames are one millisecond")
    else {
        panic!("expected listening history");
    };
    assert_eq!(listen.played_ms, 1);
    assert!(!listen.completed);
    assert!(receive.try_recv().is_err());
}

#[test]
fn local_history_cursor_combines_the_source_seek_and_consumed_frames() {
    let (sender, received) = mpsc::sync_channel(4);
    let mut records = PlaybackRecords::new(&sender);
    let output_format = PcmFormat::new(48_000, 1).unwrap();
    let source_format = PcmFormat::new(44_100, 1).unwrap();
    records.next_offset = timeline::SourceOffset::from_frames(44, source_format);
    records
        .begin(1, 0, Path::new("fractional.wav"), output_format)
        .unwrap();
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 8,
            active_ms: 0,
        })
        .unwrap();
    let output = CommandPositionOutput {
        submitted_bytes: 8,
        consumed: Some(1),
    };
    records.observe_consumption(&output).unwrap();
    assert_eq!(records.estimated_position_ms(0, 0), 1);
    records.finish(false, 0).unwrap();
    assert_eq!(records.last_position, Some((0, 1)));
    assert!(
        received.try_recv().is_err(),
        "the seek offset is not listened time"
    );
}

#[test]
fn local_end_positions_stop_at_decoded_duration_after_resampler_rounding() {
    let (sender, _) = mpsc::sync_channel(4);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 1).unwrap();
    let path = PathBuf::from("resampled.wav");
    let mut order =
        PlaybackOrder::new(std::slice::from_ref(&path), None, &Default::default()).unwrap();
    records.begin(1, 0, &path, format).unwrap();
    let mut display = timeline::PlaybackTimeline::new();
    display
        .begin(
            1,
            format,
            timeline::SourceOffset::ZERO,
            Some(250),
            "resampled",
        )
        .unwrap();
    display.bind_playback(1, 0, order.checkpoint()).unwrap();
    display.submitted(1, 8_000 * 8, 0).unwrap();
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 8_000 * 8,
            active_ms: 0,
        })
        .unwrap();
    assert_eq!(display.position(Some(4_000), 0).unwrap().position_ms, 500);

    // At 44.1 kHz these source frames end just before a whole second. The
    // converter's whole output-frame count reaches one second at 8 kHz.
    let source_end = source_duration_ms(0, 44_099, 44_100);
    assert_eq!(source_end, 999);
    assert_eq!((44_099_u64 * 8_000).div_ceil(44_100), 8_000);
    records.source_finished(1, source_end, None).unwrap();
    display.set_duration(1, source_end).unwrap();
    display.completed(1).unwrap();
    for consumed in [Some(8_000), None] {
        let end = display.position(consumed, 1_100).unwrap();
        assert_eq!(end.duration_ms, Some(999));
        assert_eq!(end.position_ms, 999);
        assert_eq!(end.output_frames, 8_000);
        assert_eq!(
            display.command_target(consumed, 1_100).unwrap().position_ms,
            999
        );
    }
    assert_eq!(records.estimated_position_ms(0, 1_100), 999);
    records
        .observe_consumption(&CommandPositionOutput {
            submitted_bytes: 8_000 * 8,
            consumed: Some(8_000),
        })
        .unwrap();
    assert_eq!(records.estimated_position_ms(0, 0), 999);
}

#[test]
fn ffplay_history_and_seek_clock_start_at_the_first_complete_submitted_frame() {
    let (sender, receiver) = mpsc::sync_channel(1);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 2).unwrap();
    records
        .begin(1, 0, Path::new("delayed.wav"), format)
        .unwrap();
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 15,
            active_ms: 100,
        })
        .unwrap();
    assert_eq!(records.estimated_position_ms(0, 399), 0);
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 1_600 * 16 - 15,
            active_ms: 400,
        })
        .unwrap();
    assert_eq!(records.estimated_position_ms(0, 400), 0);
    assert_eq!(records.estimated_position_ms(0, 425), 25);
    records.finish(false, 425).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        PlaybackRecord::History(item) if item.played_ms == 25 && !item.completed
    ));
}

#[test]
fn ffplay_history_and_seek_clock_exclude_a_gap_before_a_pcm_refill() {
    let (sender, receiver) = mpsc::sync_channel(1);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 2).unwrap();
    records
        .begin(1, 0, Path::new("refill.wav"), format)
        .unwrap();
    for (count, active_ms) in [(800 * 16, 100), (15, 1_100)] {
        records
            .submitted(Submitted::Bytes {
                token: 1,
                count,
                active_ms,
            })
            .unwrap();
    }
    assert_eq!(records.estimated_position_ms(0, 1_199), 100);
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 800 * 16 - 15,
            active_ms: 1_200,
        })
        .unwrap();
    assert_eq!(records.estimated_position_ms(0, 1_200), 100);
    assert_eq!(records.estimated_position_ms(0, 1_225), 125);
    records.finish(false, 1_225).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        PlaybackRecord::History(item) if item.played_ms == 125 && !item.completed
    ));
}

#[test]
fn a_partial_ffplay_frame_does_not_replace_the_last_history_position() {
    let (sender, received) = mpsc::sync_channel(4);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 2).unwrap();
    let clock = PlaybackClock::new();
    records.begin(1, 0, Path::new("first.wav"), format).unwrap();
    records
        .submitted(Submitted::Bytes {
            token: 1,
            count: 8 * 16,
            active_ms: 0,
        })
        .unwrap();
    records.finish(false, clock.active_ms() + 1_000).unwrap();
    assert!(
        matches!(received.try_recv().unwrap(), PlaybackRecord::History(item) if item.played_ms == 1)
    );
    records.reset_output();
    records
        .begin(2, 1, Path::new("second.wav"), format)
        .unwrap();
    records
        .submitted(Submitted::Bytes {
            token: 2,
            count: 15,
            active_ms: 0,
        })
        .unwrap();
    records.finish(false, clock.active_ms() + 1_000).unwrap();
    assert_eq!(records.last_position, Some((0, 1)));
    assert!(received.try_recv().is_err());
}

struct UnconsumedPresentationOutput {
    accepted_bytes: usize,
}

impl Write for UnconsumedPresentationOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.accepted_bytes += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for UnconsumedPresentationOutput {
    fn consumed_frames(&self) -> Option<u64> {
        Some(0)
    }

    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

#[test]
fn m3_audit_profile_tail_keeps_physical_clock_without_advancing_source_position() {
    use aede_audio::playback::{PlaybackBlock, PlaybackProfile, PlaybackSession, SourceGain};
    use aede_dsp::effects::Impulse;

    fn submit(
        block: PlaybackBlock<'_>,
        output: &mut UnconsumedPresentationOutput,
        clock: &mut PlaybackClock,
    ) -> (usize, usize) {
        let mut source_frames = 0;
        let mut padding_frames = 0;
        let end = submit_block(block, output, None, clock, |event| {
            match event {
                Submitted::Bytes { count, .. } => source_frames += count / 16,
                Submitted::Padding { count } => padding_frames += count / 16,
                Submitted::Complete { .. } => {}
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(end, PlaybackEnd::Natural);
        (source_frames, padding_frames)
    }

    let output_format = PcmFormat::new(48_000, 2).unwrap();
    let mut taps = vec![0.0; 4801];
    taps[0] = 0.5;
    taps[4800] = 0.25;
    let mut profile = PlaybackProfile::neutral();
    profile.render.output_rate = Some(48_000);
    profile.effects.impulse = Some(std::sync::Arc::new(Impulse::new(48_000, 1, &taps).unwrap()));
    let mut first = PlaybackSession::new(
        PcmFormat::new(44_100, 2).unwrap(),
        48_000,
        profile.clone(),
        1.0,
    )
    .unwrap();
    let gain = SourceGain::Unprocessed {
        gain_db: 0.0,
        peak: Some(0.125),
    };
    let mut clock = PlaybackClock::new();
    clock.timeline = Some(timeline::PlaybackTimeline::new());
    clock
        .timeline
        .as_mut()
        .unwrap()
        .begin(
            1,
            output_format,
            timeline::SourceOffset::ZERO,
            Some(100),
            "first source",
        )
        .unwrap();
    let mut output = UnconsumedPresentationOutput { accepted_bytes: 0 };
    first.begin_track(1, gain).unwrap();
    let samples = [0.125, -0.125].repeat(4410);
    let mut source_frames = 0;
    let mut padding_frames = 0;
    for step in 0..3 {
        let block = match step {
            0 => first.push_source(&samples, 1.0),
            1 => first.end_track(1.0),
            _ => first.finish(1.0),
        }
        .unwrap();
        let (source, padding) = submit(block, &mut output, &mut clock);
        source_frames += source;
        padding_frames += padding;
    }
    assert_eq!(source_frames, 4800);
    assert_eq!(padding_frames, 4800);
    let second_start = (output.accepted_bytes / 16) as u64;
    assert_eq!(second_start, 9600);
    let submitted_after_first = clock.timeline.as_ref().unwrap().submitted_frames();
    let during_tail = clock
        .timeline
        .as_mut()
        .unwrap()
        .position(Some(7200), 0)
        .unwrap();
    let during_tail = (
        during_tail.token,
        during_tail.position_ms,
        during_tail.output_frames,
        during_tail.completed,
    );

    // The source format changes, while its admitted device clock stays open.
    let mut second = PlaybackSession::new(output_format, 48_000, profile, 1.0).unwrap();
    clock
        .timeline
        .as_mut()
        .unwrap()
        .begin(
            2,
            output_format,
            timeline::SourceOffset::ZERO,
            Some(213),
            "second source",
        )
        .unwrap();
    second.begin_track(2, gain).unwrap();
    let (source, padding) = submit(
        second
            .push_source(&[0.125, -0.125].repeat(10_240), 1.0)
            .unwrap(),
        &mut output,
        &mut clock,
    );
    assert_eq!(source, 10_240);
    assert_eq!(padding, 0);
    let queued_tail = clock
        .timeline
        .as_mut()
        .unwrap()
        .position(Some(7200), 0)
        .map(|position| {
            (
                position.token,
                position.position_ms,
                position.output_frames,
                position.completed,
            )
        });
    assert_eq!(
        queued_tail,
        Some((1, 100, 7200, true)),
        "preparing the next source cannot hide the consumed filter tail"
    );
    let next = clock
        .timeline
        .as_mut()
        .unwrap()
        .position(Some(second_start), 0)
        .unwrap();
    assert_eq!(next.token, 2);
    assert_eq!(
        next.position_ms, 0,
        "the previous filter tail is not elapsed time in the next source"
    );
    assert_eq!(during_tail, (1, 100, 7200, true));
    assert_eq!(
        submitted_after_first, second_start,
        "the spectrum clock includes physical tail frames"
    );
    assert_eq!(
        clock.timeline.as_ref().unwrap().submitted_frames(),
        (output.accepted_bytes / 16) as u64
    );
}

struct CommandPositionOutput {
    submitted_bytes: usize,
    consumed: Option<u64>,
}

impl Write for CommandPositionOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.submitted_bytes += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for CommandPositionOutput {
    fn consumed_frames(&self) -> Option<u64> {
        self.consumed
    }

    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

#[test]
fn ffplay_transport_targets_the_estimated_visit_when_a_successor_is_buffered() {
    let paths = ["first.wav", "second.wav", "third.wav"].map(PathBuf::from);
    let options = crate::args::PlaybackOptions::default();
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let format = PcmFormat::new(8_000, 2).unwrap();
    let mut timeline = timeline::PlaybackTimeline::new();
    for (index, label) in ["first", "second"].into_iter().enumerate() {
        timeline
            .begin(index, format, timeline::SourceOffset::ZERO, None, label)
            .unwrap();
        timeline
            .bind_playback(index, index, order.checkpoint())
            .unwrap();
        timeline.submitted(index, 8_000 * 16, 0).unwrap();
        timeline.completed(index).unwrap();
        if index == 0 {
            order.advance(PlaybackEnd::Natural, 0).unwrap();
            order.activated();
        }
    }
    assert_eq!(order.current(), Some(1));

    let output = CommandPositionOutput {
        submitted_bytes: 0,
        consumed: None,
    };
    let mut clock = PlaybackClock::new();
    clock.timeline = Some(timeline);
    for (elapsed_ms, expected_index, expected_position) in
        [(500, 0, 500), (1_000, 0, 1_000), (1_125, 1, 125)]
    {
        clock.paused_since = Some(clock.started + Duration::from_millis(elapsed_ms));
        let target = command_target(&output, &mut clock).unwrap();
        assert_eq!(
            (target.index, target.position_ms),
            (expected_index, expected_position)
        );
        order
            .sync_for_command(&clock, None, &paths, 1, Some(&target))
            .unwrap();
        assert_eq!(
            order
                .advance(PlaybackEnd::Next, target.position_ms)
                .unwrap(),
            Some(expected_index + 1)
        );
    }
}

#[test]
fn native_seek_previous_and_history_follow_consumed_frames() {
    let input = PcmFormat::new(44_100, 2).unwrap();
    let paths = vec![PathBuf::from("previous.wav"), PathBuf::from("current.wav")];
    let mut failures = Vec::new();
    for (name, heard_ms, offset_ms) in [
        ("native-before-threshold", Some(2_900), 0),
        ("native-at-threshold", Some(3_000), 0),
        ("native-after-threshold", Some(3_100), 0),
        ("native-fully-consumed", Some(3_400), 0),
        ("ffplay-estimate", None, 0),
        ("native-with-source-offset", Some(2_900), 7_000),
    ] {
        let mut session = PcmSession::new(input, 48_000, ToneControls::FLAT).unwrap();
        let format = session.output_format();
        let (sender, received) = mpsc::sync_channel(8);
        let mut records = PlaybackRecords::new(&sender);
        let anchor = Instant::now();
        let mut clock = PlaybackClock::new();
        clock.started = anchor;
        clock.paused_since = Some(anchor);
        assert_eq!(clock.active_ms(), 0);
        clock.timeline = Some(timeline::PlaybackTimeline::new());
        let options = crate::args::PlaybackOptions::default();
        let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
        clock
            .timeline
            .as_mut()
            .unwrap()
            .begin(1, format, timeline::SourceOffset::ZERO, None, "previous")
            .unwrap();
        clock
            .timeline
            .as_mut()
            .unwrap()
            .bind_playback(1, 0, order.checkpoint())
            .unwrap();
        let mut output = CommandPositionOutput {
            submitted_bytes: 0,
            consumed: heard_ms.map(|_| 0),
        };
        assert!(!output.requires_exact());
        records.observe_consumption(&output).unwrap();
        records.begin(1, 0, &paths[0], format).unwrap();
        session.begin_track(1, 0.).unwrap();
        submit_block(
            session.push_source(&vec![0.125; 44_100 * 2]).unwrap(),
            &mut output,
            None,
            &mut clock,
            |event| records.submitted(event),
        )
        .unwrap();
        submit_block(
            session.end_track().unwrap(),
            &mut output,
            None,
            &mut clock,
            |event| records.submitted(event),
        )
        .unwrap();
        // The successor begins before the shared converter releases the predecessor's final frames.
        clock.started = anchor - Duration::from_millis(1000);
        order.advance(PlaybackEnd::Natural, 0).unwrap();
        order.activated();
        clock
            .timeline
            .as_mut()
            .unwrap()
            .begin(
                2,
                format,
                timeline::SourceOffset::from_milliseconds(offset_ms),
                None,
                "current",
            )
            .unwrap();
        clock
            .timeline
            .as_mut()
            .unwrap()
            .bind_playback(2, 1, order.checkpoint())
            .unwrap();
        records.next_offset = timeline::SourceOffset::from_milliseconds(offset_ms);
        records.begin(2, 1, &paths[1], format).unwrap();
        session.begin_track(2, 0.).unwrap();
        submit_block(
            session.push_source(&vec![0.25; 149_940 * 2]).unwrap(),
            &mut output,
            None,
            &mut clock,
            |event| records.submitted(event),
        )
        .unwrap();
        submit_block(
            session.end_track().unwrap(),
            &mut output,
            None,
            &mut clock,
            |event| records.submitted(event),
        )
        .unwrap();
        submit_block(
            session.finish().unwrap(),
            &mut output,
            None,
            &mut clock,
            |event| records.submitted(event),
        )
        .unwrap();
        assert_eq!(output.submitted_bytes, (48_000 + 163_200) * 2 * 8);
        output.consumed = heard_ms.map(|ms| 48_000 + ms * 48_000 / 1000);
        records.observe_consumption(&output).unwrap();
        if heard_ms.is_some() {
            records.publish_completed().unwrap();
        }
        let PlaybackRecord::History(previous) = received.try_recv().unwrap() else {
            panic!("expected preceding visit history");
        };
        assert_eq!(previous.played_ms, 1000);
        assert!(previous.completed);
        clock.started = anchor - Duration::from_millis(4400);
        assert_eq!(clock.active_ms(), 4400);
        records.observe_consumption(&output).unwrap();
        let expected = if let Some(ms) = heard_ms {
            offset_ms + ms
        } else {
            assert_eq!(records.estimated_position_ms(1, clock.active_ms()), 3400);
            clock
                .timeline
                .as_mut()
                .unwrap()
                .position(None, 4400)
                .unwrap()
                .position_ms
        };
        let target = command_target(&output, &mut clock).unwrap();
        assert_eq!(target.index, 1);
        let position_ms = target.position_ms;
        if position_ms != expected {
            failures.push(format!(
                "{name}: command position {position_ms} != {expected}"
            ));
        }
        for delta in [-10_000, 10_000] {
            let target = position_ms.saturating_add_signed(delta);
            let expected_target = expected.saturating_add_signed(delta);
            if target != expected_target {
                failures.push(format!(
                    "{name}: relative seek {delta} starts at {target}, expected {expected_target}"
                ));
            }
        }
        order
            .restore_checkpoint(&target.checkpoint, target.index, None, &paths)
            .unwrap();
        let selected = order.advance(PlaybackEnd::Previous, position_ms).unwrap();
        let expected_index = if expected <= 3000 { 0 } else { 1 };
        if selected != Some(expected_index) {
            failures.push(format!(
                "{name}: Previous selected {selected:?}, expected {expected_index}"
            ));
        }
        records.finish(false, clock.active_ms()).unwrap();
        let PlaybackRecord::History(current) = received.try_recv().unwrap() else {
            panic!("expected current ordinary visit history");
        };
        assert_eq!(
            current.played_ms,
            heard_ms.unwrap_or(3400),
            "{name}: history uses consumption when available"
        );
        assert!(!current.completed);
        assert!(received.try_recv().is_err());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m3_audit_repeated_index_seek_carries_only_the_heard_token_and_discards_unstarted_native_visits()
{
    for heard in [0, 4_000] {
        let format = PcmFormat::new(8_000, 1).unwrap();
        let paths = vec![PathBuf::from("repeat.wav")];
        let options = crate::args::PlaybackOptions {
            repeat: Repeat::One,
            ..Default::default()
        };
        let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
        let (sender, received) = mpsc::sync_channel(8);
        let mut records = PlaybackRecords::new(&sender);
        let anchor = Instant::now();
        let mut clock = PlaybackClock::new();
        clock.started = anchor;
        clock.paused_since = Some(anchor);
        clock.timeline = Some(timeline::PlaybackTimeline::new());
        let mut output = CommandPositionOutput {
            submitted_bytes: 0,
            consumed: Some(heard),
        };
        records.observe_consumption(&output).unwrap();
        let mut session = PcmSession::new(format, 8_000, ToneControls::FLAT).unwrap();
        for token in [1, 2] {
            clock.started = anchor - Duration::from_millis((token as u64 - 1) * 1000);
            clock
                .timeline
                .as_mut()
                .unwrap()
                .begin(token, format, timeline::SourceOffset::ZERO, None, "repeat")
                .unwrap();
            clock
                .timeline
                .as_mut()
                .unwrap()
                .bind_playback(token, 0, order.checkpoint())
                .unwrap();
            records.begin(token, 0, &paths[0], format).unwrap();
            session.begin_track(token, 0.).unwrap();
            submit_block(
                session.push_source(&vec![0.25; 8_000]).unwrap(),
                &mut output,
                None,
                &mut clock,
                |event| records.submitted(event),
            )
            .unwrap();
            submit_block(
                session.end_track().unwrap(),
                &mut output,
                None,
                &mut clock,
                |event| records.submitted(event),
            )
            .unwrap();
            order.advance(PlaybackEnd::Natural, 0).unwrap();
            order.activated();
        }
        clock.started = anchor - Duration::from_millis(2000);
        let target = command_target(&output, &mut clock).unwrap();
        assert_eq!(
            target.token, 1,
            "repeat-one may prefetch the same index with a new token"
        );
        assert_eq!(target.position_ms, heard * 1000 / 8_000);
        records
            .carry_seek(Some(target.token), target.index, clock.active_ms())
            .unwrap();
        assert!(
            received.try_recv().is_err(),
            "prefetched native repeats must not create listening events"
        );
        records.reset_output();
        clock.timeline.as_mut().unwrap().reset_output();
        output.consumed = Some(0);
        records.observe_consumption(&output).unwrap();
        clock.started = anchor;
        records.next_offset =
            timeline::SourceOffset::from_milliseconds(target.position_ms + 10_000);
        records.begin(3, 0, &paths[0], format).unwrap();
        records
            .submitted(Submitted::Bytes {
                token: 3,
                count: 8 * 8,
                active_ms: 0,
            })
            .unwrap();
        output.consumed = Some(8);
        records.observe_consumption(&output).unwrap();
        clock.started = anchor - Duration::from_millis(1);
        records.finish(false, clock.active_ms()).unwrap();
        let PlaybackRecord::History(history) = received.try_recv().unwrap() else {
            panic!("one real resumed visit");
        };
        assert_eq!(history.path, paths[0]);
        assert_eq!(history.played_ms, heard * 1000 / 8_000 + 1);
        assert!(!history.completed);
        assert!(
            received.try_recv().is_err(),
            "one heard occurrence retains one history row through seek"
        );
    }
}

#[test]
fn m3_audit_native_history_keeps_its_last_counter_when_output_fails_before_cleanup() {
    let (sender, received) = mpsc::sync_channel(8);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 1).unwrap();
    let anchor = Instant::now();
    let mut clock = PlaybackClock::new();
    clock.started = anchor;
    clock.paused_since = Some(anchor);
    let mut output = CommandPositionOutput {
        submitted_bytes: 0,
        consumed: Some(4000),
    };
    records.observe_consumption(&output).unwrap();
    for (token, name) in [(1, "heard.wav"), (2, "prefetched.wav")] {
        records
            .begin(token, token - 1, Path::new(name), format)
            .unwrap();
        records
            .submitted(Submitted::Bytes {
                token,
                count: 8_000 * 8,
                active_ms: 0,
            })
            .unwrap();
    }
    clock.started = anchor - Duration::from_secs(2);
    output.consumed = None;
    records.observe_consumption(&output).unwrap();
    records.finish(false, clock.active_ms()).unwrap();
    let PlaybackRecord::History(history) = received.try_recv().unwrap() else {
        panic!("heard prefix");
    };
    assert_eq!(history.path, Path::new("heard.wav"));
    assert_eq!(history.played_ms, 500);
    assert!(!history.completed);
    assert!(
        received.try_recv().is_err(),
        "failure cannot turn the prefetched source into a listen"
    );
}

#[test]
fn m3_audit_seek_continuations_keep_heard_history_before_the_next_segment_starts() {
    for strict in [false, true] {
        for seek_again in [false, true] {
            let (sender, received) = mpsc::sync_channel(8);
            let mut records = PlaybackRecords::new(&sender);
            records.strict = strict;
            let format = PcmFormat::new(8_000, 1).unwrap();
            let anchor = Instant::now();
            let mut clock = PlaybackClock::new();
            clock.started = anchor;
            clock.paused_since = Some(anchor);
            let mut output = CommandPositionOutput {
                submitted_bytes: 0,
                consumed: Some(0),
            };
            records.observe_consumption(&output).unwrap();
            records.begin(1, 0, Path::new("heard.wav"), format).unwrap();
            records
                .submitted(Submitted::Bytes {
                    token: 1,
                    count: 8_000 * 8,
                    active_ms: 0,
                })
                .unwrap();
            output.consumed = Some(1600);
            records.observe_consumption(&output).unwrap();
            clock.started = anchor - Duration::from_millis(500);
            assert_eq!(records.estimated_position_ms(0, clock.active_ms()), 200);
            records.carry_seek(Some(1), 0, clock.active_ms()).unwrap();
            assert!(received.try_recv().is_err());
            records.reset_output();
            output.consumed = Some(0);
            records.observe_consumption(&output).unwrap();
            records.next_offset = timeline::SourceOffset::from_milliseconds(10_200);
            records.begin(2, 0, Path::new("heard.wav"), format).unwrap();
            records
                .submitted(Submitted::Bytes {
                    token: 2,
                    count: 8_000 * 8,
                    active_ms: 0,
                })
                .unwrap();
            clock.started = anchor - Duration::from_millis(700);
            if seek_again {
                records.carry_seek(Some(2), 0, clock.active_ms()).unwrap();
                assert!(received.try_recv().is_err());
                records.reset_output();
                records.observe_consumption(&output).unwrap();
                records.next_offset = timeline::SourceOffset::from_milliseconds(20_200);
                records.begin(3, 0, Path::new("heard.wav"), format).unwrap();
                records
                    .submitted(Submitted::Bytes {
                        token: 3,
                        count: 8_000 * 8,
                        active_ms: 0,
                    })
                    .unwrap();
                clock.started = anchor - Duration::from_millis(1200);
            }
            records.finish(false, clock.active_ms()).unwrap();
            let PlaybackRecord::History(history) = received.try_recv().unwrap() else {
                panic!("a seek continuation preserves its heard prefix");
            };
            assert_eq!(history.path, Path::new("heard.wav"));
            assert_eq!(
                history.played_ms, 200,
                "strict={strict}, seek_again={seek_again}"
            );
            assert!(!history.completed);
            assert!(received.try_recv().is_err());
        }
    }
}

#[test]
fn m3_audit_seek_after_a_completed_visit_tail_does_not_capture_a_prefetched_repeat() {
    let (sender, received) = mpsc::sync_channel(8);
    let mut records = PlaybackRecords::new(&sender);
    let format = PcmFormat::new(8_000, 1).unwrap();
    let clock = PlaybackClock::new();
    let mut output = CommandPositionOutput {
        submitted_bytes: 0,
        consumed: Some(0),
    };
    records.observe_consumption(&output).unwrap();
    for token in [1, 2] {
        records
            .begin(token, 0, Path::new("repeat.wav"), format)
            .unwrap();
        records
            .submitted(Submitted::Bytes {
                token,
                count: 8_000 * 8,
                active_ms: 0,
            })
            .unwrap();
        records.pending.get_mut(&token).unwrap().complete = true;
    }
    output.consumed = Some(8_000);
    records.observe_consumption(&output).unwrap();
    records.publish_completed().unwrap();
    let PlaybackRecord::History(history) = received.try_recv().unwrap() else {
        panic!("the completed heard visit has already been published");
    };
    assert_eq!(history.played_ms, 1000);
    assert!(history.completed);
    records.carry_seek(Some(1), 0, clock.active_ms()).unwrap();
    assert!(
        records.resume.is_none(),
        "never take the unheard token of the same index"
    );
    assert!(records.pending.is_empty());
    assert!(received.try_recv().is_err());
}
