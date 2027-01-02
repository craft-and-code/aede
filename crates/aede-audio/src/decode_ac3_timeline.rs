//! Packet admission and exact trimming of encoder delay and padding.
use super::{HEADER, INVALID, index_syncframes, inspect};
use symphonia::core::{
    codecs::{CODEC_TYPE_EAC3, CodecParameters},
    errors::{Error, Result},
    formats::{Cue, FormatOptions, FormatReader, Packet, SeekMode, SeekTo, SeekedTo, Track},
    io::MediaSourceStream,
    meta::Metadata,
    units::TimeBase,
};

/// What a container declares about samples that are not part of the programme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::decode) enum Trim {
    /// Nothing is declared: every decoded sample is played.
    None,
    /// MP4: keep `end - start` samples of the track, starting at `start`.
    Range { clock: u32, start: u64, end: u64 },
    /// Matroska: encoder delay, final padding and the number of blocks.
    Edges {
        delay_ns: u64,
        padding_ns: u64,
        blocks: u64,
    },
}

/// Take the format from the first packet, because containers describe AC-3
/// loosely. Returns the PCM frames in one packet.
pub(in crate::decode) fn describe(packet: &[u8], params: &mut CodecParameters) -> Result<u64> {
    let (info, channels, _) = inspect(packet)?;
    params
        .for_codec(CODEC_TYPE_EAC3)
        .with_sample_rate(info.header.sample_rate)
        .with_channels(channels)
        .with_extra_data(packet.get(..HEADER).ok_or(INVALID)?.into());
    params.bits_per_sample = None;
    Ok(index_syncframes(packet)
        .map_err(|_| INVALID)?
        .iter()
        .map(|entry| u64::from(entry.header.samples))
        .sum())
}

/// Inspect the selected track's first packet and apply its container's trim.
pub(in crate::decode) fn admit(
    mut inner: Box<dyn FormatReader>,
    selected: u32,
    mut params: CodecParameters,
    trim: Trim,
) -> Result<(Box<dyn FormatReader>, CodecParameters)> {
    let first = loop {
        let packet = inner.next_packet()?;
        if packet.track_id() == selected {
            break packet;
        }
    };
    let unit = describe(&first.data, &mut params)?;
    let rate = params.sample_rate.ok_or(INVALID)?;
    let window = Window::new(trim, unit, rate)?;
    if let Some(window) = &window {
        params
            .with_n_frames(window.end - window.start)
            .with_time_base(TimeBase::new(1, rate));
        params.start_ts = 0;
    }
    let mut tracks = inner.tracks().to_vec();
    tracks
        .iter_mut()
        .find(|track| track.id == selected)
        .ok_or(INVALID)?
        .codec_params = params.clone();
    let reader = Admitted {
        inner,
        tracks,
        selected,
        first: Some(first),
        window,
    };
    Ok((Box::new(reader), params))
}

/// The programme's samples, counted over packets of equal length.
pub(super) struct Window {
    unit: u64,
    pub(super) start: u64,
    pub(super) end: u64,
    at: u64,
    /// Beyond this position the container contradicts its own index.
    limit: u64,
}

impl Window {
    pub(super) fn new(trim: Trim, unit: u64, rate: u32) -> Result<Option<Self>> {
        let (start, end, limit) = match trim {
            Trim::None => return Ok(None),
            Trim::Range { clock, start, end } => {
                if clock != rate {
                    return Err(Error::Unsupported("AC-3 timeline uses another clock"));
                }
                // Packets past an early edit are decoded and dropped.
                (start, end, u64::MAX)
            }
            Trim::Edges {
                delay_ns,
                padding_ns,
                blocks,
            } => {
                let frames = |ns: u64| {
                    ((u128::from(ns) * u128::from(rate) + 500_000_000) / 1_000_000_000) as u64
                };
                let total = blocks.checked_mul(unit).ok_or(INVALID)?;
                let end = total.checked_sub(frames(padding_ns)).ok_or(INVALID)?;
                (frames(delay_ns), end, total)
            }
        };
        if unit == 0 || start >= end {
            return Err(INVALID);
        }
        Ok(Some(Self {
            unit,
            start,
            end,
            at: 0,
            limit,
        }))
    }

    fn trim(&mut self, packet: Packet) -> Result<Packet> {
        if self.at >= self.limit {
            return Err(INVALID);
        }
        let next = self.at + self.unit;
        let head = self.start.saturating_sub(self.at).min(self.unit);
        let tail = next.saturating_sub(self.end).min(self.unit - head);
        let kept = self.unit - head - tail;
        let time = self.at.saturating_sub(self.start);
        self.at = next;
        Ok(Packet::new_trimmed_from_boxed_slice(
            packet.track_id(),
            time,
            kept,
            head as u32,
            tail as u32,
            packet.data,
        ))
    }
}

/// Returns the packet read ahead for inspection, then the others, trimmed.
struct Admitted {
    inner: Box<dyn FormatReader>,
    tracks: Vec<Track>,
    selected: u32,
    first: Option<Packet>,
    window: Option<Window>,
}

impl FormatReader for Admitted {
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
        self.tracks.iter().find(|track| track.id == self.selected)
    }
    fn seek(&mut self, _: SeekMode, _: SeekTo) -> Result<SeekedTo> {
        Err(Error::Unsupported(
            "AC-3 seeks require reopening with codec pre-roll",
        ))
    }
    fn next_packet(&mut self) -> Result<Packet> {
        let packet = match self.first.take() {
            Some(packet) => packet,
            None => self.inner.next_packet()?,
        };
        match &mut self.window {
            Some(window) if packet.track_id() == self.selected => window.trim(packet),
            _ => Ok(packet),
        }
    }
    fn into_inner(self: Box<Self>) -> MediaSourceStream {
        self.inner.into_inner()
    }
}
