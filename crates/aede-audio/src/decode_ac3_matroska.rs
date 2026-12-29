//! Direct Matroska access to an AC-3 track beside a large picture stream.
//!
//! The general path indexes every block before playback. That is fine for audio
//! files, but takes minutes for a film. AC-3 frames describe and check
//! themselves, so this reader steps over the picture and needs no index.
use super::{ac3, matroska_packets::packets};
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
};
use symphonia::core::{
    codecs::CodecParameters,
    errors::{Error, Result, SeekErrorKind},
    formats::{Cue, FormatOptions, FormatReader, Packet, SeekMode, SeekTo, SeekedTo, Track},
    io::MediaSourceStream,
    meta::{Metadata, MetadataBuilder, MetadataLog, Tag, Value},
    units::TimeBase,
};

#[path = "decode_matroska_chapters.rs"]
mod chapters;
pub(super) use chapters::timeline;

const INVALID: Error = Error::DecodeError("invalid or oversized Matroska structure");
const CLUSTER: u32 = 0x1f43_b675;
const TAGS: u32 = 0x1254_c367;
const MAX_HEADER: u64 = 16 * 1024 * 1024;
/// Far above the largest AC-3 packet, far below a hostile allocation.
const MAX_BLOCK: u64 = 1024 * 1024;
/// Below this distance, reading on is cheaper than another seek.
const NEAR: u64 = 8 * 1024 * 1024;

/// A variable-length number from a slice, advancing past it.
fn number(data: &mut &[u8], keep_marker: bool) -> Option<u64> {
    let first = *data.first()?;
    let width = first.leading_zeros() as usize + 1;
    let bytes = data.get(..width).filter(|_| width <= 8)?;
    let marker = if keep_marker { 0 } else { 0x80 >> (width - 1) };
    let value = bytes[1..]
        .iter()
        .fold(u64::from(first ^ marker), |value, byte| {
            value << 8 | u64::from(*byte)
        });
    *data = &data[width..];
    Some(value)
}

/// Complete child elements of one master element held in memory.
fn children(mut data: &[u8]) -> Result<Vec<(u32, &[u8])>> {
    let mut found = Vec::new();
    while !data.is_empty() {
        let id = number(&mut data, true).ok_or(INVALID)?;
        let size = number(&mut data, false).ok_or(INVALID)?;
        let size = usize::try_from(size).map_err(|_| INVALID)?;
        let body = data.get(..size).ok_or(INVALID)?;
        data = &data[size..];
        found.push((u32::try_from(id).map_err(|_| INVALID)?, body));
    }
    Ok(found)
}

fn child<'a>(elements: &[(u32, &'a [u8])], id: u32) -> Option<&'a [u8]> {
    let mut elements = elements.iter();
    elements
        .find(|(kind, _)| *kind == id)
        .map(|(_, body)| *body)
}

fn unsigned(body: &[u8]) -> Option<u64> {
    (body.len() <= 8).then(|| {
        body.iter()
            .fold(0, |value, byte| value << 8 | u64::from(*byte))
    })
}

/// Sequential elements of a file, never past `end`.
struct Elements {
    input: BufReader<File>,
    at: u64,
    end: u64,
}

impl Elements {
    fn go(&mut self, at: u64) -> io::Result<()> {
        // Relative moves keep the buffer when the target is already in it.
        let offset = at as i64 - self.at as i64;
        self.input.seek_relative(offset)?;
        self.at = at;
        Ok(())
    }

    fn take(&mut self, length: u64) -> Result<Vec<u8>> {
        if length > self.end - self.at {
            return Err(INVALID);
        }
        let mut data = vec![0; usize::try_from(length).map_err(|_| INVALID)?];
        self.input.read_exact(&mut data)?;
        self.at += length;
        Ok(data)
    }

    fn number(&mut self, keep_marker: bool) -> Result<(u64, bool)> {
        let mut data = self.take(1)?;
        let width = data[0].leading_zeros() as u64 + 1;
        if width > 8 {
            return Err(INVALID);
        }
        data.extend(self.take(width - 1)?);
        let value = number(&mut data.as_slice(), keep_marker).ok_or(INVALID)?;
        Ok((value, value == (1 << (width * 7)) - 1))
    }

