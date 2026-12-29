use super::*;

#[test]
fn explicit_channel_adaptation_prefers_surround_and_keeps_stereo_clock_and_precision() {
    let stereo = config(2, 48000).with_sample_rate(48000);
    let surround = config(6, 48000);
    let output =
        precision_configuration_adapting_channels(stereo, [config(2, 48000)], 6, 24).unwrap();
    assert_eq!(output.channels(), 2);
    assert_eq!(output.sample_rate(), 48000);
    assert!(pcm_precision_bits(output.sample_format()) >= 24);
    let output =
        precision_configuration_adapting_channels(stereo, [config(2, 48000), surround], 6, 24)
            .unwrap();
    assert_eq!(output.channels(), 6);
    assert!(precision_configuration_adapting_channels(stereo, [config(2, 96000)], 6, 32).is_none());
}
fn config(channels: u16, rate: u32) -> cpal::SupportedStreamConfigRange {
    cpal::SupportedStreamConfigRange::new(
        channels,
        rate,
        rate,
        cpal::SupportedBufferSize::Unknown,
        cpal::SampleFormat::F32,
    )
}
#[test]
fn stereo_sources_can_use_a_four_output_interface_without_a_stereo_device_format() {
    let default = config(4, 48000).with_sample_rate(48000);
    let ranges = || [44100, 48000, 96000].map(|rate| config(4, rate));
    for requested in [None, Some(44100), Some(96000)] {
        let chosen = padded_stereo_configuration(default, ranges(), requested, true)
            .expect("the first output pair carries stereo; the other pair stays silent");
        assert_eq!(chosen.channels(), 4);
        assert_eq!(chosen.sample_rate(), requested.unwrap_or(48000));
    }
    assert!(padded_stereo_configuration(default, ranges(), Some(192000), true).is_none());
    assert_eq!(
        padded_stereo_configuration(default, ranges(), Some(192000), false)
            .unwrap()
            .sample_rate(),
        48000
    );
}
#[test]
fn a_default_mono_route_does_not_hide_a_supported_stereo_or_front_pair_route() {
    let default = config(1, 48_000).with_sample_rate(48_000);
    for (widths, expected) in [
        (vec![1, 4, 2], Some(2)),
        (vec![1, 8, 4], Some(4)),
        (vec![1], None),
    ] {
        let output = stereo_replacement(
            default,
            widths.into_iter().map(|channels| config(channels, 48_000)),
            Some(default.sample_rate()),
            Some(48_000),
            true,
        );
        assert_eq!(output.map(|config| config.channels()), expected);
        assert!(output.is_none_or(|config| config.sample_rate() == 48_000));
    }

    assert!(
        stereo_replacement(
            default,
            [config(2, 96_000), config(4, 96_000)],
            Some(default.sample_rate()),
            Some(48_000),
            true,
        )
        .is_none()
    );
}

#[test]
fn padded_stereo_chooses_the_narrowest_supported_interface_and_refuses_invalid_widths() {
    let default = config(8, 48000).with_sample_rate(48000);
    let chosen = padded_stereo_configuration(
        default,
        [config(8, 48000), config(4, 48000), config(6, 48000)],
        None,
        true,
    )
    .unwrap();
    assert_eq!(chosen.channels(), 4);
    for channels in [0, 1, 2, 9] {
        let invalid = config(channels, 48000);
        assert!(
            padded_stereo_configuration(invalid.with_sample_rate(48000), [invalid], None, false)
                .is_none()
        );
    }
}
#[test]
fn native_speaker_negotiation_preserves_exact_channels_without_inventing_an_upmix() {
    let configs = || {
        [2, 6, 8].map(|channels| {
            cpal::SupportedStreamConfigRange::new(
                channels,
                44100,
                96000,
                cpal::SupportedBufferSize::Unknown,
                cpal::SampleFormat::F32,
            )
        })
    };
    for channels in [2, 6, 8] {
        let chosen =
            source_configuration(configs(), channels, 48000, cpal::SampleFormat::F32).unwrap();
        assert_eq!(chosen.channels(), channels);
        assert_eq!(chosen.sample_rate(), 48000);
    }
    assert!(source_configuration(configs(), 7, 48000, cpal::SampleFormat::F32).is_none());
    assert!(source_configuration(configs(), 8, 192000, cpal::SampleFormat::F32).is_none());
    assert!(
        source_configuration([config(6, 768_000)], 6, 768_000, cpal::SampleFormat::F32).is_none()
    );
}
#[test]
fn pcm_negotiation_ignores_dsd_even_when_the_device_prefers_it() {
    let make_dsd = |channels| {
        cpal::SupportedStreamConfigRange::new(
            channels,
            48000,
            48000,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::DsdU8,
        )
    };
    for channels in [2, 6, 8] {
        let dsd = make_dsd(channels);
        let chosen = source_configuration(
            [config(channels, 48000), dsd],
            channels,
            48000,
            cpal::SampleFormat::DsdU8,
        )
        .unwrap();
        assert_eq!(chosen.sample_format(), cpal::SampleFormat::F32);
        assert!(source_configuration([dsd], channels, 48000, cpal::SampleFormat::DsdU8).is_none());
    }
    let default = make_dsd(4).with_sample_rate(48000);
    let padded =
        padded_stereo_configuration(default, [make_dsd(4), config(6, 48000)], None, true).unwrap();
    assert_eq!(padded.channels(), 6);
    assert_eq!(padded.sample_format(), cpal::SampleFormat::F32);
    assert!(padded_stereo_configuration(default, [make_dsd(4)], None, false).is_none());

    let default = make_dsd(2).with_sample_rate(48000);
    assert!(choose_pcm_clock(default, None, false).is_err());
    assert!(choose_pcm_clock(default, Some(default), true).is_err());
}

#[test]
fn native_precision_selection_uses_an_available_24_bit_path_at_the_original_clock() {
    for channels in [2, 6] {
        let ranges = || {
            [cpal::SampleFormat::I16, cpal::SampleFormat::F32].map(|format| {
                cpal::SupportedStreamConfigRange::new(
                    channels,
                    96000,
                    96000,
                    cpal::SupportedBufferSize::Unknown,
                    format,
                )
            })
        };
        let chosen =
            source_configuration(ranges(), channels, 96000, cpal::SampleFormat::I16).unwrap();
        let output = precision_configuration(chosen, ranges(), channels, 24).unwrap();
        assert_eq!(output.sample_rate(), 96000);
        assert_eq!(output.channels(), channels);
        assert_eq!(output.sample_format(), cpal::SampleFormat::F32);
        assert!(precision_configuration(chosen, [config(channels, 48000)], channels, 24).is_none());
    }
}
#[test]
fn native_stereo_uses_a_wider_output_instead_of_an_available_mono_fallback() {
    let chosen = config(1, 44100).with_sample_rate(44100);
    let output = precision_configuration(chosen, [config(4, 44100)], 2, 16).unwrap();
    assert_eq!(output.channels(), 4);
    assert_eq!(output.sample_rate(), 44100);
}

#[test]
fn pcm_precision_does_not_confuse_container_bits_with_significant_bits() {
    assert_eq!(pcm_precision_bits(cpal::SampleFormat::I24), 24);
    assert_eq!(pcm_precision_bits(cpal::SampleFormat::U24), 24);
    assert_eq!(pcm_precision_bits(cpal::SampleFormat::F32), 24);
    assert_eq!(pcm_precision_bits(cpal::SampleFormat::F64), 53);
    assert_eq!(pcm_precision_bits(cpal::SampleFormat::DsdU32), 0);
}
