//! Vorbis granule trimming around the pinned Symphonia Ogg demuxer.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{CODEC_TYPE_VORBIS, Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use super::DecodeError as Error;

struct LinkDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    spec: SignalSpec,
    buffer: Option<SampleBuffer<f32>>,
    skip_frames: u64,
    remaining_frames: u64,
    discarded_tail: usize,
    last_packet_frames: usize,
    pub sample_rate: u32,
    pub channels: u16,
    pub mask: u32,
}

impl LinkDecoder {
    fn open(file: Window) -> Result<Self, Error> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::open_checked(file)))
            .map_err(|_| decode_error("Vorbis probe panicked"))?
    }
    fn open_checked(mut file: Window) -> Result<Self, Error> {
        let Some(initial) = first_audio_page(&mut file)? else {
            return Err(decode_error("missing Vorbis identification"));
        };
        file.seek(SeekFrom::Start(0)).map_err(decode_error)?;
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("ogg");
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                source,
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
                &MetadataOptions::default(),
            )
            .map_err(decode_error)?;
        let track = probed
            .format
            .default_track()
            .ok_or(decode_error("invalid Vorbis format"))?;
        let params = &track.codec_params;
        if track.id != initial.serial || params.codec != CODEC_TYPE_VORBIS {
            return Err(decode_error("multiplexed Vorbis playback is unsupported"));
        }
        let sample_rate = params
            .sample_rate
            .ok_or(decode_error("invalid Vorbis format"))?;
        let speaker_mask = params
            .channels
            .ok_or(decode_error("invalid Vorbis format"))?;
        let channels = u16::try_from(speaker_mask.count())
            .map_err(|_| decode_error("invalid Vorbis format"))?;

        // n_frames is populated from a validated EOS page by the Ogg reader.
        // Without that bound, exact completion cannot be established.
        let remaining_frames = params
            .n_frames
            .ok_or_else(|| decode_error("Vorbis stream has no valid end-of-stream granule"))?;
        // An EOS first audio page can describe tail padding as `delay` in
        // Symphonia 0.5.5. A non-EOS first page instead describes a real crop.
        let skip_frames = if initial.is_final {
            0
        } else {
            u64::from(params.delay.unwrap_or(0))
        };
        let decoder =
            super::make_decoder(params, &DecoderOptions::default()).map_err(decode_error)?;
        Ok(Self {
            format: probed.format,
            decoder,
            track_id: initial.serial,
            spec: SignalSpec::new(sample_rate, speaker_mask),
            buffer: None,
            skip_frames,
            remaining_frames,
            discarded_tail: 0,
            last_packet_frames: 0,
            sample_rate,
            channels,
            mask: speaker_mask.bits(),
        })
    }

    fn next_chunk(
        &mut self,
        current: &mut impl FnMut() -> Result<(), Error>,
    ) -> Result<Option<Vec<f32>>, Error> {
        loop {
            current()?;
            let mut packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(SymError::IoError(error))
                    if error.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    if self.remaining_frames != 0 || self.skip_frames != 0 {
                        return Err(decode_error(
                            "Vorbis ended before its declared playable frames",
                        ));
                    }
                    if self.discarded_tail > self.last_packet_frames {
                        return Err(decode_error(
                            "Vorbis final granule trims more than its final packet",
                        ));
                    }
                    return Ok(None);
                }
                Err(SymError::ResetRequired) => {
                    return Err(decode_error("chained Vorbis playback is unsupported"));
                }
                Err(error) => return Err(decode_error(error)),
            };
            if packet.track_id() != self.track_id {
                return Err(decode_error("multiplexed Vorbis playback is unsupported"));
            }
            // The initial page was buffered before Symphonia probed its bounds.
            // Apply both bounds ourselves so no packet is missed or trimmed twice.
            packet.trim_start = 0;
            packet.trim_end = 0;
            current()?;
            let decoded = self.decoder.decode(&packet).map_err(decode_error)?;
            current()?;
            if *decoded.spec() != self.spec {
                return Err(decode_error("invalid Vorbis format"));
            }
            let capacity = decoded.capacity() * usize::from(self.channels);
            if self
                .buffer
                .as_ref()
                .is_none_or(|buffer| buffer.capacity() < capacity)
            {
                self.buffer = Some(SampleBuffer::new(decoded.capacity() as u64, self.spec));
            }
            let buffer = self
                .buffer
                .as_mut()
                .ok_or(decode_error("invalid Vorbis PCM buffer"))?;
            buffer.copy_interleaved_ref(decoded);
            let channels = usize::from(self.channels);
            let frames = buffer.samples().len() / channels;
            self.last_packet_frames = frames;
            let skip = self.skip_frames.min(frames as u64) as usize;
            self.skip_frames -= skip as u64;
            let take = self.remaining_frames.min((frames - skip) as u64) as usize;
            self.remaining_frames -= take as u64;
            self.discarded_tail = self.discarded_tail.saturating_add(frames - skip - take);
            if take != 0 {
                return Ok(Some(
                    buffer.samples()[skip * channels..(skip + take) * channels].to_vec(),
                ));
            }
            // Continue through the physical EOF even after the PCM bound: a
            // chained stream or decoder error must not become successful EOF.
        }
    }
}

