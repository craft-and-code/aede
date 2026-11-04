use super::*;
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
}
