use super::*;
use crate::queue::pcm_queue;

#[test]
fn callbacks_keep_pcm32_words_and_channel_order_across_pause_and_uneven_blocks() {
    for channels in 1..=8 {
        let words: Vec<_> = (0..57 * channels)
            .map(|n| match n {
                0 => i32::MIN,
                1 => i32::MAX,
                2 => 1,
                3 => -1,
                _ => (n as u32).wrapping_mul(0x9e37_79b9) as i32,
            })
            .collect();
        let pcm: Vec<_> = words.iter().map(|n| f64::from(*n) / 2147483648.).collect();
        let (mut producer, mut consumer) = pcm_queue(channels, 64, false).unwrap();
        assert_eq!(producer.write_samples(&pcm).unwrap(), pcm.len());
        producer.close_input();
        let signals = Signals::default();
        signals.paused.store(false, Ordering::Release);
        let gain = Gain::default();
        let mut quantizer = OutputQuantizer::default();
        let mut actual = Vec::new();
        for (index, frames) in [7, 1, 13, 9, 27].into_iter().enumerate() {
            let mut output = vec![0i32; frames * channels];
            render(&mut output, &mut consumer, &signals, &gain, &mut quantizer);
            actual.extend(output);
            if index == 1 {
                signals.paused.store(true, Ordering::Release);
                let mut paused = vec![i32::MAX; 3 * channels];
                render(&mut paused, &mut consumer, &signals, &gain, &mut quantizer);
                assert!(paused.iter().all(|n| *n == 0));
                assert_eq!(signals.consumed.load(Ordering::Acquire), 8);
                signals.paused.store(false, Ordering::Release);
            }
        }
        assert_eq!(actual, words);
        assert_eq!(signals.consumed.load(Ordering::Acquire), 57);
        assert!(signals.finished.load(Ordering::Acquire));
        assert_eq!(quantizer.stats(), crate::dsp::QuantizationStats::default());
    }
}

