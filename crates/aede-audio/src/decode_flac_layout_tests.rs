use super::*;
fn body(value: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(((KEY.len() + value.len()) as u32).to_le_bytes());
    bytes.extend(KEY);
    bytes.extend(value);
    bytes
}
#[test]
fn masks_are_bounded_case_insensitive_and_do_not_slice_unicode_or_allocate_unknown_bodies() {
    for value in [b"0x60f".as_slice(), b"0X0000060F"] {
        let bytes = body(value);
        assert_eq!(
            comment(&mut std::io::Cursor::new(&bytes), bytes.len() as u64).unwrap(),
            Some(0x60f)
        );
    }
    for value in [
        b"0xg".as_slice(),
        b"0x100000000",
        b"0x",
        "€1".as_bytes(),
        b"4095",
    ] {
        let bytes = body(value);
        assert!(comment(&mut std::io::Cursor::new(&bytes), bytes.len() as u64).is_err());
    }
    let bytes = body(b"0x60f");
    for end in 0..bytes.len() {
        assert!(comment(&mut std::io::Cursor::new(&bytes), end as u64).is_err());
    }
}
