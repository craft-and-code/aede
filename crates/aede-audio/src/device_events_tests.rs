use super::*;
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