#[cfg(feature = "realtime-audit")]
#[test]
fn real_pcm_callbacks_allocate_and_deallocate_nothing_in_all_output_formats() {
    fn check<T: DeviceSample>(processed: bool) {
        for channels in [1, 2, 6, 8] {
            let (mut producer, mut consumer) = pcm_queue::<f64>(channels, 32, false).unwrap();
            producer.write_samples(&vec![0.125; 32 * channels]).unwrap();
            producer.close_input();
            let signals = Signals::default();
            signals.processed.store(processed, Ordering::Release);
            let gain = Gain::default();
            let mut quantizer = OutputQuantizer::default();
            let mut output = vec![T::EQUILIBRIUM; 16 * channels];
            for phase in 0..6 {
                signals.paused.store(phase == 2, Ordering::Release);
                signals.failed.store(phase == 3, Ordering::Release);
                gain.set_muted(phase == 1);
                let audit = crate::realtime_audit::Scope::enter().unwrap();
                render_callback(
                    &mut output,
                    &mut consumer,
                    &signals,
                    &gain,
                    &mut quantizer,
                    CallbackTiming {
                        at: std::time::Duration::from_secs(1),
                        delay: std::time::Duration::from_millis(5),
                        buffer: std::time::Duration::from_millis(1),
                    },
                );
                let stats = audit.finish();
                assert_eq!(
                    (stats.allocations, stats.deallocations),
                    (0, 0),
                    "{channels} channels, phase {phase}: {stats:?}"
                );
            }
        }
    }
    check::<i8>(false);
    check::<i8>(true);
    check::<i16>(false);
    check::<i16>(true);
    check::<cpal::I24>(false);
    check::<cpal::I24>(true);
    check::<i32>(false);
    check::<i32>(true);
    check::<i64>(false);
    check::<i64>(true);
    check::<u8>(false);
    check::<u8>(true);
    check::<u16>(false);
    check::<u16>(true);
    check::<cpal::U24>(false);
    check::<cpal::U24>(true);
    check::<u32>(false);
    check::<u32>(true);
    check::<u64>(false);
    check::<u64>(true);
    check::<f32>(false);
    check::<f32>(true);
    check::<f64>(false);
    check::<f64>(true);
}
#[test]
fn pause_consumes_no_pcm_and_gain_does_not_mutate_queued_source() {
    let (mut tx, mut rx) = pcm_queue::<f64>(2, 4, false).unwrap();
    tx.write_samples(&[0.5, -0.5, 0.25, -0.25]).unwrap();
    tx.close_input();
    let signals = Signals::default();
    let gain = Gain::default();
    let mut out = [9_f64; 2];
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0., 0.]);
    assert_eq!(tx.snapshot().consumed_frames, 0);
    gain.set_volume(0.5);
    signals.paused.store(false, Ordering::Release);
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0.25, -0.25]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 1);
    assert!(!signals.finished.load(Ordering::Acquire));
    gain.set_muted(true);
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0., 0.]);
    assert!(signals.finished.load(Ordering::Acquire));
    gain.set_muted(false);
    assert_eq!(gain.volume(), 0.5);
}
#[test]
fn processed_preview_unmutes_audio_already_queued_at_the_selected_volume() {
    let wave = crate::test_support::Wave::new_f64(&[0.5, -0.5].repeat(16), 2);
    let decoder = PcmStreamDecoder::open_for_playback(&wave.0).unwrap();
    let gain = Gain::default();
    gain.set_volume(0.5);
    gain.set_muted(true);
    let converter = worker::Converter::profiled(
        &decoder,
        decoder.sample_rate,
        2,
        crate::playback::PlaybackProfile::neutral(),
        crate::playback::SourceGain::Unprocessed {
            gain_db: 0.,
            peak: None,
        },
        gain.volume(),
    )
    .unwrap();
    let signals = Signals::default();
    signals.processed.store(true, Ordering::Release);
    signals.paused.store(false, Ordering::Release);
    let (producer, mut consumer) = pcm_queue(2, 64, false).unwrap();
    worker::produce_with_gain(
        decoder,
        converter,
        producer,
        PlaybackSeek::default(),
        &signals,
        &gain,
    )
    .unwrap();

    let mut quantizer = OutputQuantizer::default();
    let mut muted = [i16::MAX; 4];
    render(&mut muted, &mut consumer, &signals, &gain, &mut quantizer);
    assert_eq!(muted, [0; 4]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 2);
    gain.set_muted(false);
    let mut audible = [0_f64; 4];
    render(&mut audible, &mut consumer, &signals, &gain, &mut quantizer);
    assert_eq!(audible, [0.25, -0.25, 0.25, -0.25]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 4);
}

#[test]
fn device_failure_cannot_look_like_completion_or_consume_source() {
    let (mut tx, mut rx) = pcm_queue::<f64>(2, 4, false).unwrap();
    tx.write_samples(&[0.5, 0.5]).unwrap();
    let signals = Signals::default();
    signals.paused.store(false, Ordering::Release);
    signals.failed.store(true, Ordering::Release);
    let mut out = [9_f64; 2];
    render(
        &mut out,
        &mut rx,
        &signals,
        &Gain::default(),
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0., 0.]);
    assert_eq!(tx.snapshot().consumed_frames, 0);
    assert!(!signals.finished.load(Ordering::Acquire));
}
#[test]
fn starvation_does_not_advance_source_clock_and_invalid_volume_is_ignored() {
    let (_tx, mut rx) = pcm_queue::<f64>(2, 4, false).unwrap();
    let signals = Signals::default();
    signals.paused.store(false, Ordering::Release);
    let gain = Gain::default();
    gain.set_volume(f64::NAN);
    assert_eq!(gain.volume(), 1.);
    let mut out = [9_f64; 6];
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0.; 6]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 0);
    assert!(!signals.finished.load(Ordering::Acquire));
}

