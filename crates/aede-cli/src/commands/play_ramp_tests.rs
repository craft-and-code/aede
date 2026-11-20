use super::*;

#[test]
fn quad_pcm_preserves_each_source_channel_through_shared_ramps_and_pause() {
    let control = Arc::new(Control::default());
    let mut ramp = Ramp::new(8000, 4, 4, 5, control.clone()).unwrap();
    let (mut producer, mut consumer) = aede_audio::queue::pcm_queue(4, 160, false).unwrap();
    let frame = [0.125, -0.25, 0.5, -1.];
    producer.write_samples(&frame.repeat(160)).unwrap();
    let mut output = [0.; 4 * 80];
    ramp.render(
        &mut consumer,
        &mut output,
        0.,
        |x| x,
        Duration::ZERO,
        Duration::ZERO,
    );
    assert_eq!(&output[..4], &[0.; 4]);
    assert_eq!(&output[output.len() - 4..], &frame);
    for values in output.as_chunks::<4>().0 {
        assert_eq!(*values, frame.map(|v| v * values[0] / frame[0]));
    }
    control.request();
    ramp.render(
        &mut consumer,
        &mut output,
        0.,
        |x| x,
        Duration::ZERO,
        Duration::ZERO,
    );
    assert_eq!(producer.snapshot().consumed_frames, 80);
    assert!(output[0] > 0.);
    for values in output.as_chunks::<4>().0 {
        assert_eq!(*values, frame.map(|v| v * values[0] / frame[0]));
    }
    assert_eq!(&output[output.len() - 4..], &[0.; 4]);
}
#[test]
fn stereo_on_wider_devices_keeps_spare_slots_silent_and_counts_hardware_frames() {
    let mut ramp = Ramp::new(48000, 2, 4, 0, Arc::default()).unwrap();
    let (mut producer, mut consumer) = aede_audio::queue::pcm_queue(2, 10, false).unwrap();
    producer
        .write_samples(&[0.1, -0.2, 0.3, -0.4, 0.5, -0.6])
        .unwrap();
    let mut output = [9.; 9];
    ramp.render(
        &mut consumer,
        &mut output,
        0.,
        |x| x,
        Duration::ZERO,
        Duration::ZERO,
    );
    assert_eq!(output, [0.1, -0.2, 0., 0., 0.3, -0.4, 0., 0., 0.]);
    assert_eq!(producer.snapshot().consumed_frames, 2);
}
#[test]
fn configurable_pause_tail_does_not_consume_queued_music_and_waits_for_host_playback() {
    for ms in [0, 5, 50, 100] {
        let control = Arc::new(Control::default());
        let mut ramp = Ramp::new(8000, 2, 2, ms, control.clone()).unwrap();
        let (mut producer, mut consumer) = aede_audio::queue::pcm_queue(2, 4000, false).unwrap();
        producer.write_samples(&vec![0.75; 4000]).unwrap();
        let mut output = vec![0.; 1600];
        ramp.render(
            &mut consumer,
            &mut output,
            0.,
            |s| s,
            Duration::ZERO,
            Duration::from_millis(20),
        );
        assert_eq!(output[0], if ms == 0 { 0.75 } else { 0. });
        let consumed = producer.snapshot().consumed_frames;
        control.request();
        ramp.render(
            &mut consumer,
            &mut output,
            0.,
            |s| s,
            Duration::from_millis(100),
            Duration::from_millis(20),
        );
        assert_eq!(producer.snapshot().consumed_frames, consumed);
        assert!(!control.ready(Duration::from_millis(101)));
        if ms == 100 {
            ramp.render(
                &mut consumer,
                &mut output,
                0.,
                |s| s,
                Duration::from_millis(200),
                Duration::from_millis(20),
            );
        }
        assert!(control.ready(Duration::from_secs(1)));
        assert_eq!(*output.last().unwrap(), 0.);
        control.paused.store(false, Ordering::Release);
        ramp.render(
            &mut consumer,
            &mut output[..16],
            0.,
            |s| s,
            Duration::from_secs(1),
            Duration::ZERO,
        );
        assert!(producer.snapshot().consumed_frames > consumed);
    }
}
#[test]
fn natural_callback_joins_do_not_rearm_the_pcm_ramp() {
    let control = Arc::default();
    let mut ramp = Ramp::new(8000, 1, 1, 5, control).unwrap();
    let (mut producer, mut consumer) = aede_audio::queue::pcm_queue(1, 1000, false).unwrap();
    producer.write_samples(&[0.5; 200]).unwrap();
    let mut first = [0.; 100];
    ramp.render(
        &mut consumer,
        &mut first,
        0.,
        |s| s,
        Duration::ZERO,
        Duration::ZERO,
    );
    let mut next = [0.; 100];
    ramp.render(
        &mut consumer,
        &mut next,
        0.,
        |s| s,
        Duration::ZERO,
        Duration::ZERO,
    );
    assert!(next.iter().all(|s| *s == 0.5));
}
