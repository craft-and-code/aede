use super::*;
use crate::{queue::pcm_queue, test_support::Wave};

#[test]
fn native_flac_preview_seek_starts_on_the_requested_sample_inside_a_packet() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/integer32/pcm32-2ch.flac");
    let render = |start: usize| {
        let rate = PcmStreamDecoder::open_for_playback(&path)
            .unwrap()
            .sample_rate;
        let offset = (start as f64 + 0.25) / f64::from(rate);
        let (decoder, seek) =
            PcmStreamDecoder::open_at_playback_offset(&path, offset, &|| Ok(())).unwrap();
        let converter = Converter::new(&decoder, rate, 2, 1.).unwrap();
        let (producer, mut consumer) = pcm_queue(2, 8192, false).unwrap();
        let signals = Signals::at_source_frame(seek.target_frames);
        produce_with_gain(
            decoder,
            converter,
            producer,
            seek,
            &signals,
            &Gain::default(),
        )
        .unwrap();
        assert_eq!(
            signals.position_secs(rate, rate),
            start as f64 / f64::from(rate)
        );
        let mut output = vec![0.; consumer.available_frames() * 2];
        consumer.render_mapped(&mut output, 0., |value| value);
        output
    };
    let whole = render(0);
    assert_eq!(whole.len(), 4233 * 2);
    assert_eq!(render(4200), whole[4200 * 2..]);
}

#[test]
fn preview_seek_uses_source_frame_boundaries_and_stops_its_cursor_at_eof() {
    let wave = Wave::new_f64(&[0.25; 10], 2);
    let rate = 48_000;
    for (target, position, suffix) in [(2.25, 2, 3), (5.25, 5, 0), (12.25, 5, 0)] {
        let (decoder, seek) = PcmStreamDecoder::open_at_playback_offset(
            &wave.0,
            target / f64::from(rate),
            &|| Ok(()),
        )
        .unwrap();
        let converter = Converter::new(&decoder, rate, 2, 1.).unwrap();
        let (producer, consumer) = pcm_queue(2, 16, false).unwrap();
        let signals = Signals::at_source_frame(seek.target_frames);
        produce_with_gain(
            decoder,
            converter,
            producer,
            seek,
            &signals,
            &Gain::default(),
        )
        .unwrap();

        assert!(consumer.input_closed());
        assert_eq!(consumer.available_frames(), suffix);
        assert_eq!(
            signals.position_secs(rate, rate),
            f64::from(position) / f64::from(rate)
        );
    }
}

#[test]
fn preview_seek_does_not_count_rounded_resampler_output_past_the_source_end() {
    use crate::playback::{PlaybackProfile, SourceGain};
    let wave = Wave::new_f64(&[0.125; 8], 1);
    let source_rate = 48_000;
    let output_rate = 44_100;
    for profiled in [false, true] {
        let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
        let converter = if profiled {
            Converter::profiled(
                &decoder,
                output_rate,
                1,
                PlaybackProfile::neutral(),
                SourceGain::Unprocessed {
                    gain_db: 0.,
                    peak: None,
                },
                1.,
            )
        } else {
            Converter::new(&decoder, output_rate, 1, 1.)
        }
        .unwrap();
        let (producer, mut consumer) = pcm_queue(1, 16, false).unwrap();
        let seek = PlaybackSeek {
            target_frames: 3,
            discard_frames: 3,
        };
        let signals = Signals::at_source_frame(seek.target_frames);
        produce_with_gain(
            decoder,
            converter,
            producer,
            seek,
            &signals,
            &Gain::default(),
        )
        .unwrap();

        assert!(consumer.input_closed());
        assert_eq!(consumer.available_frames(), 5);
        assert_eq!(
            signals.position_secs(source_rate, output_rate),
            3. / f64::from(source_rate)
        );
        consumer.render_mapped(&mut [0.; 5], 0., |sample| sample);
        assert_eq!(consumer.consumed_frames(), 5);
        signals
            .consumed
            .store(consumer.consumed_frames(), Ordering::Release);
        assert_eq!(
            signals.position_secs(source_rate, output_rate),
            8. / f64::from(source_rate)
        );
    }
}

