//! Progressive file decoding for local and remote playback drivers.
//!
//! The decoder yields complete, finite, interleaved `f64` frames in the
//! source sample rate and channel layout. It does not own an audio device.
//! [`IntegerFileDecoder`] separately preserves source-depth integer PCM for
//! native 16/24/32-bit mono/stereo FLAC and WAV, without changing that float API.

use std::fmt;
use std::path::Path;

use aede_audio::decode::PcmStreamDecoder;
use aede_dsp::ChannelLayout;
use flaccompagnon_core::AnalysisError;

mod ffmpeg;
pub(crate) use ffmpeg::FfmpegStream;
mod flac;
#[cfg(test)]
mod flac_source;
mod integer;

pub use integer::IntegerFileDecoder;

pub use aede_audio::integer::{FlacMd5Status, SeekResult};

/// A file or buffer that cannot satisfy the playback PCM contract.
#[derive(Debug)]
pub enum Error {
    /// The underlying file could not be opened or decoded.
    Decode(AnalysisError),
    /// The file header describes an unusable PCM format.
    InvalidFormat,
    /// The caller's buffer is empty or cannot hold complete frames.
    InvalidBuffer,
    /// A decoded packet does not contain complete frames.
    IncompleteFrame,
    /// A decoded packet contains a non-finite sample.
    NonFiniteSample,
    /// A multichannel stream's speaker positions could not be established.
    ChannelLayout(String),
    /// An external decoder could not be started or did not finish cleanly.
    External(String),
    /// The requested position exceeds the representable source-frame count.
    InvalidPosition,
    /// Seeking requires a newly opened stream, before any PCM is read.
    SeekAfterStart,
    /// The caller stopped a progressive seek before reaching its target.
    SeekCancelled,
    /// The completely decoded FLAC audio disagrees with its STREAMINFO MD5.
    FlacMd5Mismatch,
    /// The source lies outside the initial exact integer PCM profile.
    UnsupportedIntegerSource(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(error) => write!(f, "audio decode failed: {error}"),
            Self::InvalidFormat => f.write_str("audio file has an invalid PCM format"),
            Self::InvalidBuffer => f.write_str("output buffer must hold complete PCM frames"),
            Self::IncompleteFrame => f.write_str("decoded packet has an incomplete PCM frame"),
            Self::NonFiniteSample => f.write_str("decoded packet contains a non-finite sample"),
            Self::ChannelLayout(error) => write!(f, "cannot identify channel positions: {error}"),
            Self::External(error) => write!(f, "external audio decoder failed: {error}"),
            Self::InvalidPosition => f.write_str("seek position exceeds the source-frame range"),
            Self::SeekAfterStart => f.write_str("seek requires a newly opened PCM stream"),
            Self::SeekCancelled => f.write_str("audio seek was cancelled"),
            Self::FlacMd5Mismatch => {
                f.write_str("decoded FLAC audio does not match its STREAMINFO MD5")
            }
            Self::UnsupportedIntegerSource(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Decode(error) => Some(error),
            _ => None,
        }
    }
}

impl From<AnalysisError> for Error {
    fn from(error: AnalysisError) -> Self {
        Self::Decode(error)
    }
}

/// Decodes one local audio file progressively into caller-owned PCM buffers.
///
/// Each successful read produces at most one decoded packet. Short reads are
/// normal; only `Ok(0)` means end of stream. The caller can feed the returned
/// portion of the buffer to `aede-dsp` after creating a matching PCM format.
pub struct FileDecoder {
    inner: Source,
    sample_rate: u32,
    channels: u16,
    layout: ChannelLayout,
    pending: Vec<f64>,
    pending_offset: usize,
    finished: bool,
    // Declared after the decoder so all handles close before Windows cleanup.
    image_source: Option<crate::data_image::Materialized>,
}

enum Source {
    Flac(flac::FlacStream),
    Native(PcmStreamDecoder),
    Ffmpeg(FfmpegStream),
    CueApe(crate::cue::Playback),
    Chapter(crate::bluray::Playback),
    #[cfg(feature = "experimental-ac3")]
    Film(crate::film_chapters::Playback),
}

// Use the header from the same probe that supplied the decoded format.
fn header_layout(channels: u16, mask: Option<u32>) -> Result<ChannelLayout, Error> {
    let mask = mask
        .or(match channels {
            1 => Some(0x4),
            2 => Some(0x3),
            _ => None,
        })
        .ok_or_else(|| Error::ChannelLayout("no channel mask in the stream header".into()))?;
    if mask.count_ones() != u32::from(channels) {
        return Err(Error::ChannelLayout(
            "channel mask disagrees with the decoder".into(),
        ));
    }
    if channels <= 2 && !matches!(mask, 0x1 | 0x3 | 0x4) {
        return Err(Error::ChannelLayout(
            "non-front mono/stereo speaker positions require an explicit supported route".into(),
        ));
    }
    ChannelLayout::from_mask(mask).map_err(|_| Error::InvalidFormat)
}

