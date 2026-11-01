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
