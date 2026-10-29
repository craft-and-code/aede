//! RFC 9639 §10.1 mapping; native FLAC property/comment interpretation is shared.
use super::super::{RawTags, TagError, flac};

pub(super) fn header_packets(packet: &[u8]) -> Result<usize, TagError> {
    if packet.len() != 51
        || !packet.starts_with(b"\x7fFLAC\x01")
        || &packet[9..13] != b"fLaC"
        || packet[13] & 0x7f != 0
        || packet[14..17] != [0, 0, 34]
    {
        return Err(TagError::Malformed("invalid Ogg FLAC mapping header"));
    }
    let count = usize::from(u16::from_be_bytes([packet[7], packet[8]]));
    // Zero means unknown, not no comments. The enclosing header window still
    // bounds all reassembly; metadata parsing stops at the first audio packet.
    Ok(if count == 0 { usize::MAX } else { count + 1 })
}

pub(super) fn read(packets: &[Vec<u8>], tags: &mut RawTags) -> Result<(), TagError> {
    let identification = packets
        .first()
        .ok_or(TagError::Malformed("missing Ogg FLAC header"))?;
    header_packets(identification)?;
    tags.properties.codec = "flac".into();
    tags.properties.lossless = true;
    flac::read_streaminfo(&identification[17..], tags)?;
    if packets.get(1).and_then(|p| p.first()).map(|b| b & 0x7f) != Some(4) {
        return Err(TagError::Malformed("missing Ogg FLAC comments"));
    }
    for (kind, body) in blocks(packets) {
        match kind {
            4 => flac::parse_vorbis_comment(body, tags),
            6 => tags.has_embedded_art = true,
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn blocks(packets: &[Vec<u8>]) -> impl Iterator<Item = (u8, &[u8])> {
    packets.iter().skip(1).scan(false, |done, packet| {
        if *done || packet.first() == Some(&0xff) {
            return None;
        }
        let header = packet.get(..4)?;
        *done = header[0] & 0x80 != 0;
        let size =
            (usize::from(header[1]) << 16) | (usize::from(header[2]) << 8) | usize::from(header[3]);
        Some((header[0] & 0x7f, &packet[4..packet.len().min(4 + size)]))
    })
}
