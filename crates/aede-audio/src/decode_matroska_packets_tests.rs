use super::*;
#[test]
fn all_matroska_lacing_modes_preserve_original_packet_boundaries() {
    for data in [
        vec![0x81, 0, 0, 0x02, 2, 2, 1, 10, 11, 12, 13, 14, 15],
        vec![0x81, 0, 0, 0x04, 2, 10, 11, 12, 13, 14, 15],
        vec![0x81, 0, 0, 0x06, 2, 0x82, 0xbe, 10, 11, 12, 13, 14, 15],
    ] {
        let packets = packets(&data).unwrap();
        assert_eq!(packets.concat(), [10, 11, 12, 13, 14, 15]);
        assert_eq!(packets.len(), 3);
    }
    assert!(packets(&[0x81, 0, 0, 0x04, 2, 10]).is_err());
}
#[test]
fn opus_toc_covers_silk_hybrid_celt_and_rejects_excess_duration() {
    for (data, count) in [
        (&[0x00][..], 480),
        (&[0x18][..], 2880),
        (&[0x60][..], 480),
        (&[0x68][..], 960),
        (&[0x80][..], 120),
        (&[0x98][..], 960),
        (&[0x99][..], 1920),
        (&[0x9b, 6][..], 5760),
    ] {
        assert_eq!(opus_frames(data).unwrap(), count);
    }
    assert!(opus_frames(&[]).is_err());
    assert!(opus_frames(&[0x9b, 7]).is_err());
}