struct InitialPage {
    serial: u32,
    is_final: bool,
}

/// Inspect bounded header pages on the same handle that the decoder will own.
/// The page flag is needed to distinguish a prefix crop from a one-page tail.
fn first_audio_page(file: &mut impl Read) -> Result<Option<InitialPage>, Error> {
    const MAX_HEADER_BYTES: usize = 8 * 1024 * 1024;
    let mut serial = None;
    let mut headers = 0;
    let mut total_bytes = 0;
    loop {
        let mut header = [0u8; 27];
        match file.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if serial.is_none() && error.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(None);
            }
            Err(error) => return Err(decode_error(error)),
        }
        if header.get(..4) != Some(b"OggS") {
            if serial.is_none() {
                return Ok(None);
            }
            return Err(decode_error("invalid Vorbis Ogg page capture"));
        }
        let segment_count = usize::from(
            *header
                .get(26)
                .ok_or(decode_error("invalid Vorbis format"))?,
        );
        let mut lacing = vec![0; segment_count];
        file.read_exact(&mut lacing).map_err(decode_error)?;
        let body_len = lacing
            .iter()
            .map(|&length| usize::from(length))
            .sum::<usize>();
        let mut body = vec![0; body_len];
        file.read_exact(&mut body).map_err(decode_error)?;
        let mut page = Vec::with_capacity(header.len() + segment_count + body_len);
        page.extend_from_slice(&header);
        page.extend_from_slice(&lacing);
        page.extend_from_slice(&body);
        total_bytes += page.len();
        if total_bytes > MAX_HEADER_BYTES {
            return Err(decode_error(
                "Vorbis headers exceed the 8 MiB playback limit",
            ));
        }
        let flags = *header.get(5).ok_or(decode_error("invalid Vorbis format"))?;
        if serial.is_none() && body.get(..7) != Some(b"\x01vorbis") {
            return Ok(None);
        }
        let expected_crc = read_u32(&header, 22)?;
        page.get_mut(22..26)
            .ok_or(decode_error("invalid Vorbis format"))?
            .fill(0);
        if header.get(4) != Some(&0) || flags & !7 != 0 || crc32(&page) != expected_crc {
            return Err(decode_error("invalid Vorbis Ogg header page or checksum"));
        }
        let page_serial = read_u32(&header, 14)?;
        let granule: [u8; 8] = header
            .get(6..14)
            .ok_or(decode_error("invalid Vorbis format"))?
            .try_into()
            .map_err(|_| decode_error("invalid Vorbis format"))?;
        if u64::from_le_bytes(granule) > i64::MAX as u64
            && lacing.iter().any(|&length| length < 255)
        {
            return Err(decode_error(
                "Vorbis completed packets have an invalid granule",
            ));
        }
        let selected = *serial.get_or_insert(page_serial);
        if selected != page_serial {
            return Err(decode_error("multiplexed Vorbis playback is unsupported"));
        }
        for length in lacing {
            if headers == 3 {
                return Ok(Some(InitialPage {
                    serial: selected,
                    is_final: flags & 4 != 0,
                }));
            }
            if length < 255 {
                headers += 1;
            }
        }
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    let value = bytes
        .get(offset..offset + 4)
        .ok_or(decode_error("invalid Vorbis format"))?;
    let value: [u8; 4] = value
        .try_into()
        .map_err(|_| decode_error("invalid Vorbis format"))?;
    Ok(u32::from_le_bytes(value))
}

