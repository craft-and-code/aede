use super::*;

#[test]
fn explicit_native_stereo_adaptation_keeps_clock_f64_words_and_frame_count() {
    let layout = ChannelLayout::Mask(0x60f);
    for rate in [44100, 48000, 96000, 192000] {
        let input = PcmFormat::with_layout(rate, layout).unwrap();
        assert!(
            NativeMediaProcessor::new(input, ChannelLayout::STEREO, PlaybackProfile::neutral(), 1.)
                .is_err()
        );
        let mut processor =
            NativeMediaProcessor::with_stereo_downmix(input, PlaybackProfile::neutral(), 1.)
                .unwrap();
        let source = [
            0.125 + 2_f64.powi(-45),
            -0.25,
            0.0625,
            0.5,
            0.03125,
            -0.0625,
        ];
        let mut bus = [0.; 8];
        bus[..6].copy_from_slice(&source);
        let mut expected = [0.; 2];
        crate::dsp::StereoDownmixer::new(layout)
            .unwrap()
            .process(&source, &mut expected)
            .unwrap();
        let mut actual = processor.push(&[bus; 17], 1.).unwrap();
        actual.extend(processor.finish(1.).unwrap());
        assert_eq!(actual.len(), 17);
        for frame in actual {
            assert_eq!(frame[..2], expected);
            assert!(frame[2..].iter().all(|v| *v == 0.));
            assert_ne!(frame[0], f64::from(frame[0] as f32));
        }
        assert_eq!(processor.diagnostics().sample_rate, rate);
        assert_eq!(processor.diagnostics().output_channels, 2);
    }
}

#[test]
fn explicit_center_mono_correction_keeps_native_clock_precision_and_speaker_position() {
    for rate in [44100, 96000, 192000, 384000] {
        let input = PcmFormat::with_layout(rate, ChannelLayout::Mask(0x4)).unwrap();
        let output = ChannelLayout::Mask(0x63f);
        let mut correction = crate::dsp::multichannel::Profile::identity(input.layout()).unwrap();
        correction.enabled = true;
        correction.channels[0].inverted = true;
        let mut profile = PlaybackProfile::neutral();
        profile.pre_downmix = Some(std::sync::Arc::new(correction));
        let mut processor = NativeMediaProcessor::new(input, output, profile, 1.).unwrap();
        let samples = [
            0.125 + 2_f64.powi(-45),
            -0.25 - 2_f64.powi(-47),
            0.5 + 2_f64.powi(-46),
        ];
        let frames: Vec<_> = samples
            .iter()
            .map(|sample| {
                let mut frame = [0.; 8];
                frame[0] = *sample;
                frame
            })
            .collect();
        let mut actual = processor.push(&frames, 1.).unwrap();
        actual.extend(processor.finish(1.).unwrap());
        assert_eq!(actual.len(), samples.len());
        for (frame, sample) in actual.iter().zip(samples) {
            for (slot, word) in frame.iter().enumerate() {
                assert_eq!(
                    word.to_bits(),
                    if slot == 2 { -sample } else { 0. }.to_bits()
                );
            }
        }
        assert_eq!(processor.diagnostics().sample_rate, rate);
        assert_eq!(processor.diagnostics().output_channels, 8);
    }
}

