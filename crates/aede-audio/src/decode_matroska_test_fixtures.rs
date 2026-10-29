//! Test-only rewrites of owned media; obsolete seek offsets and CRCs are removed.

pub(super) fn element(kind: u64, body: &[u8]) -> Vec<u8> {
    let id = kind.to_be_bytes();
    let width = (1..=8)
        .find(|n| (body.len() as u64) < (1u64 << (7 * n)) - 1)
        .unwrap();
    let size = ((1u64 << (7 * width)) | body.len() as u64).to_be_bytes();
    let mut bytes = id[id.iter().position(|b| *b != 0).unwrap()..].to_vec();
    bytes.extend(&size[8 - width..]);
    bytes.extend(body);
    bytes
}

pub(super) fn rewritten(
    data: &[u8],
    change: &mut impl FnMut(u64, Vec<u8>) -> (u64, Vec<u8>),
) -> Vec<u8> {
    fn vint(data: &[u8], id: bool) -> (u64, usize) {
        let width = data[0].leading_zeros() as usize + 1;
        let mut n = u64::from(if id {
            data[0]
        } else {
            data[0] & (0xffu16 >> width) as u8
        });
        for byte in &data[1..width] {
            n = (n << 8) | u64::from(*byte);
        }
        (n, width)
    }
    let mut at = 0;
    let mut output = Vec::new();
    while at < data.len() {
        let (kind, id_width) = vint(&data[at..], true);
        let (size, size_width) = vint(&data[at + id_width..], false);
        let body = at + id_width + size_width;
        at = body + size as usize;
        if matches!(kind, 0x114d9b74 | 0x1c53bb6b | 0xbf) {
            continue;
        }
        let payload = if matches!(kind, 0x18538067 | 0x1654ae6b | 0xae | 0x1f43b675 | 0xa0) {
            rewritten(&data[body..at], change)
        } else {
            data[body..at].to_vec()
        };
        let (kind, payload) = change(kind, payload);
        output.extend(element(kind, &payload));
    }
    output
}

pub(super) fn header_stripping() -> Vec<u8> {
    // Algo 3, default scope 1: prepend a silent stereo PCM8 frame to each packet.
    let mut compression = element(0x4254, &[3]);
    compression.extend(element(0x4255, &[128, 128]));
    element(0x6d80, &element(0x6240, &element(0x5034, &compression)))
}

pub(super) fn extra_video_track() -> Vec<u8> {
    let mut video = element(0xd7, &[2]);
    video.extend(element(0x73c5, &[2]));
    video.extend(element(0x83, &[1]));
    video.extend(element(0x86, b"V_VP8"));
    let mut dimensions = element(0xb0, &[16]);
    dimensions.extend(element(0xba, &[16]));
    video.extend(element(0xe0, &dimensions));
    video.extend(header_stripping());
    element(0xae, &video)
}
