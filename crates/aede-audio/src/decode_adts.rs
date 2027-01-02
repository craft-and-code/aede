//! Exact single-access-unit ADTS framing, independent of bitrate duration estimates.
use super::{DecodeError, ProbedFile};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};
use symphonia::core::{
    codecs::{CODEC_TYPE_AAC, CodecParameters},
    errors::{Error, Result},
    formats::{Cue, FormatOptions, FormatReader, Packet, SeekMode, SeekTo, SeekedTo, Track},
    io::{MediaSourceStream, ReadBytes},
    meta::{Metadata, MetadataLog},
    units::TimeBase,
};
const INVALID: Error = Error::DecodeError("invalid or incomplete ADTS stream");

struct Header {
    asc: [u8; 2],
    mpeg2: bool,
    length: usize,
}
impl Header {
    fn parse(h: [u8; 7]) -> Result<Self> {
        if h[0] != 0xff || h[1] & 0xf6 != 0xf0 {
            return Err(INVALID);
        }
        if h[1] & 1 == 0 || h[6] & 3 != 0 {
            return Err(Error::Unsupported(
                "ADTS CRC and multiple raw data blocks are not qualified",
            ));
        }
        let object = (h[2] >> 6) + 1;
        let frequency = (h[2] >> 2) & 15;
        let channels = ((h[2] & 1) << 2) | (h[3] >> 6);
        let asc = [
            (object << 3) | (frequency >> 1),
            (frequency << 7) | (channels << 3),
        ];
        let length =
            ((usize::from(h[3]) & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
        if length <= 7 || frequency > 12 {
            return Err(INVALID);
        }
        if super::read_aac_configuration(&asc).is_none() {
            return Err(Error::Unsupported("ADTS configuration is not qualified"));
        }
        Ok(Self {
            asc,
            mpeg2: h[1] & 8 != 0,
            length,
        })
    }
    fn matches(&self, other: &Self) -> bool {
        self.asc == other.asc && self.mpeg2 == other.mpeg2
    }
}
pub(super) struct Layout {
    start: u64,
    end: u64,
    header: Header,
    params: CodecParameters,
}

/// Exact coded properties of the qualified single-access-unit ADTS profile.
pub struct AdtsProperties {
    /// Codec properties and coded sample count, including encoder delay/padding.
    pub parameters: CodecParameters,
    /// Transport bytes, excluding leading ID3v2 and trailing ID3v1 metadata.
    pub encoded_bytes: u64,
}

pub(super) fn inspect(file: &mut File) -> std::result::Result<Option<Layout>, DecodeError> {
    inspect_reset(file, None).map_err(|e| DecodeError(e.to_string()))
}

pub(super) fn inspect_at(
    file: &mut File,
    start: u64,
) -> std::result::Result<Option<Layout>, DecodeError> {
    inspect_reset(file, Some(start)).map_err(|e| DecodeError(e.to_string()))
}

/// Count complete access units without constructing a codec. Unqualified
/// profiles retain the caller's metadata-only path, without claiming admission.
/// This catalogue inspector recognizes an ADTS start or contiguous leading ID3;
/// it does not scan arbitrary byte prefixes like the native playback probe.
pub fn read_adts_properties(
    file: &mut File,
) -> std::result::Result<Option<AdtsProperties>, DecodeError> {
    probe_adts_properties(file).map_err(|e| DecodeError(e.to_string()))
}

/// Read the same coded properties while preserving I/O failures for callers
/// that distinguish unavailable media from invalid framing.
pub fn probe_adts_properties(file: &mut File) -> Result<Option<AdtsProperties>> {
    if !file.metadata()?.is_file() {
        return Err(Error::DecodeError("ADTS source is not a regular file"));
    }
    match inspect_reset(file, None) {
        Ok(layout) => Ok(layout.map(|l| AdtsProperties {
            encoded_bytes: l.end - l.start,
            parameters: l.params,
        })),
        Err(Error::Unsupported(_)) => Ok(None),
        Err(e) => Err(e),
    }
}
fn inspect_reset(file: &mut File, start: Option<u64>) -> Result<Option<Layout>> {
    let result = file
        .metadata()
        .map_err(Error::IoError)
        .and_then(|metadata| inspect_inner(file, metadata.len(), start));
    file.seek(SeekFrom::Start(0))?;
    result
}
fn inspect_inner(
    file: &mut (impl Read + Seek),
    length: u64,
    start: Option<u64>,
) -> Result<Option<Layout>> {
    let start = match start {
        Some(start) => start,
        None => super::source::leading_id3_end(file, length)?,
    };
    file.seek(SeekFrom::Start(start))?;
    let mut magic = [0; 2];
    match file.read_exact(&mut magic) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(Error::IoError(e)),
    }
    if magic[0] != 0xff || magic[1] & 0xf6 != 0xf0 {
        return Ok(None);
    }
    let mut first: Option<Header> = None;
    let mut at = start;
    let mut packets = 0u64;
    while at < length {
        file.seek(SeekFrom::Start(at))?;
        let mut bytes = [0; 7];
        file.read_exact(&mut bytes).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                INVALID
            } else {
                Error::IoError(error)
            }
        })?;
        // ID3v1 is metadata after the last access unit, not encoded audio.
        if length - at == 128 && &bytes[..3] == b"TAG" {
            break;
        }
        let header = Header::parse(bytes)?;
        if first.as_ref().is_some_and(|first| !first.matches(&header)) {
            return Err(INVALID);
        }
        at = at
            .checked_add(header.length as u64)
            .filter(|end| *end <= length)
            .ok_or(INVALID)?;
        packets = packets.checked_add(1).ok_or(INVALID)?;
        if first.is_none() {
            first = Some(header);
        }
    }
    let header = first.ok_or(INVALID)?;
    let mut original = CodecParameters::new();
    original
        .for_codec(CODEC_TYPE_AAC)
        .with_extra_data(header.asc.to_vec().into_boxed_slice());
    let mut params = super::codec_parameters(&original)?;
    let rate = params.sample_rate.ok_or(INVALID)?;
    let frames = params.max_frames_per_packet.ok_or(INVALID)?;
    params
        .with_time_base(TimeBase::new(1, rate))
        .with_n_frames(packets.checked_mul(frames).ok_or(INVALID)?);
    Ok(Some(Layout {
        start,
        end: at,
        header,
        params,
    }))
}