#[test]
fn i24_full_scale_endpoints_saturate_in_mono_and_stereo() {
    let below_full_scale = f64::from_bits(1_f64.to_bits() - 1);
    for channels in [1, 2] {
        let input: Vec<_> = [-1., 0., below_full_scale, 1.]
            .into_iter()
            .flat_map(|sample| std::iter::repeat_n(sample, channels))
            .collect();
        let (mut tx, mut rx) = pcm_queue::<f64>(channels, 4, false).unwrap();
        assert_eq!(tx.write_samples(&input).unwrap(), input.len());
        tx.close_input();
        let signals = Signals::default();
        signals.paused.store(false, Ordering::Release);
        let mut out = vec![cpal::I24::new(42).unwrap(); 6 * channels];
        render(
            &mut out,
            &mut rx,
            &signals,
            &Gain::default(),
            &mut OutputQuantizer::default(),
        );
        let raw: Vec<_> = out.iter().map(|sample| sample.inner()).collect();
        assert!(
            raw.iter()
                .all(|sample| (-8_388_608..=8_388_607).contains(sample)),
            "{channels}-channel I24 output exceeds its raw range: {raw:?}"
        );
        let expected: Vec<_> = [-8_388_608, 0, 8_388_607, 8_388_607, 0, 0]
            .into_iter()
            .flat_map(|sample| std::iter::repeat_n(sample, channels))
            .collect();
        assert_eq!(raw, expected);
        let snapshot = tx.snapshot();
        assert_eq!(snapshot.consumed_frames, 4);
        assert_eq!(snapshot.queued_frames, 0);
        assert_eq!(snapshot.underrun_frames, 0);
        assert_eq!(snapshot.underrun_callbacks, 0);
        assert!(!snapshot.failed);
        assert_eq!(signals.consumed.load(Ordering::Acquire), 4);
        assert!(signals.finished.load(Ordering::Acquire));
        assert!(!signals.failed.load(Ordering::Acquire));
        assert_eq!(f64::from_bits(signals.level.load(Ordering::Relaxed)), 1.);
    }
}

#[test]
fn i24_gain_mute_pause_and_eof_keep_the_source_clock_and_silence() {
    let (mut tx, mut rx) = pcm_queue::<f64>(2, 3, false).unwrap();
    tx.write_samples(&[1., -1., 1., -1., 1., -1.]).unwrap();
    tx.close_input();
    let signals = Signals::default();
    let gain = Gain::default();
    let mut out = [cpal::I24::new(42).unwrap(); 2];
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out.map(|sample| sample.inner()), [0, 0]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 0);
    assert!(!signals.finished.load(Ordering::Acquire));
    gain.set_volume(0.5);
    signals.paused.store(false, Ordering::Release);
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out.map(|sample| sample.inner()), [4_194_304, -4_194_304]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 1);
    assert!(!signals.finished.load(Ordering::Acquire));
    gain.set_volume(1.);
    gain.set_muted(true);
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out.map(|sample| sample.inner()), [0, 0]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 2);
    assert_eq!(f64::from_bits(signals.level.load(Ordering::Relaxed)), 0.);
    assert!(!signals.finished.load(Ordering::Acquire));
    gain.set_muted(false);
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out.map(|sample| sample.inner()), [8_388_607, -8_388_608]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 3);
    assert!(signals.finished.load(Ordering::Acquire));
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out.map(|sample| sample.inner()), [0, 0]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 3);
    assert_eq!(f64::from_bits(signals.level.load(Ordering::Relaxed)), 0.);
    assert!(signals.finished.load(Ordering::Acquire));
    assert_eq!(tx.snapshot().underrun_frames, 0);
}