impl FileDecoder {
    /// Open a local file and read its format without decoding the whole track.
    pub fn open(path: &Path) -> Result<Self, Error> {
        Self::open_with_fallback(
            path,
            true,
            aede_audio::decode::DecodeOptions::default(),
            Default::default(),
        )
    }

    /// Background analysis never launches an external decoder with uncontrolled producer work.
    pub fn open_native(path: &Path) -> Result<Self, Error> {
        Self::open_with_fallback(
            path,
            false,
            aede_audio::decode::DecodeOptions::default(),
            Default::default(),
        )
    }

    fn open_with_fallback(
        path: &Path,
        fallback: bool,
        options: aede_audio::decode::DecodeOptions,
        rate: aede_audio::dsd::ListeningRate,
    ) -> Result<Self, Error> {
        // Refuse special files before the first reader can block while opening them.
        crate::copy::validate_source(path)
            .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?;
        let (inner, sample_rate, channels) = if let Some(native) = flac::FlacStream::open(path)? {
            let sample_rate = native.sample_rate;
            let channels = native.channels;
            (Source::Flac(native), sample_rate, channels)
        } else {
            match PcmStreamDecoder::open_for_playback_with_rate(path, options, rate) {
                Ok(native) => {
                    let channels =
                        u16::try_from(native.channels).map_err(|_| Error::InvalidFormat)?;
                    let sample_rate = native.sample_rate;
                    (Source::Native(native), sample_rate, channels)
                }
                Err(native_error) => {
                    let native_error = AnalysisError::Decode(native_error.to_string());
                    if !fallback {
                        return Err(Error::Decode(native_error));
                    }
                    let tags = match crate::tags::read(path).ok() {
                        Some(tags)
                            if matches!(
                                tags.properties.codec.as_str(),
                                "opus" | "aac" | "alac"
                            ) =>
                        {
                            tags
                        }
                        _ => return Err(Error::Decode(native_error)),
                    };
                    if options.assume_alac_layout && tags.properties.codec == "alac" {
                        return Err(Error::Decode(native_error));
                    }
                    let sample_rate = tags.properties.sample_rate.ok_or(Error::InvalidFormat)?;
                    let channels = tags.properties.channels.ok_or(Error::InvalidFormat)?;
                    let external = FfmpegStream::open(path, sample_rate, channels)?;
                    (Source::Ffmpeg(external), sample_rate, channels)
                }
            }
        };
        Self::from_parts(inner, sample_rate, channels)
    }
    /// Open one catalogue source, enforcing cached SACD track boundaries.
    pub fn open_selected(
        path: &Path,
        selection: Option<crate::sacd::Selection>,
    ) -> Result<Self, Error> {
        Self::open_selected_with_options(
            path,
            selection,
            aede_audio::decode::DecodeOptions::default(),
        )
    }
    /// Open one source using an explicit native decoding policy.
    pub fn open_selected_with_options(
        path: &Path,
        selection: Option<crate::sacd::Selection>,
        options: aede_audio::decode::DecodeOptions,
    ) -> Result<Self, Error> {
        Self::open_selected_with_rate(path, selection, options, Default::default())
    }
    /// Open a selection at an explicit native DSD listening clock.
    pub fn open_selected_with_rate(
        path: &Path,
        selection: Option<crate::sacd::Selection>,
        options: aede_audio::decode::DecodeOptions,
        rate: aede_audio::dsd::ListeningRate,
    ) -> Result<Self, Error> {
        let Some(selection) = selection else {
            return Self::open_with_fallback(path, true, options, rate);
        };
        crate::copy::validate_source(path).map_err(|e| Error::Decode(AnalysisError::Decode(e)))?;
        let native = PcmStreamDecoder::open_sacd_selection_with_rate(
            path,
            selection.native(),
            aede_audio::dsd::Profile::Listening,
            rate,
        )
        .map_err(|e| Error::Decode(AnalysisError::Decode(e.to_string())))?;
        let rate = native.sample_rate;
        let channels = u16::try_from(native.channels).map_err(|_| Error::InvalidFormat)?;
        Self::from_parts(Source::Native(native), rate, channels)
    }

    /// Decode one ordinary encoded member without opening the image as audio.
    pub fn open_image_member(
        image: &Path,
        member: &crate::data_image::Entry,
        options: aede_audio::decode::DecodeOptions,
        rate: aede_audio::dsd::ListeningRate,
    ) -> Result<Self, Error> {
        Self::open_image_member_cancellable(image, member, options, rate, || false)
    }

