use super::*;
use crate::{
    dsp::ChannelLayout,
    exact_output::{ExactOutputFormat, ExactPcmAdapter, ExactSampleRepresentation},
    integer_output::render::Renderer,
};
use std::{
    sync::atomic::AtomicUsize,
    time::{Duration, Instant},
};
struct Device {
    renderer: Renderer,
    closed: Arc<AtomicUsize>,
}
impl driver::Driver for Device {
    fn service(&mut self) -> Result<(), driver::ServiceError> {
        self.renderer.render(&mut [0; 32]);
        Ok(())
    }
    fn verify(&self) -> Result<(), String> {
        Ok(())
    }
    fn tail(&self) -> Duration {
        Duration::ZERO
    }
    fn close(&mut self) -> Result<(), String> {
        self.closed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
#[test]
fn integer_output_accepts_short_pcm_reserve_with_the_same_recovery_floor() {
    let settings = Settings::from(RenderSettings {
        buffer_ms: 100,
        ..RenderSettings::default()
    });
    assert_eq!(settings.frames(48000).unwrap(), (4800, 2400));
}
#[test]
fn one_shared_engine_prefills_drains_restores_and_never_reopens_after_completion() {
    let opened = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicUsize::new(0));
    let op = opened.clone();
    let cl = closed.clone();
    let settings = Settings {
        buffer_ms: 250,
        prefill_ms: 2,
    };
    let fmt = IntegerPcmFormat::new(8000, ChannelLayout::STEREO, 32).unwrap();
    let output = ExactOutputFormat::new(
        8000,
        ChannelLayout::STEREO,
        ExactSampleRepresentation::Signed32Le,
        Some(32),
    )
    .unwrap();
    let factory: FactoryFor<IntegerPcmFormat, i32> = Arc::new(move |f, input, sig| {
        op.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Device {
            renderer: Renderer::new(input, ExactPcmAdapter::new(f, output).unwrap(), sig, 16),
            closed: cl.clone(),
        }))
    });
    let mut stream = StreamOutput::with_factory(fmt, settings, factory).unwrap();
    stream.write(&[16777217, -16777217]).unwrap();
    stream.poll_admitted(|| Ok(())).unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 0);
    stream.finish().unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        let state = stream.poll_admitted(|| Ok(())).unwrap();
        if state.completed {
            assert_eq!(state.consumed_frames, 1);
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    stream.poll_admitted(|| Ok(())).unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    assert_eq!(closed.load(Ordering::SeqCst), 1);
    stream.close().unwrap();

    // The next CLI track checks the previous route again after finalization.
    // Its confirmed drain remains observable without starting another worker.
    let owner_checks = AtomicUsize::new(0);
    let retired = stream
        .poll_admitted(|| {
            owner_checks.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert!(retired.completed);
    assert!(retired.stopped);
    assert_eq!(retired.consumed_frames, 1);
    assert_eq!(owner_checks.load(Ordering::SeqCst), 1);
    assert!(stream.write(&[1, -1]).is_err());
    stream.close().unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    assert_eq!(closed.load(Ordering::SeqCst), 1);
}
#[test]
fn invalid_input_cannot_be_replaced_by_a_successful_empty_eof() {
    let fmt = IntegerPcmFormat::new(8000, ChannelLayout::STEREO, 16).unwrap();
    let factory: FactoryFor<IntegerPcmFormat, i32> =
        Arc::new(|_, _, _| panic!("invalid input opened a device"));
    let mut stream = StreamOutput::with_factory(fmt, Settings::default(), factory).unwrap();
    assert!(stream.write(&[1, 65536]).is_err());
    assert_eq!(stream.snapshot().supplied_frames, 0);
    assert!(stream.finish().is_err());
    assert!(!stream.snapshot().completed);
    stream.close().unwrap();
}
#[test]
fn a_late_owner_failure_revokes_success_in_the_shared_snapshot() {
    let fmt = IntegerPcmFormat::new(8000, ChannelLayout::STEREO, 32).unwrap();
    let settings = Settings {
        buffer_ms: 250,
        prefill_ms: 2,
    };
    let record = Arc::new(super::super::test_support::Record::default());
    let mut output = StreamOutput::with_factory(
        fmt,
        settings,
        super::super::test_support::factory(record, settings),
    )
    .unwrap();
    output.write(&[1, -1]).unwrap();
    output.finish().unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    while !output.poll_admitted(|| Ok(())).unwrap().completed {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        output
            .poll_admitted(|| Err("owner retired".into()))
            .is_err()
    );
    let snapshot = output.snapshot();
    assert!(snapshot.error.is_some());
    assert!(!snapshot.completed);
}

#[test]
fn a_closed_queue_racing_factory_refusal_does_not_replace_the_native_cause() {
    let cause = "DoP device rollback failed: fixture restoration refused";
    let (dropped, dropped_input) = std::sync::mpsc::sync_channel(1);
    let (release, hold_factory) = std::sync::mpsc::sync_channel(1);
    let hold_factory = std::sync::Mutex::new(hold_factory);
    let factory: FactoryFor<IntegerPcmFormat, i32> = Arc::new(move |_, input, _| {
        drop(input);
        dropped.send(()).unwrap();
        hold_factory.lock().unwrap().recv().unwrap();
        Err(cause.into())
    });
    let settings = Settings {
        buffer_ms: 250,
        prefill_ms: 2,
    };
    let format = IntegerPcmFormat::new(8000, ChannelLayout::STEREO, 32).unwrap();
    let mut output = StreamOutput::with_factory(format, settings, factory).unwrap();
    output.write(&[1; 32]).unwrap();
    output.poll_admitted(|| Ok(())).unwrap();
    dropped_input.recv_timeout(Duration::from_secs(3)).unwrap();
    let queue_result = output.write(&[2, -2]);
    let premature_cause = output.signals.error();
    // Always release the worker before assertions, so a regression can retire it safely.
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !output.signals.stopped.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    let published_cause = output.snapshot().error;
    let close_error = output.close().unwrap_err();
    assert_eq!(queue_result, Err("PCM queue is closed".into()));
    assert_eq!(premature_cause, None);
    let expected = "integer PCM device rollback failed: fixture restoration refused";
    assert_eq!(published_cause.as_deref(), Some(expected));
    assert_eq!(close_error, expected);
    assert_eq!(output.snapshot().error.as_deref(), Some(expected));
    assert!(!output.snapshot().completed);
    assert_eq!(output.close(), Err(expected.into()));
}
