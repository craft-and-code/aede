use crate::playback::temporary_source::TemporarySource;

pub(super) fn wav(rate: u32, bits: u16, subtype: u16, mask: u32, data: &[u8]) -> TemporarySource {
    let channels = mask.count_ones() as u16;
    let alignment = channels * (bits / 8);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(60 + data.len() as u32 + (data.len() as u32 % 2)).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&0xfffeu16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * u32::from(alignment)).to_le_bytes());
    bytes.extend_from_slice(&alignment.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(&22u16.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(&mask.to_le_bytes());
    bytes.extend_from_slice(&u32::from(subtype).to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(data);
    if data.len() % 2 == 1 {
        bytes.push(0);
    }
    TemporarySource::wav(&bytes)
}