fn decode_error(error: impl std::fmt::Display) -> Error {
    Error(error.to_string())
}

/// Validated sequential Ogg/Vorbis links. Multiplexed/changing-format streams
/// are refused rather than losing a link at a demuxer reset boundary.
pub(crate) struct Chain {
    file: File,
    links: Vec<Link>,
    index: usize,
    active: LinkDecoder,
    failed: bool,
}
#[derive(Clone, Copy)]
struct Link {
    start: u64,
    length: u64,
    frames: u64,
}
impl Chain {
    pub(crate) fn open(file: &File) -> Result<Option<Self>, Error> {
        let mut retained = file.try_clone().map_err(decode_error)?;
        let Some(links) = inspect(&mut retained)? else {
            return Ok(None);
        };
        let first = *links
            .first()
            .ok_or_else(|| decode_error("empty Vorbis chain"))?;
        let active = LinkDecoder::open(Window::new(&retained, first)?)?;
        Ok(Some(Self {
            file: retained,
            links,
            index: 0,
            active,
            failed: false,
        }))
    }
    pub(crate) fn sample_rate(&self) -> u32 {
        self.active.sample_rate
    }
    pub(crate) fn channels(&self) -> usize {
        usize::from(self.active.channels)
    }
    pub(crate) fn mask(&self) -> u32 {
        self.active.mask
    }
    pub(crate) fn next(
        &mut self,
        mut current: impl FnMut() -> Result<(), Error>,
    ) -> Result<Option<Vec<f32>>, Error> {
        if self.failed {
            return Err(decode_error("Vorbis decoder cannot continue after failure"));
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            loop {
                current()?;
                let pcm = self.active.next_chunk(&mut current)?;
                current()?;
                if let Some(pcm) = pcm {
                    if pcm.iter().any(|n| !n.is_finite()) {
                        return Err(decode_error("non-finite Vorbis PCM"));
                    }
                    return Ok(Some(pcm));
                }
                let Some(link) = self.links.get(self.index + 1).copied() else {
                    return Ok(None);
                };
                let next = LinkDecoder::open(Window::new(&self.file, link)?)?;
                if next.sample_rate != self.active.sample_rate || next.mask != self.active.mask {
                    return Err(decode_error(
                        "Vorbis chain changes its clock or speaker layout",
                    ));
                }
                self.active = next;
                self.index += 1;
            }
        }))
        .map_err(|_| decode_error("Vorbis reader or codec panicked"))
        .and_then(|r| r);
        if result.is_err() {
            self.failed = true
        }
        result
    }
}