    /// Identity and size of the next element; a live cluster may omit its size.
    fn next(&mut self) -> Result<Option<(u32, Option<u64>)>> {
        if self.at >= self.end {
            return Ok(None);
        }
        let id = u32::try_from(self.number(true)?.0).map_err(|_| INVALID)?;
        let (size, unknown) = self.number(false)?;
        if !unknown && size > self.end - self.at {
            return Err(INVALID);
        }
        Ok(Some((id, (!unknown).then_some(size))))
    }

    fn master(&mut self, size: Option<u64>) -> Result<Vec<u8>> {
        self.take(size.filter(|size| *size <= MAX_HEADER).ok_or(INVALID)?)
    }
}

pub(super) struct Opened {
    pub reader: Reader,
    pub params: CodecParameters,
    pub title: Option<String>,
}

/// One block of the selected track.
struct Block {
    time: i64,
    padding: u64,
    data: Vec<u8>,
}

pub(super) struct Reader {
    elements: Elements,
    tracks: Vec<Track>,
    metadata: MetadataLog,
    number: u64,
    /// Offset of the first cluster, where the programme begins.
    start: u64,
    cluster: i64,
    /// Nanoseconds in one block timestamp.
    scale: u64,
    rate: u32,
    /// PCM frames in one packet, and the first packet's timestamp.
    unit: u64,
    origin: i64,
    /// Index of the next packet to return.
    index: u64,
    queue: VecDeque<Packet>,
}

/// The number of the first supported audio track, when it is AC-3 and needs
/// neither trimming nor content decoding, which the general path handles.
fn selected(tracks: &[u8]) -> Result<Option<u64>> {
    // A checksum element may precede the entries, here and in other masters.
    for (_, body) in children(tracks)?.into_iter().filter(|(id, _)| *id == 0xae) {
        let track = children(body)?;
        let codec = child(&track, 0x86).unwrap_or_default();
        if !codec.starts_with(b"A_") {
            continue;
        }
        if matches!(codec, b"A_AC3" | b"A_EAC3") {
            let delay = child(&track, 0x56aa).and_then(unsigned).unwrap_or(0);
            let plain = delay == 0 && child(&track, 0x6d80).is_none();
            let number = child(&track, 0xd7).and_then(unsigned).ok_or(INVALID)?;
            return Ok(plain.then_some(number));
        }
        // DTS, TrueHD and similar tracks are passed over, as elsewhere.
        let playable = [
            "A_AAC", "A_ALAC", "A_FLAC", "A_MPEG", "A_OPUS", "A_PCM", "A_VORBIS",
        ];
        if playable
            .iter()
            .any(|name| codec.starts_with(name.as_bytes()))
        {
            return Ok(None);
        }
    }
    Ok(None)
}

