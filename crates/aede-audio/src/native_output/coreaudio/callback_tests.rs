use super::super::api::AudioBuffer;
use super::*;
use crate::dop::Carrier;
use std::mem::{offset_of, size_of};

#[test]
fn hal_layouts_match_the_public_64_bit_sdk_abi() {
    assert_eq!(size_of::<super::super::format::Description>(), 40);
    assert_eq!(size_of::<super::super::format::Ranged>(), 56);
    assert_eq!(size_of::<Property>(), 12);
    assert_eq!(size_of::<AudioBuffer>(), 16);
    assert_eq!(size_of::<BufferList>(), 24);
    assert_eq!(offset_of!(BufferList, first), 8);
    assert_eq!(size_of::<api::StreamUsage>(), 16);
    assert_eq!(offset_of!(api::StreamUsage, enabled), 12);
}

#[test]
fn transient_usb_start_readiness_retries_without_ignoring_route_failure_or_cancellation() {
    let attempts = std::cell::Cell::new(0);
    let stops = std::cell::Cell::new(0);
    start_when_ready(
        || Ok(()),
        || {
            let n = attempts.get();
            attempts.set(n + 1);
            if n == 0 {
                35
            } else {
                assert_eq!(stops.get(), 1);
                0
            }
        },
        || {
            stops.set(stops.get() + 1);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(attempts.get(), 2);
    let attempts = std::cell::Cell::new(0);
    assert!(
        start_when_ready(
            || Ok(()),
            || {
                attempts.set(attempts.get() + 1);
                -50
            },
            || panic!("fatal errors cannot trigger a startup retry")
        )
        .unwrap_err()
        .contains("-50")
    );
    assert_eq!(attempts.get(), 1);
    assert!(
        start_when_ready(
            || Err("owner retired".into()),
            || panic!("retired output cannot start"),
            || panic!("retired output cannot stop another owner")
        )
        .unwrap_err()
        .contains("retired")
    );
}

#[test]
fn start_recovery_is_bounded_and_a_failed_stop_cannot_retry() {
    let starts = std::cell::Cell::new(0);
    assert!(
        start_when_ready(
            || Ok(()),
            || {
                starts.set(starts.get() + 1);
                35
            },
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(starts.get(), 2);
    starts.set(0);
    assert!(
        start_when_ready(
            || Ok(()),
            || {
                starts.set(starts.get() + 1);
                35
            },
            || Err("stop failed".into())
        )
        .unwrap_err()
        .contains("stop failed")
    );
    assert_eq!(starts.get(), 1);
}

#[cfg(feature = "integer-output")]
#[test]
fn a_four_channel_hal_buffer_keeps_integer_front_samples_and_silent_spare_slots() {
    use crate::{
        dsp::ChannelLayout,
        exact_output::{ExactOutputFormat, ExactPcmAdapter, ExactSampleRepresentation},
        format::IntegerPcmFormat,
    };
    let format = IntegerPcmFormat::new(48000, ChannelLayout::STEREO, 24).unwrap();
    let out = ExactOutputFormat::new(
        48000,
        ChannelLayout::STEREO,
        ExactSampleRepresentation::Signed32Le,
        Some(24),
    )
    .unwrap();
    let (mut producer, consumer) = crate::queue::pcm_queue(2, 2, true).unwrap();
    let source = [-8_388_608, 8_388_607, 1, -1];
    producer.write_integer(&source, format).unwrap();
    producer.close_input();
    let signals = Arc::new(Signals::new(1, false, false));
    signals.admitted.store(true, Ordering::Release);
    let renderer = crate::integer_output::render::Renderer::new(
        consumer,
        ExactPcmAdapter::new(format, out).unwrap(),
        signals.clone(),
        2,
    )
    .with_output_channels(4)
    .unwrap();
    let client = Client::new(Renderer::Pcm(renderer), signals.clone(), 8);
    let mut bytes = [0x55; 48];
    let mut list = BufferList {
        count: 1,
        first: AudioBuffer {
            channels: 4,
            size: bytes.len() as u32,
            data: bytes.as_mut_ptr().cast(),
        },
    };
    // SAFETY: test-owned HAL-shaped list and its complete writable backing array.
    assert_eq!(unsafe { render_client(&client, &mut list) }, 0);
    let expected = [i32::MIN, 0x7fffff00, 0, 0, 256, -256, 0, 0, 0, 0, 0, 0]
        .into_iter()
        .flat_map(i32::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(bytes.as_slice(), expected);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 2);
    assert!(signals.source_finished.load(Ordering::Acquire));
    assert_eq!(signals.fault.load(Ordering::Acquire), 0);
}

#[test]
fn invalid_and_retired_hal_buffers_never_publish_or_consume_programme_bits() {
    let (mut producer, consumer) = crate::queue::pcm_queue(2, 2, true).unwrap();
    producer
        .write_samples(&[Payload(0x1234), Payload(0xabcd)])
        .unwrap();
    let signals = Arc::new(Signals::new(1, false, false));
    signals.admitted.store(true, Ordering::Release);
    signals.ready.store(true, Ordering::Release);
    let renderer = Renderer::new(
        consumer,
        Format::new(2_822_400, 2).unwrap(),
        Carrier::Packed24Le,
        signals.clone(),
    );
    let client = Client::new(renderer, signals.clone(), 8);
    let mut bytes = [0x55u8; 48];
    let mut list = BufferList {
        count: 1,
        first: AudioBuffer {
            channels: 1,
            size: 48,
            data: bytes.as_mut_ptr().cast(),
        },
    };
    // SAFETY: this test owns the complete buffer list and writable backing array.
    assert_eq!(unsafe { render_client(&client, &mut list) }, -50);
    assert_eq!(bytes, [0; 48]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 0);
    assert!(signals.error().is_some());
    signals.cancel.store(true, Ordering::Release);
    list.first.channels = 2;
    bytes.fill(0x55);
    // SAFETY: the same exclusive test-owned storage, with a valid frame shape.
    assert_eq!(unsafe { render_client(&client, &mut list) }, 0);
    assert_eq!(bytes, [0; 48]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 0);
    bytes.fill(0x55);
    // SAFETY: late-token clearing touches only the valid HAL-shaped test buffer.
    assert_eq!(unsafe { clear_output(&mut list) }, 0);
    assert_eq!(bytes, [0; 48]);
}
