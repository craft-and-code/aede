use super::*;
fn block(ns: u64, frames: usize) -> Block {
    Block {
        frames,
        capture: cpal::StreamInstant::from_nanos(ns),
    }
}
fn finish(clock: &Clock, ns: u64) -> Result<(), String> {
    let (_, queue) = rtrb::RingBuffer::new(1);
    clock.finish(cpal::StreamInstant::from_nanos(ns), &queue)
}
#[test]
fn missing_input_blocks_cannot_be_concatenated_into_a_valid_capture() {
    let mut clock = Clock::default();
    clock.observe(block(1_000_000_000, 512)).unwrap();
    assert!(clock.observe(block(1_021_333_333, 512)).is_err());
}
#[test]
fn initial_latency_and_variable_block_sizes_preserve_capture_continuity() {
    let mut clock = Clock::default();
    clock.observe(block(10_000_000_000, 256)).unwrap();
    clock.observe(block(10_005_333_333, 1024)).unwrap();
    clock.observe(block(10_026_666_667, 512)).unwrap();
}
#[test]
fn unavailable_repeated_and_reversed_capture_timestamps_are_refused() {
    assert!(Clock::default().observe(block(1_000_000_000, 0)).is_err());
    for next in [1_000_000_000, 999_999_999] {
        let mut clock = Clock::default();
        clock.observe(block(1_000_000_000, 512)).unwrap();
        assert!(clock.observe(block(next, 512)).is_err());
    }
    let mut absent = Clock::default();
    absent.observe(block(0, 512)).unwrap();
    assert!(absent.observe(block(0, 512)).is_err());
    assert!(finish(&absent, 0).is_err());
}
#[test]
fn sub_sample_clock_jitter_is_admitted_but_larger_discontinuities_are_refused() {
    for (frames, delta) in [
        (512, 10_663_875),
        (512, 10_666_584),
        (512, 10_666_875),
        (512, 10_687_500),
        (514, 10_687_500),
    ] {
        let mut clock = Clock::default();
        clock.observe(block(1_000_000_000, frames)).unwrap();
        clock.observe(block(1_000_000_000 + delta, 512)).unwrap();
    }
    for (frames, delta) in [(512, 10_687_501), (514, 10_687_499)] {
        let mut clock = Clock::default();
        clock.observe(block(1_000_000_000, frames)).unwrap();
        assert!(clock.observe(block(1_000_000_000 + delta, 512)).is_err());
    }
}
#[test]
fn a_final_input_stall_longer_than_the_queue_budget_cannot_publish_a_capture() {
    let mut clock = Clock::default();
    for i in 0..256 {
        clock
            .observe(block(1_000_000_000 + i * 512 * 1_000_000_000 / 48000, 512))
            .unwrap();
    }
    assert!(finish(&clock, 5_000_000_000).is_err());
}
#[test]
fn final_freshness_uses_the_queue_budget_without_counting_initial_latency() {
    assert!(finish(&Clock::default(), 5_000_000_000).is_err());
    let mut clock = Clock::default();
    clock.observe(block(10_000_000_000, 480)).unwrap();
    assert!(finish(&clock, 10_036_000_000).is_ok());
    assert!(finish(&clock, 11_010_000_000).is_ok());
    assert!(finish(&clock, 11_010_000_001).is_err());
    assert!(finish(&clock, 9_999_999_999).is_err());
}
#[test]
fn a_zero_capture_origin_is_valid_when_the_stream_clock_advances() {
    let mut clock = Clock::default();
    clock.observe(block(0, 480)).unwrap();
    clock.observe(block(10_000_000, 480)).unwrap();
    assert!(finish(&clock, 36_000_000).is_ok());
}
#[test]
fn samples_wait_for_their_complete_block_metadata() {
    let (mut producer, mut queue) = rtrb::RingBuffer::new(4);
    let (mut blocks, mut metadata) = rtrb::RingBuffer::new(2);
    let mut samples = Vec::new();
    let mut clock = Clock::default();
    producer.push(0.25).unwrap();
    producer.push(0.5).unwrap();
    clock
        .collect(&mut queue, &mut metadata, &mut samples)
        .unwrap();
    assert!(samples.is_empty());
    blocks.push(block(1_000_000_000, 2)).unwrap();
    clock
        .collect(&mut queue, &mut metadata, &mut samples)
        .unwrap();
    assert_eq!(samples, [0.25, 0.5]);
}
#[test]
fn a_timestamp_gap_refuses_the_later_block_before_appending_its_samples() {
    let (mut producer, mut queue) = rtrb::RingBuffer::new(4);
    let (mut blocks, mut metadata) = rtrb::RingBuffer::new(2);
    let mut samples = Vec::new();
    for sample in [0.1, 0.2, 0.3, 0.4] {
        producer.push(sample).unwrap();
    }
    blocks.push(block(1_000_000_000, 2)).unwrap();
    blocks.push(block(1_000_083_333, 2)).unwrap();
    assert!(
        Clock::default()
            .collect(&mut queue, &mut metadata, &mut samples)
            .is_err()
    );
    assert_eq!(samples, [0.1, 0.2]);
}
#[test]
fn incomplete_and_over_budget_capture_blocks_are_refused() {
    for (frames, expected) in [(2, "Incomplete"), (240001, "budget")] {
        let (_producer, mut queue) = rtrb::RingBuffer::new(1);
        let (mut blocks, mut metadata) = rtrb::RingBuffer::new(1);
        blocks.push(block(1_000_000_000, frames)).unwrap();
        let error = Clock::default()
            .collect(&mut queue, &mut metadata, &mut Vec::new())
            .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}
#[test]
fn samples_without_final_block_metadata_invalidate_capture() {
    let (mut producer, mut queue) = rtrb::RingBuffer::new(1);
    let (_blocks, mut metadata) = rtrb::RingBuffer::new(1);
    let mut clock = Clock::default();
    clock.observe(block(1_000_000_000, 480)).unwrap();
    producer.push(0.25).unwrap();
    clock
        .collect(&mut queue, &mut metadata, &mut Vec::new())
        .unwrap();
    let error = clock
        .finish(cpal::StreamInstant::from_nanos(1_036_000_000), &queue)
        .unwrap_err();
    assert!(error.contains("Incomplete"), "{error}");
}
