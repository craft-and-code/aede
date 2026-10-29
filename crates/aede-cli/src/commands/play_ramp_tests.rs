use super::*;
#[test]
fn configurable_pause_tail_does_not_consume_queued_music_and_waits_for_host_playback() {
    for ms in [0, 5, 50, 100] {
        let control = Arc::new(Control::default());
        let mut ramp = Ramp::new(8000, 2, ms, control.clone()).unwrap();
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
    let mut ramp = Ramp::new(8000, 1, 5, control).unwrap();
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