#[test]
fn stereo_effects_on_wide_devices_match_a_stereo_device() {
    let input: Vec<_> = (0..64)
        .flat_map(|i| [0.1 * (i as f64 * 0.1).sin(), 0.05])
        .collect();
    let wave = Wave::with_layout_f64(&input, 3);
    let mut profile = crate::playback::PlaybackProfile::neutral();
    profile.effects.crossfeed = 0.4;
    profile.effects.impulse = Some(Arc::new(
        crate::dsp::effects::Impulse::new(48000, 2, &[0.5, 0.25, 0.125, -0.0625]).unwrap(),
    ));
    profile.effects.equalizer.enabled = true;
    profile.effects.equalizer.band_count = 1;
    profile.effects.equalizer.bands[0] =
        crate::dsp::equalizer::Band::new(crate::dsp::equalizer::FilterKind::Bell, 1000., 3., 1.)
            .unwrap();
    let mut right = profile.effects.equalizer.clone();
    right.bands[0].gain_db = -3.;
    profile.effects.equalizer.right = Some(Box::new(right));
    profile.effects.equalizer.channels_linked = false;
    let render = |channels| {
        let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
        let converter = Converter::profiled(
            &decoder,
            48000,
            channels,
            profile.clone(),
            crate::playback::SourceGain::Unprocessed {
                gain_db: 0.,
                peak: Some(0.1),
            },
            1.,
        )
        .unwrap();
        assert_eq!(converter.dsp_channels(), 2);
        let (producer, mut consumer) = pcm_queue(usize::from(channels), 2048, false).unwrap();
        let signals = Signals::default();
        produce(decoder, converter, producer, 0., &signals).unwrap();
        assert_eq!(
            signals.diagnostics.lock().unwrap().unwrap().output_channels,
            2
        );
        let mut output = vec![0.; consumer.available_frames() * usize::from(channels)];
        consumer.render_mapped(&mut output, 0., |v| v);
        output
    };
    for channels in [0, 9] {
        let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
        assert!(
            Converter::profiled(
                &decoder,
                48000,
                channels,
                profile.clone(),
                crate::playback::SourceGain::Unprocessed {
                    gain_db: 0.,
                    peak: None
                },
                1.
            )
            .is_err()
        );
    }
    let stereo = render(2);
    for channels in 3..=8 {
        let wide = render(channels);
        let channels = usize::from(channels);
        assert_eq!(wide.len() / channels, stereo.len() / 2);
        for (wide, stereo) in wide.chunks_exact(channels).zip(stereo.as_chunks::<2>().0) {
            assert_eq!(&wide[..2], stereo);
            assert!(wide[2..].iter().all(|&value| value == 0.));
        }
    }
}

#[test]
fn profiled_mono_preview_applies_the_correction_for_the_declared_source_speaker() {
    use crate::{
        dsp::{ChannelLayout, multichannel},
        playback::{PlaybackProfile, SourceGain},
    };

    let input = [0.125, -0.25, 0.0625];
    for mask in [0x1, 0x4] {
        let wave = Wave::with_layout_f64(&input, mask);
        let decoder = PcmStreamDecoder::open_for_playback(&wave.0).unwrap();
        assert_eq!(decoder.channel_mask, Some(mask));
        let mut correction = multichannel::Profile::identity(ChannelLayout::Mask(mask)).unwrap();
        correction.enabled = true;
        correction.channels[0].inverted = true;
        let mut profile = PlaybackProfile::neutral();
        profile.pre_downmix = Some(Arc::new(correction));
        let converter = Converter::profiled(
            &decoder,
            48_000,
            2,
            profile,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
            1.,
        )
        .unwrap();
        let (producer, mut consumer) = pcm_queue(2, 32, false).unwrap();
        produce(decoder, converter, producer, 0., &Signals::default()).unwrap();
        assert!(consumer.input_closed());
        assert_eq!(consumer.available_frames(), input.len());
        let mut output = [0.; 6];
        consumer.render_mapped(&mut output, 0., |sample| sample);
        for (frame, sample) in output.as_chunks::<2>().0.iter().zip(input) {
            assert_eq!(frame, &[-sample, -sample]);
        }
    }
}

