use super::*;
use crate::{
    dsp::ChannelLayout,
    exact_output::{ExactOutputFormat, ExactSampleRepresentation},
    format::IntegerPcmFormat,
};
fn renderer(
    bits: u32,
    channels: u16,
    reserve: usize,
) -> (crate::queue::PcmProducer<i32>, Renderer, Arc<Signals>) {
    let layout = if channels == 1 {
        ChannelLayout::MONO
    } else {
        ChannelLayout::STEREO
    };
    let fmt = IntegerPcmFormat::new(96000, layout, bits).unwrap();
    let out = ExactOutputFormat::new(
        96000,
        layout,
        ExactSampleRepresentation::Signed32Le,
        Some(32),
    )
    .unwrap();
    let adapter = ExactPcmAdapter::new(fmt, out).unwrap();
    let (tx, rx) = crate::queue::pcm_queue(usize::from(channels), 16, true).unwrap();
    let sig = Arc::new(Signals::new(u64::MAX, false, false));
    (tx, Renderer::new(rx, adapter, sig.clone(), reserve), sig)
}
#[test]
fn native_callback_preserves_32_bit_low_bits_channels_and_verified_final_padding() {
    let (mut tx, mut render, sig) = renderer(32, 2, 2);
    let values = [i32::MIN, i32::MAX, 16777217, -16777217];
    tx.write_samples(&values).unwrap();
    tx.close_input();
    sig.admitted.store(true, Ordering::Release);
    let mut out = [3; 24];
    render.render(&mut out);
    assert_eq!(
        &out[..16],
        values
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>()
    );
    assert_eq!(&out[16..], &[0; 8]);
    assert_eq!(sig.consumed.load(Ordering::Acquire), 2);
    assert!(sig.source_finished.load(Ordering::Acquire));
    assert_eq!(sig.fault.load(Ordering::Acquire), 0);
}
#[test]
fn startup_pause_and_owner_retirement_do_not_consume_held_programme() {
    let (mut tx, mut render, sig) = renderer(32, 1, 2);
    tx.write_samples(&[1]).unwrap();
    let mut out = [3; 4];
    render.render(&mut out);
    assert_eq!(out, [0; 4]);
    assert_eq!(tx.snapshot().consumed_frames, 0);
    sig.admitted.store(true, Ordering::Release);
    render.render(&mut out);
    assert_eq!(tx.snapshot().consumed_frames, 0);
    tx.write_samples(&[2]).unwrap();
    sig.paused.store(true, Ordering::Release);
    render.render(&mut out);
    assert_eq!(tx.snapshot().consumed_frames, 0);
    sig.paused.store(false, Ordering::Release);
    render.render(&mut out);
    assert_eq!(out, 1i32.to_le_bytes());
    sig.cancel.store(true, Ordering::Release);
    render.render(&mut out);
    assert_eq!(out, [0; 4]);
    assert_eq!(sig.consumed.load(Ordering::Acquire), 1);
}
#[test]
fn starvation_and_bad_callback_geometry_fail_without_resuming_later_data() {
    let (mut tx, mut render, sig) = renderer(32, 1, 1);
    sig.admitted.store(true, Ordering::Release);
    tx.write_samples(&[16777217]).unwrap();
    let mut out = [0; 8];
    render.render(&mut out);
    assert_ne!(sig.fault.load(Ordering::Acquire), 0);
    tx.write_samples(&[9]).unwrap();
    render.render(&mut out);
    assert_eq!(out, [0; 8]);
    assert_eq!(sig.consumed.load(Ordering::Acquire), 1);
    let (mut tx, mut render, sig) = renderer(32, 2, 1);
    sig.admitted.store(true, Ordering::Release);
    tx.write_samples(&[1, 2]).unwrap();
    render.render(&mut [0; 7]);
    assert_eq!(tx.snapshot().consumed_frames, 0);
    assert_ne!(sig.fault.load(Ordering::Acquire), 0);
}

#[test]
fn a_late_validated_eof_finishes_even_when_pause_arrives_after_the_last_frame() {
    let (mut tx, mut render, sig) = renderer(32, 1, 1);
    sig.admitted.store(true, Ordering::Release);
    tx.write_samples(&[16777217]).unwrap();
    render.render(&mut [0; 4]);
    sig.paused.store(true, Ordering::Release);
    tx.close_input();
    render.render(&mut [0; 4]);
    assert!(sig.source_finished.load(Ordering::Acquire));
    assert_eq!(sig.consumed.load(Ordering::Acquire), 1);
    assert_eq!(sig.fault.load(Ordering::Acquire), 0);
}

#[test]
fn closing_the_source_after_an_empty_observation_cannot_hide_the_final_published_frame() {
    let (mut tx, mut render, _) = renderer(32, 2, 1);
    let format = render.adapter.source_format();
    let mut frame = [0; 2];
    let empty = render.input.try_read_frame(&mut frame);
    assert!(matches!(empty, Ok(false)));
    // Producer commits the last complete frame before publishing successful EOF.
    tx.write_integer(&[16_777_217, -16_777_217], format)
        .unwrap();
    tx.close_input();
    let (read, closed) = final_read(&mut render.input, empty, &mut frame);
    assert!(closed);
    assert!(read.unwrap());
    assert_eq!(frame, [16_777_217, -16_777_217]);
    let empty = render.input.try_read_frame(&mut frame);
    let (read, closed) = final_read(&mut render.input, empty, &mut frame);
    assert!(closed);
    assert!(!read.unwrap());
}