#[test]
fn final_worker_guard_full_scale_reaches_valid_i24_output() {
    use crate::{output::worker, test_support::Wave};
    for channels in [1, 2] {
        let input: Vec<_> = [1.5, -1.5]
            .into_iter()
            .flat_map(|sample| std::iter::repeat_n(sample, usize::from(channels)))
            .collect();
        let wave = Wave::new(&input, channels);
        let original = std::fs::read(&wave.0).unwrap();
        let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
        let converter = worker::Converter::new(&decoder, 48_000, channels, 1.).unwrap();
        let (producer, mut consumer) = pcm_queue::<f64>(usize::from(channels), 2, false).unwrap();
        let signals = Signals::default();
        worker::produce(decoder, converter, producer, 0., &signals).unwrap();
        assert!(consumer.input_closed());
        assert_eq!(consumer.available_frames(), 2);
        signals.paused.store(false, Ordering::Release);
        let mut out = vec![cpal::I24::new(42).unwrap(); 3 * usize::from(channels)];
        render(
            &mut out,
            &mut consumer,
            &signals,
            &Gain::default(),
            &mut OutputQuantizer::default(),
        );
        let raw: Vec<_> = out.iter().map(|sample| sample.inner()).collect();
        let expected: Vec<_> = [8_388_607, -8_388_608, 0]
            .into_iter()
            .flat_map(|sample| std::iter::repeat_n(sample, usize::from(channels)))
            .collect();
        assert_eq!(raw, expected);
        assert_eq!(signals.consumed.load(Ordering::Acquire), 2);
        assert!(signals.finished.load(Ordering::Acquire));
        assert_eq!(std::fs::read(&wave.0).unwrap(), original);
    }
}

#[test]
fn floating_output_preserves_positive_full_scale_and_adjacent_samples() {
    let input = [-1., 0., f64::from_bits(1_f64.to_bits() - 1), 1.];
    macro_rules! check {
        ($sample:ty, $expected:expr) => {{
            let (mut tx, mut rx) = pcm_queue::<f64>(1, input.len(), false).unwrap();
            tx.write_samples(&input).unwrap();
            tx.close_input();
            let signals = Signals::default();
            signals.paused.store(false, Ordering::Release);
            let mut out: [$sample; 4] = [9.; 4];
            render(
                &mut out,
                &mut rx,
                &signals,
                &Gain::default(),
                &mut OutputQuantizer::default(),
            );
            assert_eq!(out, $expected);
            assert_eq!(signals.consumed.load(Ordering::Acquire), 4);
            assert!(signals.finished.load(Ordering::Acquire));
        }};
    }
    check!(f64, input);
    check!(f64, input.map(f64::from));
}

#[test]
fn native_integer_output_formats_keep_full_scale_and_digital_silence() {
    macro_rules! check {
        ($sample:ty, $silence:expr) => {{
            let (mut tx, mut rx) = pcm_queue::<f64>(1, 3, false).unwrap();
            tx.write_samples(&[-1., 0., 1.]).unwrap();
            tx.close_input();
            let signals = Signals::default();
            signals.paused.store(false, Ordering::Release);
            let mut out: [$sample; 4] = [9; 4];
            render(
                &mut out,
                &mut rx,
                &signals,
                &Gain::default(),
                &mut OutputQuantizer::default(),
            );
            assert_eq!(out, [<$sample>::MIN, $silence, <$sample>::MAX, $silence]);
            assert_eq!(signals.consumed.load(Ordering::Acquire), 3);
            assert!(signals.finished.load(Ordering::Acquire));
        }};
    }
    check!(i8, 0);
    check!(i16, 0);
    check!(i32, 0);
    check!(i64, 0);
    check!(u8, 128);
    check!(u16, 32_768);
    check!(u32, 2_147_483_648);
    check!(u64, 9_223_372_036_854_775_808);
}

#[test]
fn buffer_xrun_does_not_stop_queued_audio_or_reset_its_clock() {
    let (mut producer, mut consumer) = pcm_queue::<f64>(2, 2, false).unwrap();
    producer.write_samples(&[0.25, -0.25, 0.5, -0.5]).unwrap();
    producer.close_input();
    let signals = Signals::default();
    signals.paused.store(false, Ordering::Release);
    handle_output_error(cpal::ErrorKind::Xrun, &signals);
    assert!(!signals.failed.load(Ordering::Acquire));
    let mut output = [9_f64; 4];
    render(
        &mut output,
        &mut consumer,
        &signals,
        &Gain::default(),
        &mut OutputQuantizer::default(),
    );
    assert_eq!(output, [0.25, -0.25, 0.5, -0.5]);
    assert_eq!(signals.consumed.load(Ordering::Acquire), 2);
    assert!(signals.finished.load(Ordering::Acquire));
}

