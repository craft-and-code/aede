//! Matroska Opus sample timing, including RFC 9559 block discard padding.
use super::matroska::{Block, Layout};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use symphonia::core::{
    audio::Channels,
    codecs::*,
    errors::{Error, Result},
    formats::{Cue, FormatOptions, FormatReader, Packet, SeekMode, SeekTo, SeekedTo, Track},
    io::MediaSourceStream,
    meta::Metadata,
    units::TimeBase,
};
const INVALID: Error = Error::DecodeError("invalid Matroska audio timeline");
#[derive(Clone, Copy)]
struct Window {
    frames: u64,
    start: u32,
    end: u32,
}
pub(super) struct Reader {
    inner: Box<dyn FormatReader>,
    tracks: Vec<Track>,
    selected: u32,
    windows: Vec<Window>,
    read: usize,
    at: u64,
    failed: bool,
}

fn value(bytes: &[u8], at: &mut usize) -> Result<(u64, usize)> {
    let first = *bytes.get(*at).ok_or(INVALID)?;
    let width = first.leading_zeros() as usize + 1;
    if width > 8 {
        return Err(INVALID);
    }
    let mut v = u64::from(first & (0xffu16 >> width) as u8);
    for i in 1..width {
        v = (v << 8) | u64::from(*bytes.get(*at + i).ok_or(INVALID)?);
    }
    *at += width;
    Ok((v, width))
}
/// Split one block into its laced packets.
pub(super) fn packets(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let mut at = 0;
    value(bytes, &mut at)?;
    let flags = *bytes.get(at + 2).ok_or(INVALID)?;
    at += 3;
    let mode = (flags >> 1) & 3;
    if mode == 0 {
        return Ok(vec![bytes.get(at..).ok_or(INVALID)?]);
    }
    let count = usize::from(*bytes.get(at).ok_or(INVALID)?) + 1;
    at += 1;
    let mut lengths = Vec::with_capacity(count);
    if mode == 2 {
        let remaining = bytes.len().checked_sub(at).ok_or(INVALID)?;
        if !remaining.is_multiple_of(count) {
            return Err(INVALID);
        }
        lengths.resize(count, remaining / count);
    } else {
        for i in 0..count - 1 {
            let length = if mode == 1 {
                let mut length = 0usize;
                loop {
                    let n = *bytes.get(at).ok_or(INVALID)?;
                    at += 1;
                    length = length.checked_add(usize::from(n)).ok_or(INVALID)?;
                    if n != 255 {
                        break;
                    }
                }
                length
            } else {
                let (n, width) = value(bytes, &mut at)?;
                if i == 0 {
                    usize::try_from(n).map_err(|_| INVALID)?
                } else {
                    let difference = i128::from(n) - ((1i128 << (7 * width - 1)) - 1);
                    usize::try_from(lengths[i - 1] as i128 + difference).map_err(|_| INVALID)?
                }
            };
            lengths.push(length);
        }
        let used = lengths
            .iter()
            .try_fold(0usize, |sum, n| sum.checked_add(*n).ok_or(INVALID))?;
        lengths.push(
            bytes
                .len()
                .checked_sub(at)
                .and_then(|n| n.checked_sub(used))
                .ok_or(INVALID)?,
        );
    }
    let mut result = Vec::with_capacity(count);
    for length in lengths {
        let end = at.checked_add(length).ok_or(INVALID)?;
        result.push(bytes.get(at..end).ok_or(INVALID)?);
        at = end;
    }
    if at != bytes.len() {
        return Err(INVALID);
    }
    Ok(result)
}
fn opus_frames(data: &[u8]) -> Result<u64> {
    let toc = *data.first().ok_or(INVALID)?;
    let frames = if toc & 0x80 != 0 {
        120 << ((toc >> 3) & 3)
    } else if toc & 0x60 == 0x60 {
        480 << ((toc >> 3) & 1)
    } else if (toc >> 3) & 3 == 3 {
        2880
    } else {
        480 << ((toc >> 3) & 3)
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u64::from(*data.get(1).ok_or(INVALID)? & 63),
    };
    let samples = frames * count;
    if samples == 0 || samples > 5760 {
        return Err(INVALID);
    }
    Ok(samples)
}
fn windows(
    file: &mut File,
    blocks: &[Block],
    rate: u32,
    fixed: Option<u64>,
    opus: bool,
) -> Result<Vec<Window>> {
    let mut result = Vec::new();
    for block in blocks {
        file.seek(SeekFrom::Start(block.offset))?;
        let mut data = vec![0; block.length];
        file.read_exact(&mut data)?;
        let chunks = packets(&data)?;
        let mut discard = ((u128::from(block.padding.unsigned_abs()) * u128::from(rate)
            + 500_000_000)
            / 1_000_000_000) as u64;
        if result
            .len()
            .checked_add(chunks.len())
            .is_none_or(|n| n > 1_000_000)
        {
            return Err(Error::Unsupported("Matroska packet-index budget exceeded"));
        }
        let base = result.len();
        for chunk in chunks {
            result.push(Window {
                frames: if opus {
                    opus_frames(chunk)?
                } else {
                    fixed.unwrap_or(0)
                },
                start: 0,
                end: 0,
            });
        }
        let range = &mut result[base..];
        if !opus && fixed.is_none() {
            let crop = u32::try_from(discard).map_err(|_| INVALID)?;
            if block.padding >= 0 {
                range.last_mut().ok_or(INVALID)?.end = crop;
            } else {
                range.first_mut().ok_or(INVALID)?.start = crop;
            }
            continue;
        }
        if block.padding >= 0 {
            for window in range.iter_mut().rev() {
                let n = discard.min(window.frames);
                window.end = n as u32;
                discard -= n;
            }
        } else {
            for window in range {
                let n = discard.min(window.frames);
                window.start = n as u32;
                discard -= n;
            }
        }
        if discard != 0 {
            return Err(INVALID);
        }
    }
    Ok(result)
}
pub(super) fn configure(
    inner: Box<dyn FormatReader>,
    file: &mut File,
    layout: Layout,
    selected: u32,
    mut params: CodecParameters,
) -> Result<(Box<dyn FormatReader>, CodecParameters)> {
    // The pinned reader skips these elements. Passing their packet bytes to a
    // codec would silently omit decompression/decryption or a new CodecPrivate.
    if layout.content_encodings.contains(&selected) {
        return Err(Error::Unsupported(
            "Matroska content encodings are not supported",
        ));
    }
    if layout.codec_states.contains(&selected) {
        return Err(Error::Unsupported(
            "Matroska codec state changes are not supported",
        ));
    }
    if params.codec == CODEC_TYPE_ALAC {
        params.n_frames = None;
    }
    let opus = params.codec == CODEC_TYPE_OPUS;
    let aac = params.codec == CODEC_TYPE_AAC;
    #[cfg(feature = "experimental-ac3")]
    if params.codec == CODEC_TYPE_EAC3 {
        // Its own admission applies the declared delay and padding.
        return Ok((inner, params));
    }
    let blocks = layout.blocks.get(&selected).ok_or(INVALID)?;
    let delay_ns = *layout.delays.get(&selected).unwrap_or(&0);
    if !opus
        && !aac
        && (delay_ns != 0
            || blocks.iter().any(|b| {
                if params.codec == CODEC_TYPE_VORBIS {
                    b.padding < 0
                } else {
                    b.padding != 0
                }
            }))
    {
        return Err(Error::Unsupported(
            "Matroska trimming is not qualified for this codec",
        ));
    }
    if !opus && !aac && params.codec != CODEC_TYPE_VORBIS {
        let width = match params.codec {
            CODEC_TYPE_PCM_U8 | CODEC_TYPE_PCM_S8 => Some(1),
            CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S16BE => Some(2),
            CODEC_TYPE_PCM_S24LE | CODEC_TYPE_PCM_S24BE => Some(3),
            CODEC_TYPE_PCM_S32LE | CODEC_TYPE_PCM_S32BE | CODEC_TYPE_PCM_F32LE
            | CODEC_TYPE_PCM_F32BE => Some(4),
            CODEC_TYPE_PCM_F64LE | CODEC_TYPE_PCM_F64BE => Some(8),
            _ => None,
        };
        if let Some(width) = width {
            let stride = width * params.channels.ok_or(INVALID)?.count();
            let mut maximum = 0;
            for block in layout.blocks.get(&selected).ok_or(INVALID)? {
                file.seek(SeekFrom::Start(block.offset))?;
                let mut data = vec![0; block.length];
                file.read_exact(&mut data)?;
                for packet in packets(&data)? {
                    if packet.is_empty() || !packet.len().is_multiple_of(stride) {
                        return Err(INVALID);
                    }
                    maximum = maximum.max(packet.len() / stride);
                }
            }
            if maximum == 0 || maximum > 1_048_576 / params.channels.ok_or(INVALID)?.count() {
                return Err(INVALID);
            }
            params.max_frames_per_packet = Some(maximum as u64);
        }
        return Ok((inner, params));
    }
    let rate = if opus {
        48000
    } else {
        params.sample_rate.ok_or(INVALID)?
    };
    let mut pre_skip = 0;
    if opus {
        let head = params
            .extra_data
            .as_deref()
            .filter(|b| b.len() >= 19 && &b[..8] == b"OpusHead")
            .ok_or(INVALID)?;
        let count = usize::from(head[9]);
        let mask = *[4, 3, 7, 0x33, 0x37, 0x3f, 0x70f, 0x63f]
            .get(count.checked_sub(1).ok_or(INVALID)?)
            .ok_or(INVALID)?;
        pre_skip = u64::from(u16::from_le_bytes([head[10], head[11]]));
        params.channels = Some(Channels::from_bits_truncate(mask));
    }
    let mut windows = windows(
        file,
        layout.blocks.get(&selected).ok_or(INVALID)?,
        rate,
        if aac {
            Some(params.max_frames_per_packet.ok_or(INVALID)?)
        } else {
            None
        },
        opus,
    )?;
    let delay = ((u128::from(*layout.delays.get(&selected).unwrap_or(&0)) * u128::from(rate)
        + 500_000_000)
        / 1_000_000_000) as u64;
    if opus && (delay != pre_skip || !layout.delays.contains_key(&selected)) {
        return Err(INVALID);
    }
    {
        // Opus's decoder treats a packet start crop as including its pre-skip.
        // Combine both here so signed block padding is additional, not lost to max().
        let mut skip = if opus { pre_skip } else { delay };
        for window in &mut windows {
            let n = if aac || opus {
                skip.min(window.frames - u64::from(window.start) - u64::from(window.end))
            } else {
                skip
            };
            window.start = window
                .start
                .checked_add(u32::try_from(n).map_err(|_| INVALID)?)
                .ok_or(INVALID)?;
            skip -= n;
        }
        if skip != 0 {
            return Err(INVALID);
        }
    }
    if opus || aac {
        let total = windows.iter().try_fold(0u64, |n, w| {
            n.checked_add(w.frames - u64::from(w.start) - u64::from(w.end))
                .ok_or(INVALID)
        })?;
        if total == 0 {
            return Err(INVALID);
        }
        params.sample_rate = Some(rate);
        params.time_base = Some(TimeBase::new(1, rate));
        params.start_ts = 0;
        params.n_frames = Some(total.checked_add(pre_skip).ok_or(INVALID)?);
    }
    let mut tracks = inner.tracks().to_vec();
    tracks
        .iter_mut()
        .find(|t| t.id == selected)
        .ok_or(INVALID)?
        .codec_params = params.clone();
    Ok((
        Box::new(Reader {
            inner,
            tracks,
            selected,
            windows,
            read: 0,
            at: 0,
            failed: false,
        }),
        params,
    ))
}
impl FormatReader for Reader {
    fn try_new(_: MediaSourceStream, _: &FormatOptions) -> Result<Self> {
        Err(INVALID)
    }
    fn cues(&self) -> &[Cue] {
        self.inner.cues()
    }
    fn metadata(&mut self) -> Metadata<'_> {
        self.inner.metadata()
    }
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }
    fn default_track(&self) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == self.selected)
    }
    fn seek(&mut self, _: SeekMode, _: SeekTo) -> Result<SeekedTo> {
        Err(Error::Unsupported(
            "Matroska seeks require reopening with codec pre-roll",
        ))
    }
    fn into_inner(self: Box<Self>) -> MediaSourceStream {
        self.inner.into_inner()
    }
    fn next_packet(&mut self) -> Result<Packet> {
        if self.failed {
            return Err(INVALID);
        }
        let result = match self.inner.next_packet() {
            Ok(packet) if packet.track_id() == self.selected => {
                if let Some(w) = self.windows.get(self.read) {
                    self.read += 1;
                    let at = self.at;
                    self.at += w.frames;
                    Ok(Packet::new_trimmed_from_boxed_slice(
                        self.selected,
                        if w.frames == 0 { packet.ts() } else { at },
                        if w.frames == 0 {
                            packet.dur()
                        } else {
                            w.frames - u64::from(w.start) - u64::from(w.end)
                        },
                        w.start,
                        w.end,
                        packet.data,
                    ))
                } else {
                    Err(INVALID)
                }
            }
            Err(Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof
                    && self.read != self.windows.len() =>
            {
                Err(INVALID)
            }
            result => result,
        };
        if result.as_ref().err().is_some_and(
            |e| !matches!(e,Error::IoError(e) if e.kind()==std::io::ErrorKind::UnexpectedEof),
        ) {
            self.failed = true;
        }
        result
    }
}

#[cfg(test)]
#[path = "decode_matroska_packets_tests.rs"]
mod tests;