#[test]
fn native_finish_keeps_the_complete_cascade_tail_for_each_speaker() {
    use std::sync::Arc;
    for rate in [44100, 48000, 96000] {
        let layout = ChannelLayout::from_mask(0x3f).unwrap();
        let input = PcmFormat::with_layout(rate, layout).unwrap();
        let impulse = Arc::new(crate::dsp::effects::Impulse::new(rate, 1, &[0.5, 0.25]).unwrap());
        let mut pre = crate::dsp::multichannel::Profile::identity(layout).unwrap();
        pre.enabled = true;
        pre.channels[0].impulse = Some(impulse.clone());
        let mut profile = PlaybackProfile {
            pre_downmix: Some(Arc::new(pre)),
            ..Default::default()
        };
        profile.effects.impulse = Some(impulse);
        let mut processor = NativeMediaProcessor::new(input, layout, profile, 1.).unwrap();
        let mut source = [[0.; 8]; 37];
        for (channel, sample) in source[36][..6].iter_mut().enumerate() {
            *sample = 2_f64.powi(-(channel as i32 + 3));
        }
        let mut actual = processor.push(&source[..13], 1.).unwrap();
        actual.extend(processor.push(&source[13..], 1.).unwrap());
        actual.extend(processor.finish(1.).unwrap());
        let mut expected = [[0.; 8]; 39];
        expected[36][0] = source[36][0] * 0.25;
        expected[37][0] = source[36][0] * 0.25;
        expected[38][0] = source[36][0] * 0.0625;
        for channel in 1..6 {
            expected[36][channel] = source[36][channel] * 0.5;
            expected[37][channel] = source[36][channel] * 0.25;
        }
        assert_eq!(
            actual.len(),
            expected.len(),
            "cascade tail changed at {rate} Hz"
        );
        for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
            assert!(
                (actual - expected).abs() < 1e-12,
                "cascade tail sample changed at {rate} Hz: {actual} vs {expected}"
            );
        }
        assert_eq!(processor.diagnostics().sample_rate, rate);
        assert_eq!(processor.diagnostics().output_channels, 6);
    }
}
#[test]
fn native_mono_and_stereo_never_relabel_other_declared_speakers() {
    for mask in [0x8, 0x10, 0xc, 0x30, 0x600] {
        let input = PcmFormat::with_layout(48000, ChannelLayout::from_mask(mask).unwrap()).unwrap();
        assert!(
            NativeMediaProcessor::new(input, ChannelLayout::STEREO, Default::default(), 1.)
                .is_err(),
            "speaker mask {mask:#x} cannot silently become front stereo"
        );
    }
    for channels in [1, 2] {
        let input = PcmFormat::with_layout(48000, ChannelLayout::Unknown(channels)).unwrap();
        assert!(
            NativeMediaProcessor::new(input, ChannelLayout::STEREO, Default::default(), 1.)
                .is_err()
        );
    }
    for mask in [0x1, 0x4, 0x3] {
        let input = PcmFormat::with_layout(48000, ChannelLayout::from_mask(mask).unwrap()).unwrap();
        let mut processor =
            NativeMediaProcessor::new(input, ChannelLayout::STEREO, Default::default(), 1.)
                .unwrap();
        let mut source = [0.; 8];
        source[0] = 0.125 + 2_f64.powi(-42);
        source[1] = if mask == 0x3 { -0.25 } else { 0. };
        let mut expected = source;
        if mask != 0x3 {
            expected[1] = source[0];
        }
        assert_eq!(
            processor.push(&[source; 512], 1.).unwrap(),
            vec![expected; 512]
        );
    }
}
#[test]
fn tone_edits_during_source_filter_warmup_are_not_lost() {
    use std::sync::Arc;
    for mask in [0x3, 0x3f] {
        let layout = ChannelLayout::from_mask(mask).unwrap();
        let input = PcmFormat::with_layout(48000, layout).unwrap();
        let mut pre = crate::dsp::multichannel::Profile::identity(layout).unwrap();
        pre.enabled = true;
        let mut taps = vec![0.; 512];
        taps[0] = 1.;
        pre.channels[0].impulse = Some(Arc::new(
            crate::dsp::effects::Impulse::new(48000, 1, &taps).unwrap(),
        ));
        let profile = PlaybackProfile {
            pre_downmix: Some(Arc::new(pre)),
            ..Default::default()
        };
        let mut live = NativeMediaProcessor::new(input, layout, profile.clone(), 1.).unwrap();
        assert!(live.push(&[[0.; 8]], 1.).unwrap().is_empty());
        let next = PlaybackProfile {
            bass: 6.,
            treble: -3.,
            ..profile
        };
        live.update(next.clone()).unwrap();
        let mut reference = NativeMediaProcessor::new(input, layout, next, 1.).unwrap();
        assert!(reference.push(&[[0.; 8]], 1.).unwrap().is_empty());
        let frames: Vec<_> = (0..4096)
            .map(|i| {
                let mut frame = [0.; 8];
                for (channel, sample) in frame[..usize::from(input.channels())]
                    .iter_mut()
                    .enumerate()
                {
                    *sample = 0.01 * (i as f64 * 0.1 + channel as f64).sin();
                }
                frame
            })
            .collect();
        // Keep the ordinary live-control transition; compare after it has settled.
        for _ in 0..8 {
            assert_eq!(
                live.push(&frames, 1.).unwrap().len(),
                reference.push(&frames, 1.).unwrap().len()
            );
        }
        let actual = live.push(&frames, 1.).unwrap();
        let expected = reference.push(&frames, 1.).unwrap();
        let error = actual
            .iter()
            .zip(&expected)
            .flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()))
            .fold(0., f64::max);
        assert!(
            error < 1e-12,
            "warmup lost tone controls: {error}, mask {mask:#x}"
        );
        assert_eq!(live.diagnostics().sample_rate, 48000);
        assert_eq!(live.diagnostics().output_channels, input.channels());
    }
}
#[test]
fn pending_output_clock_and_protection_do_not_interrupt_native_multichannel_audio() {
    let layout = ChannelLayout::from_mask(0x3f).unwrap();
    let input = PcmFormat::with_layout(48000, layout).unwrap();
    let mut live = NativeMediaProcessor::new(input, layout, Default::default(), 1.).unwrap();
    let frame = [0.125, -0.125, 0.0625, -0.0625, 0.03125, -0.03125, 0., 0.];
    let block = vec![frame; 4096];
    live.push(&block, 1.).unwrap();
    let mut next = PlaybackProfile {
        preamp: -6.,
        ..Default::default()
    };
    next.render.output_rate = Some(96000);
    next.effects.ceiling_db = Some(-3.);
    next.effects.equalizer.enabled = true;
    next.effects.equalizer.bands[0].frequency_hz = 30000.;
    next.effects.equalizer.bands[0].gain_db = 6.;
    live.update(next.clone()).unwrap();
    for _ in 0..8 {
        assert_eq!(live.push(&block, 1.).unwrap().len(), block.len());
    }
    let actual = live.push(&block, 1.).unwrap();
    let gain = 10_f64.powf(-6. / 20.);
    for (actual, original) in actual.last().unwrap().iter().zip(frame) {
        assert!((actual - original * gain).abs() < 1e-12);
    }
    assert_eq!(live.diagnostics().sample_rate, 48000);
    assert_eq!(live.diagnostics().output_channels, 6);
    assert_eq!(live.diagnostics().limiter_latency_frames, 0);
    let admitted = live.active_profile();
    assert_eq!(admitted.preamp, -6.);
    assert_eq!(admitted.render.output_rate, None);
    assert_eq!(admitted.effects.ceiling_db, None);
    assert!(!admitted.effects.equalizer.active());
    assert!(NativeMediaProcessor::new(input, layout, next, 1.).is_err());
}
#[test]
fn native_speaker_padding_keeps_side_rear_centre_and_lfe_in_their_original_slots() {
    let output = ChannelLayout::from_mask(0x63f).unwrap();
    let cases: &[(u32, &[usize])] = &[
        (0x3, &[0, 1]),
        (0x7, &[0, 1, 2]),
        (0xb, &[0, 1, 3]),
        (0x33, &[0, 1, 4, 5]),
        (0x603, &[0, 1, 6, 7]),
        (0x3f, &[0, 1, 2, 3, 4, 5]),
        (0x60f, &[0, 1, 2, 3, 6, 7]),
        (0x637, &[0, 1, 2, 4, 5, 6, 7]),
    ];
    for rate in [44100, 48000, 96000] {
        for &(mask, positions) in cases {
            let layout = ChannelLayout::from_mask(mask).unwrap();
            let input = PcmFormat::with_layout(rate, layout).unwrap();
            let mut source = [0.; 8];
            let mut expected = [0.; 8];
            for (index, &position) in positions.iter().enumerate() {
                let value = (index + 1) as f64 / 16. + 2_f64.powi(-42);
                source[index] = value;
                expected[position] = value;
            }
            let mut dsp = NativeMediaProcessor::new(input, output, Default::default(), 1.).unwrap();
            assert_eq!(dsp.push(&[source; 512], 1.).unwrap(), vec![expected; 512]);
            assert_eq!(dsp.diagnostics().sample_rate, rate);
        }
    }
    let rear_centre =
        PcmFormat::with_layout(48000, ChannelLayout::from_mask(0x107).unwrap()).unwrap();
    assert!(NativeMediaProcessor::new(rear_centre, output, Default::default(), 1.).is_err());
}
#[test]
fn native_media_retains_96k_multichannel_low_bits_and_speaker_order() {
    let layout = ChannelLayout::from_mask(0x3f).unwrap();
    let input = PcmFormat::with_layout(96000, layout).unwrap();
    let mut processor = NativeMediaProcessor::new(input, layout, Default::default(), 1.).unwrap();
    let frame = [0.1 + 2_f64.powi(-40), -0.2, 0.3, -0.4, 0.5, -0.6, 0., 0.];
    let actual = processor.push(&vec![frame; 2048], 1.).unwrap();
    assert_eq!(actual, vec![frame; 2048]);
    assert_ne!(actual[0][0], f64::from(actual[0][0] as f32));
    assert_eq!(processor.diagnostics().output_channels, 6);
    let mut conflicting = PlaybackProfile::default();
    conflicting.render.output_rate = Some(48000);
    assert!(NativeMediaProcessor::new(input, layout, conflicting, 1.).is_err());
    assert!(
        NativeMediaProcessor::new(input, ChannelLayout::STEREO, Default::default(), 1.).is_err()
    );
}
#[test]
fn native_media_refuses_invalid_buses_atomically_and_updates_shared_gain() {
    let mut processor = NativeMediaProcessor::new(
        PcmFormat::new(44100, 2).unwrap(),
        ChannelLayout::STEREO,
        Default::default(),
        1.,
    )
    .unwrap();
    assert!(
        processor
            .push(&[[0., 0., 1., 0., 0., 0., 0., 0.]], 1.)
            .is_err()
    );
    assert!(processor.push(&[[f64::NAN; 8]], 1.).is_err());
    assert_eq!(
        processor
            .push(&[[0.25, -0.25, 0., 0., 0., 0., 0., 0.]], 1.)
            .unwrap(),
        [[0.25, -0.25, 0., 0., 0., 0., 0., 0.]]
    );
    processor
        .update(PlaybackProfile {
            preamp: -6.,
            ..Default::default()
        })
        .unwrap();
    for _ in 0..8 {
        processor
            .push(&vec![[0.25, 0.25, 0., 0., 0., 0., 0., 0.]; 4096], 1.)
            .unwrap();
    }
    assert!(processor.diagnostics().source_gain_db.unwrap() <= -6.);
}
#[test]
fn native_media_drains_the_same_filter_tail_as_a_catalogue_session() {
    use std::sync::Arc;
    let input = PcmFormat::new(44100, 2).unwrap();
    let mut profile = PlaybackProfile::default();
    profile.effects.impulse = Some(Arc::new(
        crate::dsp::effects::Impulse::new(44100, 1, &[0.5, 0.25, 0.125]).unwrap(),
    ));
    let frames = vec![[0.01, -0.01, 0., 0., 0., 0., 0., 0.]; 2048];
    let mut native =
        NativeMediaProcessor::new(input, ChannelLayout::STEREO, profile.clone(), 1.).unwrap();
    let mut actual = native.push(&frames, 1.).unwrap();
    actual.extend(native.finish(1.).unwrap());
    let mut reference = PlaybackSession::new(
        input,
        44100,
        PlaybackProfile {
            legacy: false,
            ..profile
        },
        1.,
    )
    .unwrap();
    reference
        .begin_track(
            0,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )
        .unwrap();
    let flat = frames
        .iter()
        .flat_map(|f| f[..2].iter().copied())
        .collect::<Vec<_>>();
    let mut expected = reference.push_source(&flat, 1.).unwrap().samples.to_vec();
    expected.extend_from_slice(reference.end_track(1.).unwrap().samples);
    expected.extend_from_slice(reference.finish(1.).unwrap().samples);
    assert_eq!(
        actual
            .iter()
            .flat_map(|f| f[..2].iter().copied())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(actual.len() >= frames.len());
}
#[test]
fn repeated_multichannel_filter_edits_keep_one_captured_headroom_reference() {
    let layout = ChannelLayout::from_mask(0x3f).unwrap();
    let input = PcmFormat::with_layout(48000, layout).unwrap();
    let profile = PlaybackProfile::default();
    let mut live = NativeMediaProcessor::new(input, layout, profile.clone(), 1.).unwrap();
    let frame = [0.125, -0.125, 0.0625, -0.0625, 0.03125, -0.03125, 0., 0.];
    let block = vec![frame; 4096];
    live.push(&block, 1.).unwrap();
    let mut next = profile.clone();
    next.effects.impulse = Some(std::sync::Arc::new(
        crate::dsp::effects::Impulse::new(48000, 1, &[2.]).unwrap(),
    ));
    live.update(next.clone()).unwrap();
    live.update(next).unwrap();
    for _ in 0..5 {
        live.push(&block, 1.).unwrap();
    }
    assert_eq!(live.diagnostics().source_gain_db, Some(0.));
    let actual = live.push(&block, 1.).unwrap();
    for (actual, expected) in actual.last().unwrap().iter().zip(frame) {
        assert!((actual - expected).abs() < 1e-12);
    }
    live.update(profile).unwrap();
    for _ in 0..5 {
        live.push(&block, 1.).unwrap();
    }
    let actual = live.push(&block, 1.).unwrap();
    for (actual, expected) in actual.last().unwrap().iter().zip(frame) {
        assert!((actual - expected).abs() < 1e-12);
    }
}

#[test]
fn neutral_native_pcm_keeps_full_scale_low_bits_and_all_speakers_across_uneven_blocks() {
    let words = [i32::MIN, i32::MAX, 1, -1, 0, 0x7fff_ff00, -0x7fff_ff00, 257];
    for rate in [8000, 22050, 44100, 96000, 192000, 384000] {
        for mask in [0x3, 0x7, 0x33, 0x3f, 0x60f, 0x63f] {
            let layout = ChannelLayout::from_mask(mask).unwrap();
            let input = PcmFormat::with_layout(rate, layout).unwrap();
            let mut processor =
                NativeMediaProcessor::new(input, layout, PlaybackProfile::neutral(), 1.).unwrap();
            let expected: Vec<[f64; 8]> = (0..1025)
                .map(|f| {
                    let mut frame = [0.; 8];
                    for (c, sample) in frame[..usize::from(layout.channels())]
                        .iter_mut()
                        .enumerate()
                    {
                        *sample = f64::from(words[(f + c) % words.len()]) / 2147483648.;
                    }
                    frame
                })
                .collect();
            let mut actual = Vec::new();
            let mut position = 0;
            for count in [1, 17, 511, 3, 493] {
                actual.extend(
                    processor
                        .push(&expected[position..position + count], 1.)
                        .unwrap(),
                );
                position += count;
            }
            actual.extend(processor.finish(1.).unwrap());
            assert_eq!(actual, expected, "rate={rate}, mask={mask:#x}");
        }
    }
}
