use super::*;
use crate::{dsp::ChannelLayout, format::IntegerPcmFormat};
use serde_json::json;
fn context(bits: u32) -> Context {
    Context::new(
        "track:example",
        7,
        123,
        IntegerPcmFormat::new(96000, ChannelLayout::STEREO, bits).unwrap(),
    )
    .unwrap()
}
fn envelope(footer: serde_json::Value) -> serde_json::Value {
    json!({"type":"eof","epoch":7,"frames":footer["frames"],"integer_pcm":footer})
}
#[test]
fn source_32_bit_low_bits_and_signed_endpoints_survive_whole_packet_transfer() {
    let ctx = context(32);
    let mut tx = Encoder::new(ctx.clone()).unwrap();
    let mut rx = Receiver::new(ctx).unwrap();
    let samples = [i32::MIN, i32::MAX, 16_777_217, -16_777_217, 1, -1];
    for part in samples.chunks(2) {
        let packet = tx.encode(part).unwrap();
        assert_eq!(rx.receive(&packet).unwrap(), part);
    }
    assert!(!rx.verified());
    rx.finish(&envelope(tx.finish().unwrap())).unwrap();
    assert!(rx.verified());
    assert!(tx.encode(&samples).is_err());
    assert!(rx.receive(&[0; 32]).is_err());
    assert!(!rx.verified());
}
#[test]
fn identity_format_and_source_origin_are_bound_into_the_terminal_digest() {
    let original = context(24);
    let mut tx = Encoder::new(original.clone()).unwrap();
    let packet = tx.encode(&[1, -1]).unwrap();
    let footer = envelope(tx.finish().unwrap());
    for (key, value) in [
        ("track", json!("track:other")),
        ("sample_rate", json!(48000)),
        ("valid_bits", json!(32)),
    ] {
        let mut descriptor = original.document();
        descriptor[key] = value;
        let track = descriptor["track"].as_str().unwrap();
        let outer = json!({"type":"format","track":track,"epoch":7,"sample_rate":descriptor["sample_rate"],"channels":2,"encoding":ENCODING,"pcm_integrity":"integer_sha256_v1","integer_pcm":descriptor});
        let ctx = Context::from_format(&outer, track, 7).unwrap();
        let mut rx = Receiver::new(ctx).unwrap();
        rx.receive(&packet).unwrap();
        assert!(rx.finish(&footer).is_err());
        assert!(!rx.verified());
    }
    let mut rx =
        Receiver::new(Context::new("track:example", 7, 124, original.format()).unwrap()).unwrap();
    assert!(rx.receive(&packet).is_err());
}
#[test]
fn dropped_duplicated_reordered_or_wrong_epoch_frames_latch_failure() {
    let ctx = context(32);
    let mut tx = Encoder::new(ctx.clone()).unwrap();
    let first = tx.encode(&[1, 2]).unwrap();
    let second = tx.encode(&[3, 4]).unwrap();
    let footer = envelope(tx.finish().unwrap());
    for packet in [&second[..], &first[..HEADER], &[0; 32][..]] {
        let mut rx = Receiver::new(ctx.clone()).unwrap();
        assert!(rx.receive(packet).is_err());
        assert!(rx.receive(&first).is_err());
        assert!(!rx.verified());
    }
    let mut rx = Receiver::new(ctx.clone()).unwrap();
    rx.receive(&first).unwrap();
    assert!(rx.finish(&footer).is_err());
    let mut rx = Receiver::new(ctx.clone()).unwrap();
    rx.receive(&first).unwrap();
    assert!(rx.receive(&first).is_err());
    let mut wrong = first.clone();
    wrong[24] ^= 1;
    assert!(Receiver::new(ctx).unwrap().receive(&wrong).is_err());
}
#[test]
fn changed_payload_cannot_certify_a_matching_prefix_or_resume_after_failure() {
    let ctx = context(32);
    let mut tx = Encoder::new(ctx.clone()).unwrap();
    let mut packet = tx.encode(&[16_777_217, -1]).unwrap();
    let footer = envelope(tx.finish().unwrap());
    packet[HEADER] ^= 1;
    let mut rx = Receiver::new(ctx).unwrap();
    rx.receive(&packet).unwrap();
    assert!(rx.finish(&footer).is_err());
    assert!(rx.finish(&footer).is_err());
    assert!(!rx.verified());
}
#[test]
fn packet_budgets_valid_precision_and_format_envelopes_are_checked() {
    let ctx = context(16);
    let tx = Encoder::new(ctx.clone()).unwrap();
    for invalid in [vec![65536, 0], vec![0], vec![0; tx.max_frames() * 2 + 2]] {
        let mut bad = Encoder::new(ctx.clone()).unwrap();
        assert!(bad.encode(&invalid).is_err());
        assert!(bad.finish().is_err());
        assert!(bad.encode(&[0, 0]).is_err());
    }
    let mut value = json!({"type":"format","encoding":ENCODING,"track":"track:example","epoch":7,"sample_rate":96000,"channels":2,"pcm_integrity":"integer_sha256_v1","integer_pcm":ctx.document()});
    assert_eq!(
        Context::from_format(&value, "track:example", 7).unwrap(),
        ctx
    );
    value["integer_pcm"]["channel_mask"] = json!(4);
    assert!(Context::from_format(&value, "track:example", 7).is_err());
    value["integer_pcm"] = ctx.document();
    value["encoding"] = json!("f32le");
    assert!(Context::from_format(&value, "track:example", 7).is_err());
    let payload: Vec<u8> = [65536i32, 0].iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut full = packet::packet(ctx.stream_id(), 7, 123, 1, &payload);
    assert!(Receiver::new(ctx).unwrap().receive(&full).is_err());
    full[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Receiver::new(context(32)).unwrap().receive(&full).is_err());
}
#[test]
fn ack_window_reframing_preserves_the_original_terminal_digest() {
    let ctx = context(32);
    let mut tx = Encoder::new(ctx.clone()).unwrap();
    let bytes = tx
        .encode(&[1, -1, 16_777_217, -16_777_217, i32::MIN, i32::MAX])
        .unwrap();
    let (a, b) = split_packet(&bytes, 2, 1).unwrap();
    let mut rx = Receiver::new(ctx).unwrap();
    let mut samples = rx.receive(&a).unwrap();
    samples.extend(rx.receive(&b).unwrap());
    assert_eq!(
        samples,
        [1, -1, 16_777_217, -16_777_217, i32::MIN, i32::MAX]
    );
    rx.finish(&envelope(tx.finish().unwrap())).unwrap();
    assert!(rx.verified());
}
#[test]
fn escaped_track_identities_cannot_exceed_the_start_message_budget() {
    let reference = format!("track:{}", "\\".repeat(3000));
    assert!(start_request(&reference, false, 1000).is_err());
}

