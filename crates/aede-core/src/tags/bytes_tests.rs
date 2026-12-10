use super::*;

#[test]
fn bitrate_estimates_do_not_wrap_above_the_catalogue_range() {
    let largest_multiple = u64::from(u32::MAX) / 8;
    for (bytes, ms, expected) in [
        (16_000, 1_000, Some(128)),
        (largest_multiple, 1, Some(u32::MAX - 7)),
        (largest_multiple + 1, 1, None),
        (u64::MAX, u64::MAX, Some(8)),
        (16_000, 0, None),
    ] {
        assert_eq!(
            bitrate_kbps(bytes, ms),
            expected,
            "{bytes} bytes in {ms} ms"
        );
    }
}

#[test]
fn cursor_bounds_reads() {
    let data = [1u8, 2, 3];
    let mut c = Cursor::new(&data);
    assert_eq!(c.u16_be(), Some(0x0102));
    assert_eq!(c.remaining(), 1);
    assert_eq!(c.u32_be(), None, "an out-of-bounds read returns None");
    assert_eq!(c.remaining(), 1, "and consumes nothing");
}

#[test]
fn skipping_an_untrusted_length_stays_within_the_buffer() {
    let mut cursor = Cursor::new(&[1, 2, 3]);
    cursor.skip(1);
    cursor.skip(usize::MAX);
    assert_eq!(cursor.position(), 3);
    assert_eq!(cursor.take(1), None);
}

#[test]
fn syncsafe_id3() {
    // 0x00 0x00 0x02 0x01 => 257
    assert_eq!(syncsafe(&[0x00, 0x00, 0x02, 0x01]), 257);
    assert_eq!(syncsafe(&[0x00, 0x00, 0x00, 0x7F]), 127);
    assert_eq!(syncsafe(&[0x00, 0x00, 0x01, 0x00]), 128);
}

#[test]
fn extended80() {
    // 44100 Hz encoded as an 80-bit extended float.
    let bytes = [0x40, 0x0E, 0xAC, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let value = extended80_to_f64(&bytes).unwrap();
    assert!((value - 44100.0).abs() < 0.001, "got {value}");
}