/// Read final granules of sequential Vorbis links for catalogue duration.
/// No decoded audio or complete compressed stream is retained.
pub fn frames(file: &mut File) -> Result<Option<u64>, Error> {
    let saved = file.stream_position().map_err(decode_error)?;
    let result = inspect(file).and_then(|links| {
        links
            .map(|links| {
                links.into_iter().try_fold(0u64, |sum, l| {
                    sum.checked_add(l.frames)
                        .ok_or_else(|| decode_error("Vorbis duration overflow"))
                })
            })
            .transpose()
    });
    file.seek(SeekFrom::Start(saved)).map_err(decode_error)?;
    result
}
fn inspect(file: &mut File) -> Result<Option<Vec<Link>>, Error> {
    file.seek(SeekFrom::Start(0)).map_err(decode_error)?;
    let mut probe = [0; 35];
    if file.read(&mut probe).map_err(decode_error)? < 35 || &probe[..4] != b"OggS" {
        return Ok(None);
    }
    let segments = usize::from(probe[26]);
    file.seek(SeekFrom::Start(27 + segments as u64))
        .map_err(decode_error)?;
    let mut magic = [0; 7];
    if file.read(&mut magic).map_err(decode_error)? < 7 || &magic != b"\x01vorbis" {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0)).map_err(decode_error)?;
    let length = file.metadata().map_err(decode_error)?.len();
    let mut links = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut offset = 0;
    let mut active = None;
    let mut sequence = 0u32;
    let mut continuation = false;
    let mut start = 0;
    let mut previous_granule = 0;
    let mut format = None;
    while offset < length {
        let mut header = [0; 27];
        file.read_exact(&mut header).map_err(decode_error)?;
        let flags = header[5];
        let serial = read_u32(&header, 14)?;
        let seq = read_u32(&header, 18)?;
        let mut lacing = vec![0; usize::from(header[26])];
        file.read_exact(&mut lacing).map_err(decode_error)?;
        let body: usize = lacing.iter().map(|n| usize::from(*n)).sum();
        let mut page = header.to_vec();
        page.extend_from_slice(&lacing);
        page.resize(27 + lacing.len() + body, 0);
        file.read_exact(&mut page[27 + lacing.len()..])
            .map_err(decode_error)?;
        let expected = read_u32(&header, 22)?;
        page[22..26].fill(0);
        if &header[..4] != b"OggS" || header[4] != 0 || flags & !7 != 0 || crc32(&page) != expected
        {
            return Err(decode_error("invalid Vorbis page or checksum"));
        }
        if active.is_none() {
            if flags & 3 != 2 || seq != 0 || !seen.insert(serial) || links.len() >= 65536 {
                return Err(decode_error(
                    "invalid Vorbis chain beginning or repeated serial",
                ));
            }
            if page.get(27 + lacing.len()..27 + lacing.len() + 7) != Some(b"\x01vorbis") {
                return Err(decode_error("mixed-codec Ogg chains are unsupported"));
            }
            active = Some(serial);
            sequence = 0;
            continuation = false;
            start = offset;
            previous_granule = 0;
        } else if flags & 2 != 0 {
            return Err(decode_error("Vorbis BOS before previous EOS"));
        }
        if active != Some(serial) || sequence != seq || (flags & 1 != 0) != continuation {
            return Err(decode_error("multiplexed or discontinuous Vorbis pages"));
        }
        sequence = sequence.wrapping_add(1);
        if let Some(last) = lacing.last() {
            continuation = *last == 255
        }
        let granule = u64::from_le_bytes(header[6..14].try_into().map_err(decode_error)?);
        if granule != u64::MAX {
            if granule > i64::MAX as u64 || granule < previous_granule {
                return Err(decode_error("invalid Vorbis granule progression"));
            }
            previous_granule = granule;
        }
        offset += page.len() as u64;
        if offset > length {
            return Err(decode_error("Vorbis page exceeds retained source length"));
        }
        if flags & 4 != 0 {
            if continuation || granule == u64::MAX || granule == 0 {
                return Err(decode_error("invalid Vorbis final granule"));
            }
            // The demuxer resolves a nonzero initial granule origin per link.
            let link = Link {
                start,
                length: offset - start,
                frames: granule,
            };
            let decoder = LinkDecoder::open(Window::new(file, link)?)?;
            let current = (decoder.sample_rate, decoder.mask);
            if format.is_some_and(|previous| previous != current) {
                return Err(decode_error(
                    "Vorbis chain changes its clock or speaker layout",
                ));
            }
            format = Some(current);
            let frames = decoder.remaining_frames;
            links.push(Link { frames, ..link });
            active = None;
            file.seek(SeekFrom::Start(offset)).map_err(decode_error)?;
        }
    }
    if active.is_some() || links.is_empty() {
        return Err(decode_error("Vorbis chain has no complete EOS"));
    }
    Ok(Some(links))
}
struct Window {
    file: File,
    start: u64,
    length: u64,
    position: u64,
}
impl Window {
    fn new(file: &File, link: Link) -> Result<Self, Error> {
        Ok(Self {
            file: file.try_clone().map_err(decode_error)?,
            start: link.start,
            length: link.length,
            position: 0,
        })
    }
}
impl Read for Window {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let count = out
            .len()
            .min((self.length - self.position).min(usize::MAX as u64) as usize);
        self.file
            .seek(SeekFrom::Start(self.start + self.position))?;
        let count = self.file.read(&mut out[..count])?;
        self.position += count as u64;
        Ok(count)
    }
}
impl Seek for Window {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let position = match from {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(n) => i128::from(self.length) + i128::from(n),
            SeekFrom::Current(n) => i128::from(self.position) + i128::from(n),
        };
        if position < 0 || position > i128::from(self.length) {
            return Err(std::io::Error::other("seek outside Vorbis link"));
        }
        self.position = position as u64;
        Ok(self.position)
    }
}
impl symphonia::core::io::MediaSource for Window {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.length)
    }
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for byte in bytes {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x80000000 != 0 {
                (crc << 1) ^ 0x04c11db7
            } else {
                crc << 1
            };
        }
    }
    crc
}
