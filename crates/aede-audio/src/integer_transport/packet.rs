use super::{HEADER, MAX_MESSAGE};
pub(super) struct Header {
    pub stream_id: [u8; 16],
    pub epoch: u64,
    pub first: u64,
    pub frames: u32,
}
pub(super) fn packet(
    stream_id: [u8; 16],
    epoch: u64,
    first: u64,
    frames: u32,
    payload: &[u8],
) -> Vec<u8> {
    let mut bytes = b"APCI\x01\0\0\0".to_vec();
    bytes.extend(stream_id);
    bytes.extend(epoch.to_le_bytes());
    bytes.extend(first.to_le_bytes());
    bytes.extend(frames.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(payload);
    bytes
}
pub(super) fn header(bytes: &[u8], channels: usize) -> Result<Header, String> {
    if !(1..=2).contains(&channels)
        || bytes.len() < HEADER
        || bytes.len() > MAX_MESSAGE
        || &bytes[..8] != b"APCI\x01\0\0\0"
        || bytes[44..48] != [0; 4]
    {
        return Err("Invalid integer PCM packet header.".into());
    }
    let at = |i| u64::from_le_bytes(std::array::from_fn(|n| bytes[i + n]));
    let frames = u32::from_le_bytes(std::array::from_fn(|n| bytes[40 + n]));
    if frames == 0
        || (frames as usize)
            .checked_mul(channels)
            .and_then(|n| n.checked_mul(4))
            .and_then(|n| n.checked_add(HEADER))
            != Some(bytes.len())
    {
        return Err("Integer PCM frame coverage mismatch.".into());
    }
    let first = at(32);
    first
        .checked_add(u64::from(frames))
        .ok_or("Integer PCM range overflow.")?;
    Ok(Header {
        stream_id: std::array::from_fn(|n| bytes[8 + n]),
        epoch: at(24),
        first,
        frames,
    })
}
/// Reframe a partial ACK/lease window without changing PCM order or its digest domain.
/// Identity, epoch and exact contiguous source coverage survive both new packet boundaries.
pub fn split_packet(
    bytes: &[u8],
    channels: usize,
    accepted: u64,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let h = header(bytes, channels)?;
    if accepted == 0 || accepted >= u64::from(h.frames) {
        return Err("Invalid integer PCM packet split.".into());
    }
    let split = HEADER + accepted as usize * channels * 4;
    Ok((
        packet(
            h.stream_id,
            h.epoch,
            h.first,
            accepted as u32,
            &bytes[HEADER..split],
        ),
        packet(
            h.stream_id,
            h.epoch,
            h.first + accepted,
            h.frames - accepted as u32,
            &bytes[split..],
        ),
    ))
}