#[test]
fn unrecoverable_device_notifications_retire_preview_without_consuming_source() {
    for kind in [
        cpal::ErrorKind::DeviceNotAvailable,
        cpal::ErrorKind::HostUnavailable,
        cpal::ErrorKind::PermissionDenied,
        cpal::ErrorKind::StreamInvalidated,
        cpal::ErrorKind::Other,
    ] {
        let (mut producer, mut consumer) = pcm_queue::<f64>(2, 1, false).unwrap();
        producer.write_samples(&[0.5, -0.5]).unwrap();
        producer.close_input();
        let signals = Signals::default();
        signals.paused.store(false, Ordering::Release);
        handle_output_error(kind, &signals);
        handle_output_error(cpal::ErrorKind::Xrun, &signals);
        let mut output = [9_f64; 2];
        render(
            &mut output,
            &mut consumer,
            &signals,
            &Gain::default(),
            &mut OutputQuantizer::default(),
        );
        assert_eq!(output, [0., 0.], "{kind:?}");
        assert_eq!(signals.consumed.load(Ordering::Acquire), 0, "{kind:?}");
        assert!(!signals.finished.load(Ordering::Acquire), "{kind:?}");
        assert!(signals.failed.load(Ordering::Acquire), "{kind:?}");
    }
}

#[test]
fn processed_queue_does_not_apply_volume_twice_and_native_mute_still_silences_immediately() {
    let (mut tx, mut rx) = pcm_queue::<f64>(2, 4, false).unwrap();
    tx.write_samples(&[0.25, -0.25, 0.25, -0.25]).unwrap();
    tx.close_input();
    let signals = Signals::default();
    signals.paused.store(false, Ordering::Release);
    signals.processed.store(true, Ordering::Release);
    let gain = Gain::default();
    gain.set_volume(0.5);
    let mut out = [0.; 2];
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0.25, -0.25]);
    gain.set_muted(true);
    render(
        &mut out,
        &mut rx,
        &signals,
        &gain,
        &mut OutputQuantizer::default(),
    );
    assert_eq!(out, [0., 0.]);
}

#[test]
fn sub_lsb_integer_preview_has_unbiased_dither_instead_of_a_dead_zone() {
    let count = 30000;
    let (mut tx, mut rx) = pcm_queue::<f64>(1, count, false).unwrap();
    tx.write_samples(&vec![0.25 / 32768.; count]).unwrap();
    tx.close_input();
    let signals = Signals::default();
    signals.paused.store(false, Ordering::Release);
    let mut output = vec![0_i16; count];
    render(
        &mut output,
        &mut rx,
        &signals,
        &Gain::default(),
        &mut OutputQuantizer::default(),
    );
    let mean = output.iter().map(|&v| f64::from(v)).sum::<f64>() / count as f64;
    assert!((mean - 0.25).abs() < 0.02, "quarter-LSB mean {mean}");
    assert!(output.iter().any(|&v| v < 0));
    assert!(output.iter().any(|&v| v > 0));
}

#[test]
fn dithered_preview_is_identical_across_callback_splits_and_pause_inserts_no_noise() {
    let input: Vec<_> = (0..3000).map(|n| (n as f64 * 0.13).sin() * 0.125).collect();
    let run = |block: usize| {
        let (mut tx, mut rx) = pcm_queue::<f64>(2, input.len() / 2, false).unwrap();
        tx.write_samples(&input).unwrap();
        tx.close_input();
        let signals = Signals::default();
        signals.processed.store(true, Ordering::Release);
        let mut q = OutputQuantizer::default();
        let gain = Gain::default();
        let mut silence = [9_i16; 8];
        render(&mut silence, &mut rx, &signals, &gain, &mut q);
        assert_eq!(silence, [0; 8]);
        assert_eq!(q.stats().quantized_samples, 0);
        signals.paused.store(false, Ordering::Release);
        let mut out = Vec::new();
        while rx.available_frames() > 0 {
            let mut data = vec![0; (block * 2).min(rx.available_frames() * 2)];
            render(&mut data, &mut rx, &signals, &gain, &mut q);
            out.extend(data);
        }
        let before = q.stats();
        render(&mut silence, &mut rx, &signals, &gain, &mut q);
        assert_eq!(silence, [0; 8]);
        assert_eq!(q.stats(), before);
        out
    };
    assert_eq!(run(137), run(500));
}

