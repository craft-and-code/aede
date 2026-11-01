use super::super::test_support::{Record, factory};
use super::*;
use crate::{dsp::ChannelLayout, format::IntegerPcmFormat, integer_transport::Encoder};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
fn fixture() -> (NetworkOutput, Encoder, Arc<Record>) {
    let fmt = IntegerPcmFormat::new(8000, ChannelLayout::STEREO, 32).unwrap();
    let ctx = Context::new("track:native", 3, 119, fmt).unwrap();
    let settings = Settings {
        buffer_ms: 250,
        prefill_ms: 2,
    };
    let r = Arc::new(Record::default());
    let output = StreamOutput::with_factory(fmt, settings, factory(r.clone(), settings)).unwrap();
    (
        NetworkOutput::with_output(ctx.clone(), output).unwrap(),
        Encoder::new(ctx).unwrap(),
        r,
    )
}
fn footer(tx: &mut Encoder) -> Value {
    let f = tx.finish().unwrap();
    serde_json::json!({"type":"eof","epoch":3,"frames":f["frames"],"integer_pcm":f})
}
#[test]
fn authenticated_epoch_survives_backpressure_pause_and_native_drain_with_all_32_bits() {
    let (mut output, mut tx, r) = fixture();
    let values: [i32; 6] = [i32::MIN, i32::MAX, 16_777_217, -16_777_217, 1, -1];
    let samples: Vec<_> = (0..tx.max_frames() * 2).map(|n| values[n % 6]).collect();
    let packet = tx.encode(&samples).unwrap();
    output.pause(true);
    output.receive(&packet).unwrap();
    assert!(output.pending());
    for _ in 0..3 {
        assert_eq!(output.poll_admitted(|| Ok(())).unwrap().consumed_frames, 0);
        std::thread::sleep(Duration::from_millis(3));
    }
    output.pause(false);
    let deadline = Instant::now() + Duration::from_secs(5);
    while output.pending() {
        assert!(Instant::now() < deadline);
        output.poll_admitted(|| Ok(())).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!output.received_verified());
    output.finish(&footer(&mut tx)).unwrap();
    assert!(output.received_verified());
    assert!(!output.snapshot().completed);
    while !output.poll_admitted(|| Ok(())).unwrap().completed {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        *r.bytes.lock().unwrap(),
        samples
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<_>>()
    );
    assert_eq!(output.consumed_frames(), samples.len() as u64 / 2);
    assert_eq!(r.closed.load(Ordering::SeqCst), 1);
    output.close().unwrap();
    assert_eq!(r.opened.load(Ordering::SeqCst), 1);
}
#[test]
fn invalid_terminal_proof_cannot_complete_or_restart_the_native_visit() {
    let (mut output, mut tx, r) = fixture();
    output.receive(&tx.encode(&[1, -1]).unwrap()).unwrap();
    let mut eof = footer(&mut tx);
    eof["frames"] = serde_json::json!(2);
    assert!(output.finish(&eof).is_err());
    assert!(!output.received_verified());
    assert!(!output.snapshot().completed);
    assert!(output.poll_admitted(|| Ok(())).is_err());
    assert_eq!(r.opened.load(Ordering::SeqCst), 0);
}