#[test]
fn unprofiled_wide_preview_starts_at_the_requested_volume() {
    for (mask, output_channels) in [(0x3_u32, 4), (0x3, 8), (0x63f, 8)] {
        let channels = mask.count_ones() as usize;
        let wave = Wave::with_layout_f64(&vec![0.25; 64 * channels], mask);
        for volume in [0., 0.25, 1.] {
            let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
            let gain = Gain::default();
            gain.set_volume(volume);
            let converter =
                Converter::new(&decoder, 48000, output_channels, gain.volume()).unwrap();
            let (producer, mut consumer) =
                pcm_queue(usize::from(output_channels), 256, false).unwrap();
            produce_with_gain(
                decoder,
                converter,
                producer,
                PlaybackSeek::default(),
                &Signals::default(),
                &gain,
            )
            .unwrap();
            let mut output = vec![0.; usize::from(output_channels)];
            consumer.render_mapped(&mut output, 0., |v| v);
            let mut expected = vec![0.; usize::from(output_channels)];
            expected[..channels].fill(0.25 * volume);
            assert_eq!(
                output, expected,
                "startup must retain the requested volume and silent unused speakers"
            );
        }
    }
}
#[test]
fn native_eight_channel_preview_preserves_original_frames_and_excludes_filter_tail() {
    let mut input = vec![0.; 257 * 8];
    for (ch, sample) in input[256 * 8..].iter_mut().enumerate() {
        *sample = (ch + 1) as f64 / 100.;
    }
    let wave = Wave::with_layout_f64(&input, 0x63f);
    for rate in [48000, 44100] {
        let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
        assert_eq!(decoder.channel_mask, Some(0x63f));
        let mut profile = crate::playback::PlaybackProfile::neutral();
        profile.effects.impulse = Some(Arc::new(
            crate::dsp::effects::Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
        ));
        profile.effects.ceiling_db = Some(-1.);
        let converter = Converter::profiled(
            &decoder,
            rate,
            8,
            profile,
            crate::playback::SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
            1.,
        )
        .unwrap();
        assert_eq!(converter.dsp_channels(), 8);
        let (producer, consumer) = pcm_queue(8, 4096, false).unwrap();
        let signals = Signals::default();
        produce(decoder, converter, producer, 0., &signals).unwrap();
        assert!(consumer.input_closed());
        let programme = (257_u64 * u64::from(rate)).div_ceil(48000);
        assert_eq!(signals.programme_frames.load(Ordering::Acquire), programme);
        assert!(consumer.available_frames() > programme as usize);
        assert!(
            signals
                .diagnostics
                .lock()
                .unwrap()
                .unwrap()
                .limiter
                .is_some()
        );
    }
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut converter = Converter::new(&decoder, 48000, 8, 1.).unwrap();
    assert_eq!(converter.adapt(&input, false).unwrap(), input);
    let mut stereo = Converter::new(&decoder, 48000, 2, 1.).unwrap();
    assert_eq!(stereo.adapt(&input, false).unwrap().len(), 257 * 2);
}
#[test]
fn minimal_same_format_keeps_source_samples_without_normalization_or_eq() {
    let input = [0.001, -0.001, 0.5, -0.5];
    let wave = Wave::new_f64(&input, 2);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut converter = Converter::new(&decoder, 48_000, 2, 1.).unwrap();
    assert_eq!(converter.adapt(&input, false).unwrap(), &input);
    assert!(converter.adapt(&[], true).unwrap().is_empty());
}
#[test]
fn mono_duplication_and_stereo_fold_down_keep_complete_frames() {
    let wave = Wave::new_f64(&[0.25, -0.5], 1);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut converter = Converter::new(&decoder, 48_000, 2, 1.).unwrap();
    assert_eq!(
        converter.adapt(&[0.25, -0.5], false).unwrap(),
        &[0.25, 0.25, -0.5, -0.5]
    );
    let wave = Wave::new_f64(&[0.5, -0.5, 0.25, 0.75], 2);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut converter = Converter::new(&decoder, 48_000, 1, 1.).unwrap();
    assert_eq!(
        converter.adapt(&[0.5, -0.5, 0.25, 0.75], false).unwrap(),
        &[0., 0.5]
    );
}
#[test]
fn conversion_uses_the_shared_streaming_resampler_and_flushes_its_tail() {
    let input = vec![0.; 4096];
    let wave = Wave::new_f64(&input, 1);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut converter = Converter::new(&decoder, 44_100, 1, 1.).unwrap();
    let mut frames = 0;
    for chunk in input.chunks(257) {
        let out = converter.adapt(chunk, false).unwrap();
        assert!(out.iter().all(|v| v.is_finite()));
        frames += out.len();
    }
    frames += converter.adapt(&[], true).unwrap().len();
    assert_eq!(frames, (4096_usize * 44_100).div_ceil(48_000));
}
#[test]
fn a_full_queue_can_be_cancelled_without_consumption_or_further_publication() {
    let (mut producer, _consumer) = pcm_queue::<f64>(2, 1, false).unwrap();
    producer.write_samples(&[0.25, 0.25]).unwrap();
    let before = producer.snapshot();
    let signals = Signals::default();
    signals.cancel.store(true, Ordering::Release);
    publish(&mut producer, &[0.5, 0.5], &signals).unwrap();
    assert_eq!(producer.snapshot(), before);
}
#[test]
fn prefix_seek_discards_original_frames_and_only_publishes_the_remaining_audio() {
    let input = [0., 0.1, 0.2, 0.3, 0.4, 0.5];
    let wave = Wave::new_f64(&input, 1);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let converter = Converter::new(&decoder, 48_000, 1, 1.).unwrap();
    let (producer, mut consumer) = pcm_queue::<f64>(1, 16, false).unwrap();
    produce(
        decoder,
        converter,
        producer,
        3. / 48_000.,
        &Signals::default(),
    )
    .unwrap();
    let mut out = [9.; 4];
    consumer.render_mapped(&mut out, 0., |v| v);
    assert_eq!(out, [0.3, 0.4, 0.5, 0.]);
    assert_eq!(consumer.consumed_frames(), 3);
    assert!(consumer.input_closed());
}
#[test]
fn decode_failure_never_closes_input_as_a_successful_eof() {
    let wave = Wave::new_f64(&[f64::NAN, 0.], 2);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let converter = Converter::new(&decoder, 48_000, 2, 1.).unwrap();
    let (producer, consumer) = pcm_queue::<f64>(2, 16, false).unwrap();
    assert!(produce(decoder, converter, producer, 0., &Signals::default()).is_err());
    assert!(!consumer.input_closed());
    assert_eq!(consumer.available_frames(), 0);
}

