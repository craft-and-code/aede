use super::super::test_support::{Record, factory};
use super::*;
use crate::{dsp::ChannelLayout, format::IntegerPcmFormat, integer_transport::Encoder};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
fn fixture() -> (NetworkOutput, Encoder, Arc<Record>) {
    fixture_epoch(3)
}
fn fixture_epoch(epoch: u64) -> (NetworkOutput, Encoder, Arc<Record>) {
    let fmt = IntegerPcmFormat::new(8000, ChannelLayout::STEREO, 32).unwrap();
    let ctx = Context::new("track:native", epoch, 119, fmt).unwrap();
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
    serde_json::json!({"type":"eof","epoch":tx.context().epoch(),"frames":f["frames"],"integer_pcm":f})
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
    let handoff_deadline = Instant::now() + Duration::from_secs(5);
    while output.pending() {
        assert!(Instant::now() < handoff_deadline, "packet handoff stalled");
        output.poll_admitted(|| Ok(())).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!output.received_verified());
    output.finish(&footer(&mut tx)).unwrap();
    assert!(output.received_verified());
    assert!(!output.snapshot().completed);
    let drain_deadline = Instant::now() + Duration::from_secs(5);
    while !output.poll_admitted(|| Ok(())).unwrap().completed {
        assert!(Instant::now() < drain_deadline, "native drain stalled");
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
    assert_eq!(output.acknowledgeable_frames(), output.consumed_frames());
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
    let error = output.finish(&eof).unwrap_err();
    assert!(!output.received_verified());
    let snapshot = output.snapshot();
    assert!(snapshot.stopped);
    assert!(!snapshot.completed);
    assert_eq!(snapshot.error.as_deref(), Some(error.as_str()));
    assert_eq!(output.poll_admitted(|| Ok(())).unwrap_err(), error);
    assert_eq!(r.opened.load(Ordering::SeqCst), 0);
}

#[test]
fn a_retired_owner_discards_pending_pcm_and_keeps_the_reason_in_the_snapshot() {
    let (mut output, mut tx, record) = fixture();
    let packet = tx.encode(&vec![1; tx.max_frames() * 2]).unwrap();
    output.receive(&packet).unwrap();
    assert!(output.pending());
    let error = "playback owner retired";
    assert_eq!(
        output.poll_admitted(|| Err(error.into())).unwrap_err(),
        error
    );
    assert!(!output.pending());
    let snapshot = output.snapshot();
    assert!(snapshot.stopped);
    assert!(!snapshot.completed);
    assert_eq!(snapshot.error.as_deref(), Some(error));
    assert_eq!(output.receive(&packet).unwrap_err(), error);
    assert_eq!(output.poll_admitted(|| Ok(())).unwrap_err(), error);
    assert_eq!(record.opened.load(Ordering::SeqCst), 0);
    assert!(record.bytes.lock().unwrap().is_empty());
}

#[test]
fn retiring_before_native_drain_cannot_acknowledge_the_final_frame() {
    let (mut output, mut tx, r) = fixture();
    r.tail_ms.store(5000, Ordering::Release);
    output.receive(&tx.encode(&[1, -1]).unwrap()).unwrap();
    output.finish(&footer(&mut tx)).unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    while output.poll_admitted(|| Ok(())).unwrap().consumed_frames < 1 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!output.snapshot().completed);
    output.close().unwrap();
    let seek_ack = output.acknowledgeable_frames();
    assert!(seek_ack < tx.frames());
    assert!(!output.snapshot().completed);
    assert_eq!(r.closed.load(Ordering::SeqCst), 1);
}

#[test]
fn an_old_epoch_cannot_supply_data_or_seal_the_replacement_native_visit() {
    let (mut old, mut previous, _) = fixture();
    let packet = previous.encode(&[1, -1]).unwrap();
    let old_eof = footer(&mut previous);
    old.close().unwrap();
    let (mut next, _, r) = fixture_epoch(4);
    assert!(next.receive(&packet).is_err());
    assert!(!next.received_verified());
    assert_eq!(next.acknowledgeable_frames(), 0);
    assert_eq!(r.opened.load(Ordering::SeqCst), 0);
    let (mut next, mut encoder, r) = fixture_epoch(4);
    next.receive(&encoder.encode(&[2, -2]).unwrap()).unwrap();
    assert!(next.finish(&old_eof).is_err());
    assert!(!next.snapshot().completed);
    assert!(next.finish(&footer(&mut encoder)).is_err());
    assert_eq!(r.opened.load(Ordering::SeqCst), 0);
}
