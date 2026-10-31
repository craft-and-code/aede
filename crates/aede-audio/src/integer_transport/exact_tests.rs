use super::*;
use crate::{
    dsp::ChannelLayout, exact_output::ExactSampleRepresentation, format::IntegerPcmFormat,
    integer_transport::Encoder,
};
use serde_json::json;
fn transfer(bits: u32, layout: ChannelLayout) -> (Encoder, ExactReceiver) {
    let format = IntegerPcmFormat::new(96000, layout, bits).unwrap();
    let ctx = Context::new("track:fixture", 3, 17, format).unwrap();
    let output = ExactOutputFormat::new(
        96000,
        layout,
        ExactSampleRepresentation::Signed32Le,
        Some(32),
    )
    .unwrap();
    (
        Encoder::new(ctx.clone()).unwrap(),
        ExactReceiver::new(ctx, output, 42).unwrap(),
    )
}
fn eof(tx: &mut Encoder) -> Value {
    let footer = tx.finish().unwrap();
    json!({"type":"eof","epoch":3,"frames":footer["frames"],"integer_pcm":footer})
}
#[test]
fn source_precision_and_channel_order_survive_wire_and_shared_exact_output() {
    for (bits, values, expected) in [
        (
            16,
            vec![-32768, 32767, 1, -1],
            vec![i32::MIN, 0x7fff0000, 0x10000, -0x10000],
        ),
        (
            24,
            vec![-8388608, 8388607, 1, -1],
            vec![i32::MIN, 0x7fffff00, 0x100, -0x100],
        ),
        (
            32,
            vec![i32::MIN, i32::MAX, 16777217, -16777217],
            vec![i32::MIN, i32::MAX, 16777217, -16777217],
        ),
    ] {
        for layout in [ChannelLayout::MONO, ChannelLayout::STEREO] {
            let (mut tx, mut rx) = transfer(bits, layout);
            let packet = tx.encode(&values).unwrap();
            let mut actual = Vec::new();
            let mut original = Vec::new();
            rx.receive(&packet, |b| {
                assert_eq!(b.spans[0].token, 42);
                assert!(!b.spans[0].complete);
                original.extend_from_slice(b.samples);
                actual.extend_from_slice(b.encoded);
                Ok(())
            })
            .unwrap();
            assert!(!rx.verified());
            assert_eq!(original, values);
            assert_eq!(
                actual,
                expected
                    .iter()
                    .flat_map(|v: &i32| v.to_le_bytes())
                    .collect::<Vec<_>>()
            );
            let mut completions = Vec::new();
            rx.finish(&eof(&mut tx), |b| {
                assert!(b.samples.is_empty());
                assert!(b.encoded.is_empty());
                completions.extend_from_slice(b.spans);
                Ok(())
            })
            .unwrap();
            assert!(rx.verified());
            assert_eq!(completions.len(), 1);
            assert!(completions[0].complete);
            assert_eq!(
                rx.submitted_frames(),
                (values.len() / usize::from(layout.channels())) as u64
            );
        }
    }
}
#[test]
fn a_whole_mono_wire_packet_is_split_into_exact_session_sized_blocks() {
    let (mut tx, mut rx) = transfer(32, ChannelLayout::MONO);
    let values = vec![16777217; tx.max_frames()];
    assert!(values.len() > MAX_EXACT_BLOCK_FRAMES);
    let packet = tx.encode(&values).unwrap();
    let mut sizes = Vec::new();
    let mut received = Vec::new();
    rx.receive(&packet, |b| {
        sizes.push(b.samples.len());
        received.extend_from_slice(b.samples);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        sizes,
        vec![
            MAX_EXACT_BLOCK_FRAMES,
            values.len() - MAX_EXACT_BLOCK_FRAMES
        ]
    );
    assert_eq!(received, values);
    rx.finish(&eof(&mut tx), |_| Ok(())).unwrap();
    assert!(rx.verified());
}
#[test]
fn partial_submission_failure_cannot_be_retried_or_certified() {
    let (mut tx, mut rx) = transfer(32, ChannelLayout::MONO);
    let packet = tx.encode(&vec![1; tx.max_frames()]).unwrap();
    let mut calls = 0;
    assert!(
        rx.receive(&packet, |_| {
            calls += 1;
            if calls == 2 {
                Err("queue closed".into())
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    assert_eq!(rx.submitted_frames(), MAX_EXACT_BLOCK_FRAMES as u64);
    assert!(!rx.verified());
    assert!(
        rx.receive(&packet, |_| panic!("failed transfer resumed"))
            .is_err()
    );
    assert!(
        rx.finish(&eof(&mut tx), |_| panic!("failed transfer completed"))
            .is_err()
    );
}
#[test]
fn a_bad_terminal_digest_never_emits_a_completion() {
    let (mut tx, mut rx) = transfer(32, ChannelLayout::STEREO);
    let packet = tx.encode(&[1, -1]).unwrap();
    rx.receive(&packet, |_| Ok(())).unwrap();
    let mut end = eof(&mut tx);
    end["integer_pcm"]["sha256"] = json!("0".repeat(64));
    assert!(
        rx.finish(&end, |_| panic!("invalid EOF completed"))
            .is_err()
    );
    assert!(!rx.verified());
}

#[test]
fn refusal_of_the_completion_marker_cannot_certify_a_delivered_prefix() {
    let (mut tx, mut rx) = transfer(32, ChannelLayout::MONO);
    let packet = tx.encode(&[1]).unwrap();
    rx.receive(&packet, |_| Ok(())).unwrap();
    assert!(
        rx.finish(&eof(&mut tx), |_| Err("owner retired".into()))
            .is_err()
    );
    assert!(!rx.verified());
}
#[test]
fn unqualified_float_precision_is_refused_before_accepting_any_wire_data() {
    let fmt = IntegerPcmFormat::new(96000, ChannelLayout::STEREO, 32).unwrap();
    let ctx = Context::new("track:fixture", 3, 0, fmt).unwrap();
    let output = ExactOutputFormat::new(
        96000,
        ChannelLayout::STEREO,
        ExactSampleRepresentation::Float32Le,
        Some(32),
    )
    .unwrap();
    assert!(ExactReceiver::new(ctx, output, 42).is_err());
}