pub(super) fn open(mut file: File, layout: Layout) -> std::result::Result<ProbedFile, DecodeError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| DecodeError(e.to_string()))?;
    let mut source = MediaSourceStream::new(Box::new(file), Default::default());
    source
        .seek(SeekFrom::Start(layout.start))
        .map_err(|e| DecodeError(e.to_string()))?;
    let params = layout.params.clone();
    let tracks = vec![Track::new(0, params.clone())];
    Ok(ProbedFile {
        format: Box::new(Reader {
            source,
            layout,
            tracks,
            metadata: MetadataLog::default(),
            at: 0,
            failed: false,
        }),
        track_id: 0,
        params,
        container_title: None,
        #[cfg(feature = "experimental-ac3")]
        direct_ac3: false,
    })
}
struct Reader {
    source: MediaSourceStream,
    layout: Layout,
    tracks: Vec<Track>,
    metadata: MetadataLog,
    at: u64,
    failed: bool,
}
impl Reader {
    fn packet(&mut self) -> Result<Packet> {
        let total = self.layout.params.n_frames.ok_or(INVALID)?;
        if self.at == total {
            if self.source.pos() != self.layout.end {
                return Err(INVALID);
            }
            return Err(Error::IoError(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "end of ADTS audio",
            )));
        }
        let mut bytes = [0; 7];
        self.source.read_exact(&mut bytes).map_err(|_| INVALID)?;
        let header = Header::parse(bytes)?;
        if !self.layout.header.matches(&header)
            || self
                .source
                .pos()
                .checked_add((header.length - 7) as u64)
                .is_none_or(|n| n > self.layout.end)
        {
            return Err(INVALID);
        }
        let data = self
            .source
            .read_boxed_slice_exact(header.length - 7)
            .map_err(|_| INVALID)?;
        let frames = self.layout.params.max_frames_per_packet.ok_or(INVALID)?;
        let at = self.at;
        self.at = self
            .at
            .checked_add(frames)
            .filter(|n| *n <= total)
            .ok_or(INVALID)?;
        Ok(Packet::new_from_boxed_slice(0, at, frames, data))
    }
}
impl FormatReader for Reader {
    fn try_new(_: MediaSourceStream, _: &FormatOptions) -> Result<Self> {
        Err(Error::Unsupported(
            "use protected regular-file ADTS admission",
        ))
    }
    fn cues(&self) -> &[Cue] {
        &[]
    }
    fn metadata(&mut self) -> Metadata<'_> {
        self.metadata.metadata()
    }
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }
    fn default_track(&self) -> Option<&Track> {
        self.tracks.first()
    }
    fn seek(&mut self, _: SeekMode, _: SeekTo) -> Result<SeekedTo> {
        Err(Error::Unsupported(
            "ADTS seeking requires reopening with progressive pre-roll",
        ))
    }
    fn into_inner(self: Box<Self>) -> MediaSourceStream {
        self.source
    }
    fn next_packet(&mut self) -> Result<Packet> {
        if self.failed {
            return Err(Error::ResetRequired);
        }
        let result = self.packet();
        if result.as_ref().err().is_some_and(
            |e| !matches!(e, Error::IoError(e) if e.kind() == io::ErrorKind::UnexpectedEof),
        ) {
            self.failed = true;
        }
        result
    }
}

#[cfg(test)]
#[path = "decode_adts_tests.rs"]
mod tests;
