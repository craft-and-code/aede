//! Validate AIFF channel roles and PCM boundaries before handing packets to a decoder.
use super::DecodeError;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use symphonia::core::{
    audio::Channels,
    codecs::CodecParameters,
    errors::{Error, Result, end_of_stream_error},
    formats::{Cue, FormatOptions, FormatReader, Packet, SeekMode, SeekTo, SeekedTo, Track},
    io::MediaSourceStream,
    meta::Metadata,
};

fn invalid() -> DecodeError {
    DecodeError("invalid or unsupported AIFF channel layout".into())
}

pub(super) fn inspect(
    file: &mut File,
    start: u64,
) -> std::result::Result<Option<Layout>, DecodeError> {
    let result = inspect_inner(file, start);
    file.seek(SeekFrom::Start(0))
        .map_err(|e| DecodeError(e.to_string()))?;
    result
}
fn inspect_inner(file: &mut File, start: u64) -> std::result::Result<Option<Layout>, DecodeError> {
    let mut header = [0; 12];
    file.seek(SeekFrom::Start(start)).map_err(|_| invalid())?;
    if file.read_exact(&mut header).is_err()
        || &header[..4] != b"FORM"
        || !matches!(&header[8..], b"AIFF" | b"AIFC")
    {
        return Ok(None);
    }
    let size = u64::from(u32::from_be_bytes(
        header[4..8].try_into().map_err(|_| invalid())?,
    )) + 8;
    let length = start.checked_add(size).ok_or_else(invalid)?;
    if size < 12 || length > file.metadata().map_err(|_| invalid())?.len() {
        return Err(invalid());
    }
    let mut at = start + 12;
    let mut count = None;
    let mut layout = None;
    let mut pcm = None;
    let mut sound_bytes = None;
    let mut chunks = 0;
    while at < length {
        chunks += 1;
        if chunks > 65536 || length - at < 8 {
            return Err(invalid());
        }
        file.seek(SeekFrom::Start(at)).map_err(|_| invalid())?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).map_err(|_| invalid())?;
        let size = u64::from(u32::from_be_bytes(
            chunk[4..].try_into().map_err(|_| invalid())?,
        ));
        let end = at
            .checked_add(8 + size + (size & 1))
            .filter(|end| *end <= length)
            .ok_or_else(invalid)?;
        match &chunk[..4] {
            b"COMM" => {
                if count.is_some() || size < 18 {
                    return Err(invalid());
                }
                let mut bytes = [0; 18];
                file.read_exact(&mut bytes).map_err(|_| invalid())?;
                let channels = u16::from_be_bytes([bytes[0], bytes[1]]);
                count = Some(channels);
                let frames = u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
                let bits = u16::from_be_bytes([bytes[6], bytes[7]]);
                let mut codec = *b"NONE";
                if &header[8..] == b"AIFC" {
                    if size < 22 {
                        return Err(invalid());
                    }
                    file.read_exact(&mut codec).map_err(|_| invalid())?;
                }
                if (codec == *b"fl32" && bits != 32) || (codec == *b"fl64" && bits != 64) {
                    return Err(DecodeError(
                        "AIFC float identity disagrees with sample precision".into(),
                    ));
                }
                let width = match &codec {
                    b"NONE" | b"none" | b"sowt" | b"SOWT" | b"twos" | b"TWOS" => {
                        Some(bits.div_ceil(8))
                    }
                    b"fl32" => Some(4),
                    b"fl64" => Some(8),
                    b"alaw" | b"ALAW" | b"ulaw" | b"ULAW" => Some(1),
                    _ => None,
                };
                pcm = width.map(|width| PcmExtent {
                    frames: u64::from(frames),
                    frame_bytes: usize::from(channels) * usize::from(width),
                });
            }
            b"SSND" => {
                if sound_bytes.is_some() || size < 8 {
                    return Err(invalid());
                }
                let mut alignment = [0; 8];
                file.read_exact(&mut alignment).map_err(|_| invalid())?;
                // The pinned reader refuses offsets and block alignment. In
                // this profile the PCM payload begins immediately after them.
                if alignment != [0; 8] {
                    return Err(DecodeError(
                        "AIFF sound offsets/block alignment are unsupported".into(),
                    ));
                }
                sound_bytes = Some(size - 8);
            }
            b"CHAN" => {
                if layout.is_some() || size != 12 {
                    return Err(invalid());
                }
                let mut bytes = [0; 12];
                file.read_exact(&mut bytes).map_err(|_| invalid())?;
                let word =
                    |i| u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                layout = Some((word(0), word(4), word(8)));
            }
            _ => {}
        }
        at = end;
    }
    if pcm.is_some_and(|extent| {
        extent.frame_bytes == 0 || sound_bytes != Some(extent.frames * extent.frame_bytes as u64)
    }) {
        return Err(DecodeError(
            "AIFF PCM extent disagrees with its declared frame count".into(),
        ));
    }
    let count = count.ok_or_else(invalid)?;
    // These Apple CHAN tags describe PCM already in ascending mask order.
    // Other tags may require a permutation; never relabel their samples.
    let mask = match layout {
        Some((0x10000, mask, 0)) => mask,
        Some((tag, 0, 0)) if tag & 65535 == u32::from(count) => match (tag >> 16, count) {
            (100, 1) => 4,
            (101, 2) => 3,
            (108, 4) => 0x33,
            (113, 3) => 7,
            (121, 6) => 0x3f,
            (126, 8) => 0xff,
            _ => return Err(invalid()),
        },
        None if count == 1 => 4,
        None if count == 2 => 3,
        _ => return Err(invalid()),
    };
    let mask = Channels::from_bits(mask)
        .filter(|m| m.count() == usize::from(count) && (1..=8).contains(&count))
        .ok_or_else(invalid)?;
    Ok(Some(Layout { mask, pcm }))
}

