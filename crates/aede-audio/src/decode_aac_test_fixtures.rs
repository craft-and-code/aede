//! Owned MP4 variants preserve absolute chunk offsets and original access units.

pub(super) fn after_uuid() -> Vec<u8> {
    let mut audio = include_bytes!("../tests/fixtures/native-aac/stereo48.m4a").to_vec();
    let tables: Vec<_> = audio
        .windows(4)
        .enumerate()
        .filter(|(_, b)| *b == b"stco")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(tables.len(), 1);
    let at = tables[0];
    let count = u32::from_be_bytes(audio[at + 8..at + 12].try_into().unwrap()) as usize;
    assert!(count > 0);
    for offset in (at + 12..at + 12 + count * 4).step_by(4) {
        let value = u32::from_be_bytes(audio[offset..offset + 4].try_into().unwrap());
        audio[offset..offset + 4].copy_from_slice(&(value + 24).to_be_bytes());
    }
    let mut bytes = 24u32.to_be_bytes().to_vec();
    bytes.extend(b"uuid");
    bytes.extend([0; 16]);
    bytes.extend(audio);
    bytes
}