#[test]
fn dithered_wide_output_keeps_unused_speakers_and_native_mute_exactly_silent() {
    for channels in [4, 8] {
        let (mut tx, mut rx) = pcm_queue::<f64>(channels, 2, false).unwrap();
        let mut input = vec![0.; channels * 2];
        for frame in input.chunks_exact_mut(channels) {
            frame[..2].copy_from_slice(&[0.125, -0.125]);
        }
        tx.write_samples(&input).unwrap();
        tx.close_input();
        let signals = Signals::default();
        signals.processed.store(true, Ordering::Release);
        signals.paused.store(false, Ordering::Release);
        let gain = Gain::default();
        let mut q = OutputQuantizer::default();
        let mut data = vec![0_i16; channels];
        render(&mut data, &mut rx, &signals, &gain, &mut q);
        assert!(data[0] > 0 && data[1] < 0);
        assert!(data[2..].iter().all(|&value| value == 0));
        assert_eq!(q.stats().quantized_samples, 2);
        gain.set_muted(true);
        let before = q.stats();
        render(&mut data, &mut rx, &signals, &gain, &mut q);
        assert!(data.iter().all(|&value| value == 0));
        assert_eq!(q.stats(), before);
        assert_eq!(signals.consumed.load(Ordering::Acquire), 2);
    }
}

#[test]
fn natural_completion_waits_for_the_last_submitted_host_buffer() {
    use std::time::Duration;
    let ms = Duration::from_millis;
    let (mut tx, mut rx) = pcm_queue::<f64>(2, 1, false).unwrap();
    tx.write_samples(&[0.125, -0.125]).unwrap();
    tx.close_input();
    let signals = Signals::default();
    signals.paused.store(false, Ordering::Release);
    let mut data = [0_i16; 8];
    render_callback(
        &mut data,
        &mut rx,
        &signals,
        &Gain::default(),
        &mut OutputQuantizer::default(),
        CallbackTiming {
            at: ms(10),
            delay: ms(20),
            buffer: ms(5),
        },
    );
    assert_eq!(data, [4096, -4096, 0, 0, 0, 0, 0, 0]);
    assert!(
        !signals.playback_finished(ms(34)),
        "software EOF must not drop the queued final device block"
    );
    assert!(signals.playback_finished(ms(35)));
}

#[test]
fn closing_after_the_last_pcm_callback_keeps_its_deadline_even_while_paused() {
    use std::time::Duration;
    let ms = Duration::from_millis;
    for paused in [false, true] {
        let (mut tx, mut rx) = pcm_queue::<f64>(2, 1, false).unwrap();
        tx.write_samples(&[0.125, -0.125]).unwrap();
        let signals = Signals::default();
        signals.paused.store(false, Ordering::Release);
        signals.processed.store(true, Ordering::Release);
        let mut q = OutputQuantizer::default();
        let mut data = [0_i16; 2];
        render_callback(
            &mut data,
            &mut rx,
            &signals,
            &Gain::default(),
            &mut q,
            CallbackTiming {
                at: ms(10),
                delay: ms(20),
                buffer: ms(5),
            },
        );
        assert!(!signals.playback_finished(ms(100)));
        let stats = q.stats();
        signals.paused.store(paused, Ordering::Release);
        tx.close_input();
        render_callback(
            &mut data,
            &mut rx,
            &signals,
            &Gain::default(),
            &mut q,
            CallbackTiming {
                at: ms(15),
                delay: ms(200),
                buffer: ms(5),
            },
        );
        assert_eq!(data, [0; 2]);
        assert_eq!(q.stats(), stats);
        assert!(!signals.playback_finished(ms(34)));
        assert!(
            signals.playback_finished(ms(35)),
            "terminal deadline with paused={paused}"
        );
        assert_eq!(signals.consumed.load(Ordering::Acquire), 1);
    }
}