pub(super) struct Layout {
    mask: Channels,
    pcm: Option<PcmExtent>,
}

#[derive(Clone, Copy)]
struct PcmExtent {
    frames: u64,
    frame_bytes: usize,
}

impl Layout {
    pub(super) fn configure(
        self,
        format: Box<dyn FormatReader>,
        track_id: u32,
        params: &mut CodecParameters,
    ) -> Box<dyn FormatReader> {
        params.channels = Some(self.mask);
        let Some(pcm) = self.pcm else {
            return format;
        };
        // Symphonia 0.5.5 includes SSND's offset and block-size fields in
        // the audio length. Use the validated COMM sample count instead.
        params.n_frames = Some(pcm.frames);
        let mut tracks = format.tracks().to_vec();
        if let Some(track) = tracks.iter_mut().find(|track| track.id == track_id) {
            track.codec_params = params.clone();
        }
        Box::new(BoundedAiff {
            format,
            tracks,
            pcm,
        })
    }
}

struct BoundedAiff {
    format: Box<dyn FormatReader>,
    tracks: Vec<Track>,
    pcm: PcmExtent,
}

impl FormatReader for BoundedAiff {
    fn try_new(_: MediaSourceStream, _: &FormatOptions) -> Result<Self> {
        Err(Error::Unsupported("AIFF boundaries require a probed file"))
    }

    fn cues(&self) -> &[Cue] {
        self.format.cues()
    }

    fn metadata(&mut self) -> Metadata<'_> {
        self.format.metadata()
    }

    fn seek(&mut self, mode: SeekMode, to: SeekTo) -> Result<SeekedTo> {
        self.format.seek(mode, to)
    }

    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn next_packet(&mut self) -> Result<Packet> {
        let mut packet = self.format.next_packet()?;
        // Use the packet timestamp so the bound also holds after a seek.
        let remaining = self.pcm.frames.saturating_sub(packet.ts());
        let complete = (packet.data.len() / self.pcm.frame_bytes) as u64;
        let frames = remaining.min(complete);
        if frames == 0 {
            return end_of_stream_error();
        }
        let bytes = frames as usize * self.pcm.frame_bytes;
        if bytes < packet.data.len() {
            packet.data = packet.data[..bytes].into();
        }
        packet.dur = frames;
        Ok(packet)
    }

    fn into_inner(self: Box<Self>) -> MediaSourceStream {
        self.format.into_inner()
    }
}
