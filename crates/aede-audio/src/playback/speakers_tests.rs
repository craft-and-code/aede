use super::*;

#[test]
fn session_refuses_to_relabel_unknown_or_nonstandard_small_source_layouts() {
    use crate::{dsp::PcmFormat, playback::PlaybackSession};
    for source in [
        ChannelLayout::Unknown(1),
        ChannelLayout::Unknown(2),
        ChannelLayout::Mask(0x2),
        ChannelLayout::Mask(0x8),
        ChannelLayout::Mask(0x5),
        ChannelLayout::Mask(0x600),
    ] {
        let input = PcmFormat::with_layout(96000, source).unwrap();
        assert!(
            PlaybackSession::new(
                input,
                96000,
                crate::playback::PlaybackProfile::neutral(),
                1.
            )
            .is_err(),
            "source {source:?} must not silently become conventional mono/stereo"
        );
    }
}

#[test]
fn center_mono_media_keeps_clock_and_speaker_words_across_wide_outputs_and_protection() {
    use crate::{
        dsp::PcmFormat,
        playback::{NativeMediaProcessor, PlaybackProfile},
    };
    let frames: Vec<_> = (0..3)
        .map(|n| {
            let mut frame = [0.; 8];
            frame[0] = 0.125 + (n + 1) as f64 * 2_f64.powi(-50);
            frame
        })
        .collect();
    for rate in [44100, 96000, 192000, 384000] {
        let input = PcmFormat::with_layout(rate, ChannelLayout::Mask(0x4)).unwrap();
        for ceiling in [None, Some(-1.)] {
            let mut profile = PlaybackProfile::neutral();
            profile.effects.ceiling_db = ceiling;
            let mut stereo =
                NativeMediaProcessor::new(input, ChannelLayout::STEREO, profile.clone(), 1.)
                    .unwrap();
            let mut reference = stereo.push(&frames, 1.).unwrap();
            reference.extend(stereo.finish(1.).unwrap());
            for mask in [0x7, 0xf, 0x107, 0x37, 0x3f, 0x607, 0x60f, 0x637, 0x63f] {
                let output = ChannelLayout::Mask(mask);
                let mut processor =
                    NativeMediaProcessor::new(input, output, profile.clone(), 1.).unwrap();
                let mut actual = processor.push(&frames, 1.).unwrap();
                actual.extend(processor.finish(1.).unwrap());
                assert_eq!(actual.len(), frames.len());
                for ((frame, reference), source) in actual.iter().zip(&reference).zip(&frames) {
                    if ceiling.is_none() {
                        assert_eq!(reference[0].to_bits(), source[0].to_bits());
                    }
                    for (speaker, sample) in frame.iter().enumerate() {
                        assert_eq!(
                            sample.to_bits(),
                            if speaker == 2 { reference[0] } else { 0. }.to_bits(),
                            "rate {rate}, mask {mask:#x}, ceiling {ceiling:?}, speaker {speaker}"
                        );
                    }
                }
                assert_eq!(processor.diagnostics().sample_rate, rate);
                assert_eq!(processor.diagnostics().output_channels, output.channels());
            }
        }
    }
}

#[test]
fn explicit_stereo_expands_center_mono_and_other_layouts_require_its_speaker() {
    let value = 0.125 + 2_f64.powi(-50);
    let source = [value, 0., 0., 0., 0., 0., 0., 0.];
    let stereo = SpeakerMapper::new(ChannelLayout::Mask(0x4), ChannelLayout::STEREO).unwrap();
    assert_eq!(
        stereo.frame(source).unwrap(),
        [value, value, 0., 0., 0., 0., 0., 0.]
    );
    assert!(SpeakerMapper::new(ChannelLayout::Mask(0x4), ChannelLayout::Mask(0x33)).is_err());
}

#[test]
fn every_conventional_wide_mapping_keeps_speaker_roles_or_refuses_before_audio() {
    let layouts = [
        0xb, 0x7, 0xf, 0x33, 0x603, 0x107, 0x37, 0x3f, 0x607, 0x60f, 0x637, 0x63f,
    ];
    for source_mask in layouts {
        for output_mask in layouts {
            let mapping = SpeakerMapper::new(
                ChannelLayout::Mask(source_mask),
                ChannelLayout::Mask(output_mask),
            );
            if source_mask & !output_mask != 0 {
                assert!(mapping.is_err());
                continue;
            }
            let mapping = mapping.unwrap();
            for (source_slot, speaker) in
                (0..32).filter(|b| source_mask & (1 << b) != 0).enumerate()
            {
                let mut frame = [0.; 8];
                let value = (source_slot + 1) as f64 / 16. + 2_f64.powi(-50);
                frame[source_slot] = value;
                let actual = mapping.frame(frame).unwrap();
                for (slot, target_speaker) in
                    (0..32).filter(|b| output_mask & (1 << b) != 0).enumerate()
                {
                    assert_eq!(
                        actual[slot].to_bits(),
                        (if target_speaker == speaker { value } else { 0. }).to_bits()
                    );
                }
                assert!(
                    actual[output_mask.count_ones() as usize..]
                        .iter()
                        .all(|v| *v == 0.)
                );
            }
        }
    }
}

#[test]
fn bus_parsing_and_mapping_preserve_roles_and_refuse_unknown_positions() {
    let values = [0.01_f64, 0.02, 0.03, 0.04, 0.05, 0.06, 0.07, 0.08];
    let bytes: Vec<_> = values.into_iter().flat_map(f64::to_le_bytes).collect();
    assert_eq!(decode_bus_frames(&bytes, 8, false).unwrap(), vec![values]);
    for channels in [0, 9] {
        assert!(decode_bus_frames(&bytes, channels, false).is_err());
    }
    assert!(decode_bus_frames(&bytes[..31], 8, false).is_err());
    assert!(decode_bus_frames(&f64::NAN.to_le_bytes(), 1, false).is_err());
    assert!(decode_bus_frames(&2_f64.to_le_bytes(), 1, false).is_err());
    assert_eq!(
        decode_bus_frames(&2_f64.to_le_bytes(), 1, true).unwrap()[0][0],
        2.
    );
    let native =
        SpeakerMapper::new(ChannelLayout::Mask(0x63f), ChannelLayout::Mask(0x63f)).unwrap();
    assert_eq!(native.frame(values).unwrap(), values);
    let side = SpeakerMapper::new(ChannelLayout::Mask(0x60f), ChannelLayout::Mask(0x63f)).unwrap();
    assert_eq!(
        side.frame([1., 2., 3., 4., 5., 6., 0., 0.]).unwrap(),
        [1., 2., 3., 4., 0., 0., 5., 6.]
    );
    let stereo = SpeakerMapper::new(ChannelLayout::Mask(0x63f), ChannelLayout::STEREO).unwrap();
    let mut lfe = [0.; 8];
    lfe[3] = 0.5;
    assert_eq!(stereo.frame(lfe).unwrap(), [0.; 8]);
    assert!(SpeakerMapper::new(ChannelLayout::Unknown(8), ChannelLayout::STEREO).is_err());
    assert!(SpeakerMapper::new(ChannelLayout::Mask(0x63f), ChannelLayout::Mask(0x3f)).is_err());
}