#[test]
fn cancelling_an_in_flight_full_queue_retires_the_decoder_without_a_successful_eof() {
    use std::time::{Duration, Instant};
    let wave = Wave::new_f64(&vec![0.25; 4096], 1);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let converter = Converter::new(&decoder, 48_000, 1, 1.).unwrap();
    let (producer, consumer) = pcm_queue::<f64>(1, 2, false).unwrap();
    let signals = Arc::new(Signals::default());
    let held = signals.clone();
    let (done, result) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = done.send(produce(decoder, converter, producer, 0., &held));
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while consumer.available_frames() < 2 && Instant::now() < deadline {
        std::thread::yield_now();
    }
    let full = consumer.available_frames() == 2;
    let running = result.try_recv().is_err();
    // Always retire the worker before asserting, including on a failed setup.
    signals.cancel.store(true, Ordering::Release);
    let retired = result.recv_timeout(Duration::from_secs(5));
    if retired.is_ok() {
        worker.join().unwrap();
    }
    assert!(full, "worker did not fill the bounded queue");
    assert!(
        running,
        "a full paused queue must retain its worker until cancellation"
    );
    assert!(retired.unwrap().is_ok());
    assert_eq!(consumer.available_frames(), 2);
    assert_eq!(consumer.consumed_frames(), 0);
    assert!(
        !consumer.input_closed(),
        "cancellation must not claim natural EOF"
    );
}