#[test]
fn a_new_transfer_of_the_same_track_cannot_accept_an_older_transfers_packets() {
    let first = context(32);
    let second = context(32);
    assert_ne!(first.stream_id(), second.stream_id());
    let bytes = Encoder::new(first).unwrap().encode(&[1, -1]).unwrap();
    let mut rx = Receiver::new(second).unwrap();
    assert!(rx.receive(&bytes).is_err());
    assert!(!rx.verified());
}

#[test]
fn single_source_history_receipts_accept_the_real_epochless_reply_but_not_conflicting_metadata() {
    let ctx = context(32);
    let actual = serde_json::json!({"type":"recorded","ms_played":1760,"completed":false});
    assert!(ctx.validate_recorded(&actual).is_ok());
    let mut extended = actual.clone();
    extended["epoch"] = json!(7);
    extended["track"] = json!("track:example");
    extended["index"] = json!(0);
    assert!(ctx.validate_recorded(&extended).is_ok());
    for (key, value) in [
        ("epoch", json!(6)),
        ("track", json!("track:other")),
        ("index", json!(1)),
        ("ms_played", json!(-1)),
        ("completed", json!("true")),
        ("type", json!("saved")),
    ] {
        let mut bad = extended.clone();
        bad[key] = value;
        assert!(ctx.validate_recorded(&bad).is_err(), "{key}");
    }
}