    /// Stage an encoded member with cooperative cancellation before decoding.
    pub fn open_image_member_cancellable(
        image: &Path,
        member: &crate::data_image::Entry,
        options: aede_audio::decode::DecodeOptions,
        rate: aede_audio::dsd::ListeningRate,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Self, Error> {
        if let Some(range) = &member.cue {
            if cancelled() {
                return Err(Error::SeekCancelled);
            }
            let clip = crate::cue::Playback::open(image, member, range.clone())
                .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?;
            if cancelled() {
                return Err(Error::SeekCancelled);
            }
            return Self::from_parts(Source::CueApe(clip), 44_100, 2);
        }
        if let Some(range) = &member.chapter {
            if cancelled() {
                return Err(Error::SeekCancelled);
            }
            #[cfg(feature = "experimental-ac3")]
            if crate::film_chapters::is_film(image) {
                let film = crate::film_chapters::Playback::open(image, member, range)
                    .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?;
                let (rate, channels) = (film.sample_rate, film.channels);
                return Self::from_parts(Source::Film(film), rate, channels);
            }
            let chapter = crate::bluray::Playback::open(image, member, range)
                .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?;
            let (rate, channels) = (chapter.sample_rate, chapter.channels);
            return Self::from_parts(Source::Chapter(chapter), rate, channels);
        }
        let source = crate::data_image::Materialized::open_cancellable(
            image,
            &member.path,
            member.size,
            cancelled,
        )
        .map_err(|e| Error::Decode(AnalysisError::Decode(e.to_string())))?;
        crate::tags::read_audio_member(source.path())
            .map_err(|e| Error::Decode(AnalysisError::Decode(e.to_string())))?;
        let mut decoder = Self::open_with_fallback(source.path(), true, options, rate)?;
        decoder.image_source = Some(source);
        Ok(decoder)
    }
    fn from_parts(inner: Source, sample_rate: u32, channels: u16) -> Result<Self, Error> {
        if sample_rate == 0 || channels == 0 {
            return Err(Error::InvalidFormat);
        }
        let layout = match (channels, &inner) {
            (_, Source::Flac(native)) => native.layout,
            (_, Source::Chapter(chapter)) => {
                ChannelLayout::from_mask(chapter.channel_mask).map_err(|_| Error::InvalidFormat)?
            }
            (_, Source::Native(native)) => header_layout(channels, native.channel_mask)?,
            #[cfg(feature = "experimental-ac3")]
            (_, Source::Film(film)) => header_layout(channels, film.channel_mask)?,
            (1, _) => ChannelLayout::MONO,
            (2, _) => ChannelLayout::STEREO,
            (_, Source::Ffmpeg(_)) => ChannelLayout::Unknown(channels),
            (_, Source::CueApe(_)) => return Err(Error::InvalidFormat),
        };
        Ok(Self {
            inner,
            sample_rate,
            channels,
            layout,
            pending: Vec::new(),
            pending_offset: 0,
            finished: false,
            image_source: None,
        })
    }

    /// Sample rate of the decoded PCM, in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Number of interleaved channels in each frame.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Speaker positions, when the decoder exposes them.
    pub fn channel_layout(&self) -> ChannelLayout {
        self.layout
    }

    /// FLAC source MD5 status, or `None` for another codec.
    ///
    /// Verification uses original integer samples before float conversion or
    /// DSP and becomes conclusive only at EOF. Stopping early leaves it pending.
    /// Progressive seeking also decodes the discarded prefix and therefore
    /// still permits whole-source verification when the remainder reaches EOF.
    /// Scoped source evidence from the decoder actually used, without a second read.
    pub fn integrity(&self) -> Option<aede_audio::integrity::SourceReport> {
        let mut report = match &self.inner {
            Source::Flac(source) => source.integrity(),
            Source::Native(source) => source.integrity(),
            Source::Ffmpeg(_) | Source::CueApe(_) | Source::Chapter(_) => return None,
            #[cfg(feature = "experimental-ac3")]
            Source::Film(_) => return None,
        };
        if self.image_source.is_some() {
            report.scope = "image_selection";
        }
        Some(report)
    }
    /// Current original-integer FLAC digest status for this decoder visit.
    pub fn flac_md5_status(&self) -> Option<FlacMd5Status> {
        match &self.inner {
            Source::Flac(native) => Some(native.md5_status()),
            _ => None,
        }
    }

    /// Fill a buffer with complete frames and return the number of frames.
    ///
    /// The buffer must be nonempty and its length divisible by `channels()`.
    /// A rejected buffer is unchanged and does not advance decoding. A valid
    /// buffer may receive fewer frames than it can hold, even before EOF.
    pub fn read_frames(&mut self, output: &mut [f64]) -> Result<usize, Error> {
        let channels = usize::from(self.channels);
        if output.is_empty() || !output.len().is_multiple_of(channels) {
            return Err(Error::InvalidBuffer);
        }
        if !self.fill_pending()? {
            return Ok(0);
        }

        let count = output.len().min(self.pending.len() - self.pending_offset);
        output[..count]
            .copy_from_slice(&self.pending[self.pending_offset..self.pending_offset + count]);
        self.pending_offset += count;
        Ok(count / channels)
    }

    /// Interactive playback may skip native FLAC packets without decoding the prefix.
    /// Other formats retain progressive pre-roll; integrity reports partial coverage.
    pub(crate) fn skip_frames_for_playback(
        &mut self,
        frames: u64,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SeekResult, Error> {
        if cancelled() {
            return Err(Error::SeekCancelled);
        }
        let origin = match &mut self.inner {
            Source::CueApe(clip) => {
                let actual = clip
                    .seek(frames)
                    .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?;
                if cancelled() {
                    return Err(Error::SeekCancelled);
                }
                self.pending.clear();
                self.pending_offset = 0;
                self.finished = false;
                return Ok(SeekResult {
                    frames: actual,
                    reached_eof: actual < frames,
                });
            }
            Source::Chapter(chapter) => {
                let actual = chapter.seek(frames);
                self.pending.clear();
                self.pending_offset = 0;
                self.finished = false;
                return Ok(SeekResult {
                    frames: actual,
                    reached_eof: actual < frames,
                });
            }
            #[cfg(feature = "experimental-ac3")]
            Source::Film(film) => {
                let actual = film.seek(frames);
                self.pending.clear();
                self.pending_offset = 0;
                self.finished = false;
                return Ok(SeekResult {
                    frames: actual,
                    reached_eof: actual < frames,
                });
            }
            Source::Flac(source) => source.seek_frame(frames)?.unwrap_or(0),
            #[cfg(feature = "experimental-ac3")]
            Source::Native(source) => source
                .seek_ac3(frames)
                .map_err(|error| Error::Decode(AnalysisError::Decode(error.0)))?
                .unwrap_or(0),
            _ => 0,
        };
        let result = self.skip_frames(frames - origin, cancelled)?;
        Ok(SeekResult {
            frames: origin + result.frames,
            reached_eof: result.reached_eof,
        })
    }

    /// Discard up to `frames` complete source frames from the current position.
    ///
    /// This uses the ordinary decoder, preserving encoder-delay and end-trim
    /// handling exactly. Memory stays bounded by one decoded packet, but work
    /// grows with the traversed audio. Cancellation is checked before decoding
    /// and after at most 4096 discarded frames; an individual decoder call may
    /// still block on I/O. On cancellation or a decode error, discard this
    /// decoder: its partially advanced position is not a successful seek.
    pub fn skip_frames(
        &mut self,
        frames: u64,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<SeekResult, Error> {
        let channels = usize::from(self.channels);
        let mut skipped = 0;
        loop {
            if cancelled() {
                return Err(Error::SeekCancelled);
            }
            if skipped == frames {
                return Ok(SeekResult {
                    frames: skipped,
                    reached_eof: false,
                });
            }
            if !self.fill_pending()? {
                if cancelled() {
                    return Err(Error::SeekCancelled);
                }
                return Ok(SeekResult {
                    frames: skipped,
                    reached_eof: true,
                });
            }
            let available = (self.pending.len() - self.pending_offset) / channels;
            let count = available.min((frames - skipped).min(4096) as usize);
            self.pending_offset += count * channels;
            skipped += count as u64;
        }
    }

    fn fill_pending(&mut self) -> Result<bool, Error> {
        if self.finished {
            return Ok(false);
        }
        let channels = usize::from(self.channels);
        while self.pending_offset == self.pending.len() {
            let chunk = match &mut self.inner {
                Source::Flac(native) => native.next_chunk()?,
                Source::Native(native) => native
                    .next_chunk_f64()
                    .map_err(|e| Error::Decode(AnalysisError::Decode(e.to_string())))?,
                Source::Ffmpeg(external) => external.next_chunk()?,
                Source::CueApe(clip) => clip
                    .next_chunk()
                    .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?,
                #[cfg(feature = "experimental-ac3")]
                Source::Film(film) => film
                    .next_chunk()
                    .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?,
                Source::Chapter(chapter) => chapter
                    .next_chunk()
                    .map_err(|error| Error::Decode(AnalysisError::Decode(error)))?,
            };
            let Some(chunk) = chunk else {
                self.finished = true;
                return Ok(false);
            };
            if !chunk.len().is_multiple_of(channels) {
                return Err(Error::IncompleteFrame);
            }
            if chunk.iter().any(|sample| !sample.is_finite()) {
                return Err(Error::NonFiniteSample);
            }
            self.pending = chunk;
            self.pending_offset = 0;
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "decoder_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "decoder_vorbis_tests.rs"]
mod vorbis_tests;
