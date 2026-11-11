use super::*;
fn ranges() -> Vec<cpal::SupportedStreamConfigRange> {
    vec![
        cpal::SupportedStreamConfigRange::new(
            1,
            48000,
            48000,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::F32,
        ),
        cpal::SupportedStreamConfigRange::new(
            2,
            48000,
            48000,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::I16,
        ),
    ]
}
#[test]
fn selected_input_and_output_channels_are_part_of_format_negotiation() {
    let chosen = configuration(ranges(), 1).unwrap();
    assert_eq!(chosen.channels(), 2);
    assert_eq!(chosen.sample_format(), cpal::SampleFormat::I16);
    assert!(configuration(ranges(), 2).is_err());
    assert_eq!(
        configuration(ranges(), 0).unwrap().sample_format(),
        cpal::SampleFormat::F32
    );
}

#[test]
fn a_four_channel_interface_can_measure_its_first_speaker_pair() {
    let configs = vec![cpal::SupportedStreamConfigRange::new(
        4,
        48000,
        48000,
        cpal::SupportedBufferSize::Unknown,
        cpal::SampleFormat::F32,
    )];
    for channel in [0, 1] {
        let chosen = configuration(configs.clone(), channel).unwrap();
        assert_eq!(chosen.channels(), 4);
        assert_eq!(chosen.sample_format(), cpal::SampleFormat::F32);
    }
}