#[test]
fn profiled_preview_is_identical_to_the_shared_session_and_counts_only_programme_frames() {
    use crate::playback::{PlaybackProfile, PlaybackSession, SourceGain};
    let input: Vec<f64> = (0..514).map(|n| 0.1 * (n as f64 * 0.13).sin()).collect();
    let wave = Wave::new_f64(&input, 2);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut profile = PlaybackProfile::neutral();
    profile.effects.ceiling_db = Some(-1.);
    profile.effects.crossfeed = 0.5;
    profile.effects.impulse = Some(std::sync::Arc::new(
        crate::dsp::effects::Impulse::new(44100, 1, &[0.5, 0.25, 0.125]).unwrap(),
    ));
    let source = SourceGain::Unprocessed {
        gain_db: 0.,
        peak: Some(0.1),
    };
    let mut converter =
        Converter::profiled(&decoder, 44100, 2, profile.clone(), source, 0.5).unwrap();
    let mut session = PlaybackSession::new(
        crate::dsp::PcmFormat::new(48000, 2).unwrap(),
        44100,
        profile,
        0.5,
    )
    .unwrap();
    session.begin_track(0, source).unwrap();
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for (chunk, volume) in input.chunks(128).zip([0.5, 0.25, 0.25, 0.25, 0.25]) {
        actual.extend_from_slice(converter.adapt_volume(chunk, false, volume).unwrap());
        expected.extend_from_slice(session.push_source(chunk, volume).unwrap().samples);
    }
    actual.extend_from_slice(converter.adapt_volume(&[], true, 0.25).unwrap());
    expected.extend_from_slice(session.end_track(0.25).unwrap().samples);
    expected.extend_from_slice(session.finish(0.25).unwrap().samples);
    assert_eq!(actual, expected);
    assert_eq!(converter.programme, (257u64 * 44100).div_ceil(48000));
    assert_eq!(actual.len() / 2, converter.programme as usize + 2);
}

#[test]
fn a_filter_update_queued_before_source_eof_drains_its_tail_without_extending_programme_time() {
    use crate::playback::{PlaybackProfile, SourceGain};
    let input = vec![0.1; 2000];
    let wave = Wave::new_f64(&input, 2);
    let decoder = PcmStreamDecoder::open(&wave.0).unwrap();
    let mut converter = Converter::profiled(
        &decoder,
        48000,
        2,
        PlaybackProfile::neutral(),
        SourceGain::Unprocessed {
            gain_db: 0.,
            peak: Some(0.1),
        },
        1.,
    )
    .unwrap();
    let (mut producer, _consumer) = pcm_queue::<f64>(2, 4096, false).unwrap();
    let signals = Signals::default();
    converter
        .emit(&mut producer, &input, false, 1., &signals)
        .unwrap();
    let mut effects = crate::dsp::effects::Profile::default();
    effects.impulse = Some(std::sync::Arc::new(
        crate::dsp::effects::Impulse::new(48000, 1, &[0., 0., 1.]).unwrap(),
    ));
    assert!(signals.effects.lock().unwrap().submit(effects).unwrap());
    converter
        .emit(&mut producer, &[], true, 1., &signals)
        .unwrap();
    assert_eq!(
        producer.snapshot().queued_frames,
        1002,
        "the accepted final IR must drain its causal response"
    );
    assert_eq!(
        converter.programme, 1000,
        "causal tail must not become heard programme time"
    );
}
