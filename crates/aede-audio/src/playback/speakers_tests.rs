use super::*;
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
