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
    for input in [true, false] {
        let chosen = configuration(ranges(), input, 1).unwrap();
        assert_eq!(chosen.channels(), 2);
        assert_eq!(chosen.sample_format(), cpal::SampleFormat::I16);
        assert!(configuration(ranges(), input, 2).is_err());
    }
    assert_eq!(
        configuration(ranges(), true, 0).unwrap().sample_format(),
        cpal::SampleFormat::F32
    );
}
