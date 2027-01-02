//! Blu-ray linear PCM: a four-byte header, then big-endian samples.
use super::{Format, invalid};
use std::io;

pub(super) const HEADER: usize = 4;

/// Stream position of each output channel, in ascending WAVE-mask order.
fn order(assignment: u8) -> Option<(u32, &'static [usize])> {
    Some(match assignment {
        1 => (0x4, &[0]),
        3 => (0x3, &[0, 1]),
        4 => (0x7, &[0, 1, 2]),
        5 => (0x103, &[0, 1, 2]),
        6 => (0x107, &[0, 1, 2, 3]),
        7 => (0x603, &[0, 1, 2, 3]),
        8 => (0x607, &[0, 1, 2, 3, 4]),
        9 => (0x60f, &[0, 1, 2, 5, 3, 4]),
        // Back speakers sit between the side pair in the stream.
        10 => (0x637, &[0, 1, 2, 4, 5, 3, 6]),
        11 => (0x63f, &[0, 1, 2, 7, 4, 5, 3, 6]),
        _ => return None,
    })
}

fn header(packet: &[u8]) -> io::Result<(Format, &'static [usize])> {
    let head = packet
        .get(..HEADER)
        .ok_or_else(|| invalid("truncated Blu-ray PCM header"))?;
    let (channel_mask, order) =
        order(head[2] >> 4).ok_or_else(|| invalid("unsupported Blu-ray PCM channel layout"))?;
    let sample_rate = match head[2] & 0xf {
        1 => 48_000,
        4 => 96_000,
        5 => 192_000,
        _ => return Err(invalid("unsupported Blu-ray PCM sample rate")),
    };
    let bits = match head[3] >> 6 {
        1 => 16,
        2 => 20,
        3 => 24,
        _ => return Err(invalid("unsupported Blu-ray PCM precision")),
    };
    let format = Format {
        sample_rate,
        channels: order.len() as u16,
        channel_mask,
        bits,
    };
    Ok((format, order))
}

pub(super) fn format(packet: &[u8]) -> io::Result<Format> {
    header(packet).map(|(format, _)| format)
}

/// Decode one packet into interleaved samples, exactly representable in f64.
pub(super) fn decode(packet: &[u8], expected: Format) -> io::Result<Vec<f64>> {
    let (format, order) = header(packet)?;
    if format != expected {
        return Err(invalid("Blu-ray PCM format changes within the programme"));
    }
    let width = if format.bits == 16 { 2 } else { 3 };
    // An odd channel count is padded to an even one.
    let stride = order.len().next_multiple_of(2) * width;
    let payload = &packet[HEADER..];
    if usize::from(u16::from_be_bytes([packet[0], packet[1]])) != payload.len()
        || payload.is_empty()
        || !payload.len().is_multiple_of(stride)
    {
        return Err(invalid("incomplete Blu-ray PCM packet"));
    }
    let mut output = Vec::with_capacity(payload.len() / stride * order.len());
    for frame in payload.chunks_exact(stride) {
        for &channel in order {
            let at = channel * width;
            let low = if width == 3 { frame[at + 2] } else { 0 };
            let sample = i32::from_be_bytes([frame[at], frame[at + 1], low, 0]);
            output.push(f64::from(sample) / 2_147_483_648.0);
        }
    }
    Ok(output)
}