/// Collect every name and text pair below a `Tags` element.
fn collect_tags(data: &[u8], depth: usize, found: &mut Vec<Tag>) -> Result<()> {
    for (id, body) in children(data)? {
        match id {
            0x7373 if depth == 0 => collect_tags(body, 1, found)?,
            0x67c8 if depth < 8 => {
                let simple = children(body)?;
                let text = |id| child(&simple, id).and_then(|text| std::str::from_utf8(text).ok());
                if let (Some(name), Some(value)) = (text(0x45a3), text(0x4487)) {
                    found.push(Tag::new(None, name, Value::from(value)));
                }
                collect_tags(body, depth + 1, found)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Open the first AC-3 track, or decline a file that is better served elsewhere.
/// A malformed header is declined too: the general path owns that diagnosis.
pub(super) fn open(file: &File) -> Result<Option<Opened>> {
    match open_header(file) {
        Err(Error::DecodeError(_)) => Ok(None),
        result => result,
    }
}

fn open_header(file: &File) -> Result<Option<Opened>> {
    let mut file = file.try_clone()?;
    file.seek(SeekFrom::Start(0))?;
    let end = file.metadata()?.len();
    let mut elements = Elements {
        input: BufReader::with_capacity(64 * 1024, file),
        at: 0,
        end,
    };
    let Ok(Some((0x1a45_dfa3, header))) = elements.next() else {
        return Ok(None);
    };
    elements.master(header)?;
    let Some((0x1853_8067, size)) = elements.next()? else {
        return Ok(None);
    };
    let base = elements.at;
    elements.end = size.map_or(end, |size| base + size);
    let (mut number, mut scale, mut duration) = (None, 1_000_000, None);
    let (mut title, mut tags, mut tags_at) = (None, Vec::new(), None);
    let start = loop {
        let at = elements.at;
        let Some((id, size)) = elements.next()? else {
            return Ok(None);
        };
        match id {
            CLUSTER => break at,
            0x1654_ae6b => match selected(&elements.master(size)?)? {
                Some(found) => number = Some(found),
                None => return Ok(None),
            },
            0x1549_a966 => {
                let data = elements.master(size)?;
                let info = children(&data)?;
                if let Some(value) = child(&info, 0x2a_d7b1).and_then(unsigned) {
                    scale = value;
                }
                duration = child(&info, 0x4489).and_then(|body| match body.len() {
                    4 => Some(f64::from(f32::from_be_bytes(body.try_into().ok()?))),
                    8 => Some(f64::from_be_bytes(body.try_into().ok()?)),
                    _ => None,
                });
                title = child(&info, 0x7ba9).and_then(|text| String::from_utf8(text.into()).ok());
            }
            0x114d_9b74 => {
                let data = elements.master(size)?;
                for (_, body) in children(&data)?.into_iter().filter(|(id, _)| *id == 0x4dbb) {
                    let entry = children(body)?;
                    if child(&entry, 0x53ab) == Some(TAGS.to_be_bytes().as_slice()) {
                        tags_at = child(&entry, 0x53ac)
                            .and_then(unsigned)
                            .and_then(|at| base.checked_add(at));
                    }
                }
            }
            TAGS => collect_tags(&elements.master(size)?, 0, &mut tags)?,
            _ => {
                let size = size.ok_or(INVALID)?;
                elements.go(elements.at + size)?;
            }
        }
    };
    let Some(number) = number else {
        return Ok(None);
    };
    if scale == 0 || scale > 1_000_000_000 {
        return Err(INVALID);
    }
    // Tags usually follow the clusters. A stale pointer loses them, not the audio.
    if tags.is_empty()
        && let Some(at) = tags_at.filter(|at| *at < elements.end)
    {
        elements.go(at)?;
        if let Ok(Some((TAGS, size))) = elements.next()
            && let Ok(data) = elements.master(size)
            && collect_tags(&data, 0, &mut tags).is_err()
        {
            tags.clear();
        }
    }
    let mut metadata = MetadataLog::default();
    let mut revision = MetadataBuilder::new();
    for tag in tags {
        revision.add_tag(tag);
    }
    metadata.push(revision.metadata());
    let mut reader = Reader {
        elements,
        tracks: Vec::new(),
        metadata,
        number,
        start,
        cluster: 0,
        scale,
        rate: 0,
        unit: 0,
        origin: 0,
        index: 0,
        queue: VecDeque::new(),
    };
    reader.rewind()?;
    let first = reader.block()?.ok_or(INVALID)?;
    let frame = *packets(&first.data)?.first().ok_or(INVALID)?;
    let mut params = CodecParameters::new();
    reader.unit = ac3::describe(frame, &mut params)?;
    reader.rate = params.sample_rate.ok_or(INVALID)?;
    reader.origin = first.time;
    // Container ticks, not PCM frames: this length is only approximate.
    params.with_time_base(TimeBase::new(scale as u32, 1_000_000_000));
    if let Some(ticks) = duration.filter(|ticks| ticks.is_finite() && *ticks >= 1.0) {
        params.with_n_frames(ticks as u64);
    }
    reader.tracks.push(Track::new(0, params.clone()));
    reader.rewind()?;
    Ok(Some(Opened {
        reader,
        params,
        title,
    }))
}

impl Reader {
    fn rewind(&mut self) -> Result<()> {
        self.queue.clear();
        self.index = 0;
        self.elements.go(self.start)?;
        Ok(())
    }

    /// Next block of the selected track, stepping over everything else.
    fn block(&mut self) -> Result<Option<Block>> {
        while let Some((id, size)) = self.elements.next()? {
            if id == CLUSTER {
                continue; // Its children follow in place.
            }
            let size = size.ok_or(INVALID)?;
            let end = self.elements.at + size;
            match id {
                0xe7 => {
                    let time = unsigned(&self.elements.take(size.min(9))?).ok_or(INVALID)?;
                    self.cluster = i64::try_from(time).map_err(|_| INVALID)?;
                }
                0xa3 => {
                    if let Some(block) = self.payload(end)? {
                        return Ok(Some(block));
                    }
                }
                0xa0 => {
                    let mut found = None;
                    let mut padding = 0;
                    while self.elements.at < end {
                        let (id, size) = self.elements.next()?.ok_or(INVALID)?;
                        let next = self.elements.at + size.ok_or(INVALID)?;
                        if next > end {
                            return Err(INVALID);
                        }
                        if id == 0xa1 {
                            found = self.payload(next)?;
                        } else if id == 0x75a2 {
                            let body = self.elements.take((next - self.elements.at).min(9))?;
                            // A negative value would remove leading samples.
                            if body.first().is_some_and(|byte| byte & 0x80 != 0) {
                                return Err(INVALID);
                            }
                            padding = unsigned(&body).ok_or(INVALID)?;
                        }
                        self.elements.go(next)?;
                    }
                    if let Some(block) = found {
                        return Ok(Some(Block { padding, ..block }));
                    }
                }
                _ => {}
            }
            self.elements.go(end)?;
        }
        Ok(None)
    }

    /// Read a block body if it belongs to the selected track.
    fn payload(&mut self, end: u64) -> Result<Option<Block>> {
        let at = self.elements.at;
        if self.elements.number(false)?.0 != self.number {
            return Ok(None);
        }
        self.elements.go(at)?;
        if end - at > MAX_BLOCK {
            return Err(INVALID);
        }
        let data = self.elements.take(end - at)?;
        let mut rest = data.as_slice();
        number(&mut rest, false).ok_or(INVALID)?;
        let relative = rest.get(..2).ok_or(INVALID)?;
        let time = self.cluster + i64::from(i16::from_be_bytes([relative[0], relative[1]]));
        Ok(Some(Block {
            time,
            padding: 0,
            data,
        }))
    }

    /// Queue the packets of the next block, removing its declared padding.
    fn fill(&mut self) -> Result<bool> {
        let Some(block) = self.block()? else {
            return Ok(false);
        };
        let frames = packets(&block.data)?;
        let count = frames.len();
        let padding =
            (u128::from(block.padding) * u128::from(self.rate) + 500_000_000) / 1_000_000_000;
        if padding > u128::from(self.unit) {
            return Err(INVALID);
        }
        for (position, data) in frames.into_iter().enumerate() {
            let trim = if position + 1 == count {
                padding as u32
            } else {
                0
            };
            self.queue.push_back(Packet::new_trimmed_from_boxed_slice(
                0,
                self.index * self.unit,
                self.unit - u64::from(trim),
                0,
                trim,
                data.into(),
            ));
            self.index += 1;
        }
        Ok(true)
    }

    /// Packet index a block timestamp stands for, if the track is contiguous.
    fn index_at(&self, time: i64) -> Option<u64> {
        let elapsed = u128::try_from(time.checked_sub(self.origin)?).ok()?;
        let frames = elapsed * u128::from(self.scale) * u128::from(self.rate) / 1_000_000_000;
        let unit = u128::from(self.unit);
        let index = (frames + unit / 2) / unit;
        // Rounded timestamps stay close to a packet boundary; a gap does not.
        let tolerance = (unit / 4).max(1);
        (frames.abs_diff(index * unit) <= tolerance)
            .then(|| u64::try_from(index).ok())
            .flatten()
    }

    /// Offset and time of the first plausible cluster in `from..to`.
    fn find_cluster(&mut self, from: u64, to: u64) -> Result<Option<(u64, i64)>> {
        const WINDOW: u64 = 1024 * 1024;
        let mut at = from;
        while at < to {
            self.elements.go(at)?;
            let window = self.elements.take(WINDOW.min(self.elements.end - at))?;
            for (offset, id) in window.windows(4).enumerate() {
                if id != CLUSTER.to_be_bytes() {
                    continue;
                }
                let found = at + offset as u64;
                self.elements.go(found)?;
                // Picture data can contain the same bytes; its timestamp cannot follow.
                if let Ok(Some((CLUSTER, _))) = self.elements.next()
                    && let Ok(Some((0xe7, Some(size @ 1..=8)))) = self.elements.next()
                    && let Some(time) = unsigned(&self.elements.take(size)?)
                    && let Ok(time) = i64::try_from(time)
                {
                    return Ok(Some((found, time)));
                }
            }
            at += (window.len() as u64).saturating_sub(3).max(1);
        }
        Ok(None)
    }

    /// Leave the reader one packet before the one containing `frame`.
    fn position(&mut self, frame: u64) -> Result<u64> {
        const UNSEEKABLE: Error = Error::SeekError(SeekErrorKind::Unseekable);
        let target = frame / self.unit;
        if target == 0 {
            self.rewind()?;
            return Ok(0);
        }
        let ticks = |frames: u64| {
            u128::from(frames) * 1_000_000_000 / u128::from(self.rate) / u128::from(self.scale)
        };
        // Audio may be stored a little away from its cluster's own time.
        let margin = 1_000_000_000 / self.scale;
        let wanted = i64::try_from(ticks(target * self.unit)).map_err(|_| UNSEEKABLE)?;
        let wanted = self.origin + wanted - margin as i64;
        let (mut low, mut high) = (self.start, self.elements.end);
        while high - low > NEAR {
            let middle = low + (high - low) / 2;
            match self.find_cluster(middle, high)? {
                Some((found, time)) if time <= wanted => low = found,
                _ => high = middle,
            }
        }
        self.queue.clear();
        self.elements.go(low)?;
        while let Some(block) = self.block()? {
            let first = self.index_at(block.time).ok_or(UNSEEKABLE)?;
            let frames = packets(&block.data)?;
            let next = first + frames.len() as u64;
            // The transform overlaps packets: decode one before the target.
            if next < target {
                continue;
            }
            if first >= target {
                return Err(UNSEEKABLE);
            }
            for (index, data) in (first..).zip(frames) {
                let skipped = if index < target { self.unit } else { 0 };
                self.queue.push_back(Packet::new_trimmed_from_boxed_slice(
                    0,
                    index * self.unit,
                    self.unit - skipped,
                    skipped as u32,
                    0,
                    data.into(),
                ));
            }
            self.index = next;
            return Ok(target * self.unit);
        }
        Err(UNSEEKABLE)
    }
}

impl FormatReader for Reader {
    fn try_new(_: MediaSourceStream, _: &FormatOptions) -> Result<Self> {
        Err(INVALID)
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
    /// Timestamps are PCM frames. The caller must reset its decoder. A failed
    /// seek returns to the beginning, from where progressive reading still works.
    fn seek(&mut self, _: SeekMode, to: SeekTo) -> Result<SeekedTo> {
        let SeekTo::TimeStamp { ts, track_id: 0 } = to else {
            return Err(Error::SeekError(SeekErrorKind::InvalidTrack));
        };
        match self.position(ts) {
            Ok(actual_ts) => Ok(SeekedTo {
                track_id: 0,
                required_ts: ts,
                actual_ts,
            }),
            Err(error) => {
                self.rewind()?;
                Err(error)
            }
        }
    }
    fn next_packet(&mut self) -> Result<Packet> {
        loop {
            if let Some(packet) = self.queue.pop_front() {
                return Ok(packet);
            }
            if !self.fill()? {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
        }
    }
    fn into_inner(self: Box<Self>) -> MediaSourceStream {
        MediaSourceStream::new(
            Box::new(self.elements.input.into_inner()),
            Default::default(),
        )
    }
}

impl super::PcmStreamDecoder {
    /// Move an unread AC-3 decoder close to `frame` without decoding what
    /// precedes it. Returns the frame reached, or `None` when this source has
    /// to be read progressively from where it is.
    pub fn seek_ac3(&mut self, frame: u64) -> std::result::Result<Option<u64>, super::DecodeError> {
        let super::StreamSource::Pcm(pcm) = &mut self.source else {
            return Ok(None);
        };
        if !pcm.direct_ac3 || pcm.decoded_frames != 0 || pcm.failed {
            return Ok(None);
        }
        let to = SeekTo::TimeStamp {
            ts: frame,
            track_id: 0,
        };
        match pcm.format.seek(SeekMode::Accurate, to) {
            Ok(reached) => {
                pcm.decoder.reset();
                pcm.seek_origin = Some(reached.actual_ts);
                // Only what follows remains to be checked against a declared length.
                pcm.expected_frames = pcm
                    .expected_frames
                    .map(|total| total.saturating_sub(reached.actual_ts));
                Ok(Some(reached.actual_ts))
            }
            Err(Error::SeekError(_)) => Ok(None),
            Err(error) => {
                pcm.failed = true;
                Err(super::DecodeError(error.to_string()))
            }
        }
    }
}

#[cfg(test)]
#[path = "decode_ac3_matroska_tests.rs"]
mod tests;
