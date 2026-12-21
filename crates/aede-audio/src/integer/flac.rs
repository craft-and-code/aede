//! Progressive FLAC decoding with verification of the original integer PCM.
//!
//! The FlacCompagnon preview API does not expose decoder verification options.
//! Use the shared reference FLAC codec through the Symphonia decoder interface:
//! its validator hashes samples
//! before conversion to float, with FLAC's signed little-endian interleaving.

use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use aede_dsp::ChannelLayout;
use symphonia::core::audio::{AudioBufferRef, SampleBuffer, SignalSpec};
use symphonia::core::codecs::{CODEC_TYPE_FLAC, Decoder, DecoderOptions};
use symphonia::core::conv::ConvertibleSample;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatReader;

use super::{Error, FlacMd5Status};
use crate::decode::flac_native::ReferenceDecoder;

#[cfg(feature = "flac-encode")]
#[path = "flac_encode.rs"]
mod encode;
#[cfg(feature = "flac-encode")]
pub use encode::{FlacReencodeError, reencode_flac_frames};

pub(super) type IntegerFlacStream = FlacDecoder<i32>;

pub struct FlacDecoder<S: ConvertibleSample> {
    format: Box<dyn FormatReader>,
    decoder: Box<ReferenceDecoder>,
    track_id: u32,
    spec: SignalSpec,
    buffer: Option<SampleBuffer<S>>,
    declared_frames: Option<u64>,
    decoded_frames: u64,
    skipped_frames: u64,
    bits_per_sample: u32,
    native_container: bool,
    integer_output: bool,
    status: FlacMd5Status,
    finished: bool,
    failure: Option<String>,
    pub sample_rate: u32,
    pub channels: u16,
    pub layout: ChannelLayout,
}

impl<S: ConvertibleSample> FlacDecoder<S> {
    pub fn open(path: &Path) -> Result<Option<Self>, Error> {
        catch_unwind(AssertUnwindSafe(|| Self::open_inner(path)))
            .unwrap_or_else(|_| Err(decode_error("FLAC decoder rejected a malformed header")))
    }

    fn open_inner(path: &Path) -> Result<Option<Self>, Error> {
        let file = super::open_regular(path)?;
        Self::open_file_inner(file)
    }

    fn open_file_inner(file: File) -> Result<Option<Self>, Error> {
        let Some(probed) = crate::decode::FlacAudioSource::probe(file).map_err(decode_error)?
        else {
            return Ok(None);
        };
        let native_container = probed.native_container;
        let track = probed.format.default_track().ok_or(Error::InvalidFormat)?;
        if track.codec_params.codec != CODEC_TYPE_FLAC {
            return Ok(None);
        }
        if probed.format.tracks().len() != 1 {
            return Err(decode_error("multiplexed FLAC playback is unsupported"));
        }
        // Native and Ogg readers supply the 34-byte STREAMINFO as extra data.
        // An all-zero signature is absent: avoid meaningless hash work.
        let has_signature = track
            .codec_params
            .extra_data
            .as_deref()
            .and_then(|info| info.get(18..34))
            .is_some_and(|digest| digest.iter().any(|&byte| byte != 0));
        // The stream catches codec failures at open, seek and decode. Keeping
        // the concrete FLAC codec also lets a full read return its PCM digest.
        let decoder = ReferenceDecoder::try_new(
            &track.codec_params,
            &DecoderOptions {
                verify: has_signature,
            },
        )
        .map_err(decode_error)?;
        let params = decoder.codec_params();
        let sample_rate = params.sample_rate.ok_or(Error::InvalidFormat)?;
        let mask = params.channels.ok_or(Error::InvalidFormat)?;
        let channels = u16::try_from(mask.count()).map_err(|_| Error::InvalidFormat)?;
        let layout = ChannelLayout::from_mask(mask.bits()).map_err(|_| Error::InvalidFormat)?;
        let bits_per_sample = params.bits_per_sample.ok_or(Error::InvalidFormat)?;
        if sample_rate == 0 || channels == 0 || !(4..=32).contains(&bits_per_sample) {
            return Err(Error::InvalidFormat);
        }
        let declared_frames = params.n_frames.filter(|&frames| frames != 0);
        let track_id = track.id;
        Ok(Some(Self {
            format: probed.format,
            decoder: Box::new(decoder),
            track_id,
            spec: SignalSpec::new(sample_rate, mask),
            buffer: None,
            declared_frames,
            decoded_frames: 0,
            skipped_frames: 0,
            bits_per_sample,
            native_container,
            integer_output: false,
            status: if has_signature {
                FlacMd5Status::Pending
            } else {
                FlacMd5Status::NoSignature
            },
            finished: false,
            failure: None,
            sample_rate,
            channels,
            layout,
        }))
    }

    pub fn integrity(&self) -> crate::integrity::SourceReport {
        use crate::integrity::{DigestEvidence, SourceReport, Verdict};
        let partial = self.skipped_frames > 0;
        let covered = !partial && (self.finished || self.status == FlacMd5Status::Mismatch);
        SourceReport {
            codec: "FLAC",
            scope: "audio_stream",
            decoded_frames: self.decoded_frames,
            completed: covered,
            structure: if partial && self.failure.is_none() {
                Verdict::Partial
            } else if covered && self.declared_frames == Some(self.decoded_frames) {
                Verdict::Verified
            } else if covered && self.declared_frames.is_none() {
                Verdict::Unsupported
            } else if self.failure.is_some() {
                Verdict::Failed
            } else {
                Verdict::Pending
            },
            container_checksum: if partial {
                Verdict::Partial
            } else if covered {
                Verdict::Verified
            } else if self.failure.is_some() {
                Verdict::Partial
            } else {
                Verdict::Pending
            },
            decoded_digest: DigestEvidence {
                algorithm: "md5",
                verdict: match self.status {
                    FlacMd5Status::NoSignature => Verdict::MissingReference,
                    FlacMd5Status::Pending if partial => Verdict::Partial,
                    FlacMd5Status::Pending => Verdict::Pending,
                    FlacMd5Status::Verified => Verdict::Verified,
                    FlacMd5Status::Mismatch => Verdict::Failed,
                },
                expected: None,
                actual: None,
            },
        }
    }
    pub(super) fn total_frames(&self) -> Option<u64> {
        self.declared_frames
    }

    pub fn md5_status(&self) -> FlacMd5Status {
        self.status
    }

    /// Seek a fresh native FLAC reader to the packet containing `frame`.
    /// Returns its source cursor; the caller discards the leading samples of that packet before resuming.
    /// Ogg, unknown lengths and EOF retain progressive seeking. A skipped prefix
    /// makes complete-stream MD5/CRC evidence partial, even after suffix EOF.
    pub fn seek_frame(&mut self, frame: u64) -> Result<Option<u64>, Error> {
        if self.decoded_frames != 0
            || self.skipped_frames != 0
            || self.finished
            || self.failure.is_some()
        {
            return Err(decode_error("FLAC seek requires a fresh decoder"));
        }
        if frame == 0
            || !self.native_container
            || self.declared_frames.is_none_or(|total| frame >= total)
        {
            return Ok(None);
        }
        let result = catch_unwind(AssertUnwindSafe(|| {
            let origin =
                crate::decode::flac_seek::packet_origin(self.format.as_mut(), self.track_id, frame)
                    .map_err(decode_error)?;
            self.decoder.reset();
            self.skipped_frames = origin;
            Ok(Some(origin))
        }))
        .unwrap_or_else(|_| Err(decode_error("FLAC seek rejected malformed source data")));
        if let Err(error) = &result {
            self.failure = Some(error.to_string());
        }
        result
    }

    pub fn next_chunk(&mut self) -> Result<Option<Vec<S>>, Error> {
        if self.status == FlacMd5Status::Mismatch {
            return Err(Error::FlacMd5Mismatch);
        }
        if let Some(failure) = &self.failure {
            return Err(decode_error(failure));
        }
        if self.finished {
            return Ok(None);
        }
        // The pinned codec has unchecked arithmetic/assertions on malformed
        // frames. Contain those failures here and never expose clean EOF after
        // a partially advanced decoder has failed. No panic recovery resumes it.
        let result =
            catch_unwind(AssertUnwindSafe(|| self.next_chunk_inner())).unwrap_or_else(|_| {
                Err(decode_error(
                    "FLAC decoder rejected an unsupported or malformed frame",
                ))
            });
        if let Err(error) = &result {
            self.failure = Some(error.to_string());
        }
        result
    }

    fn next_chunk_inner(&mut self) -> Result<Option<Vec<S>>, Error> {
        let packet = match self.format.next_packet() {
            Ok(packet) => packet,
            Err(SymError::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                return self.finish();
            }
            Err(error) => return Err(decode_error(error)),
        };
        if packet.track_id() != self.track_id {
            return Err(decode_error("multiplexed FLAC playback is unsupported"));
        }
        if self.native_container && packet.ts != self.skipped_frames + self.decoded_frames {
            return Err(decode_error(
                "FLAC frames are missing, repeated or out of order",
            ));
        }
        let header = *packet.data.get(3).ok_or(Error::IncompleteFrame)?;
        let frame_bits = match (header >> 1) & 7 {
            0 => self.bits_per_sample,
            1 => 8,
            2 => 12,
            4 => 16,
            5 => 20,
            6 => 24,
            7 => 32,
            _ => return Err(Error::InvalidFormat),
        };
        let assignment = header >> 4;
        let frame_channels = match assignment {
            0..=7 => u16::from(assignment) + 1,
            8..=10 => 2,
            _ => return Err(Error::InvalidFormat),
        };
        if frame_bits != self.bits_per_sample
            || frame_channels != self.channels
            || frame_sample_rate(&packet.data, self.sample_rate) != Some(self.sample_rate)
        {
            return Err(Error::InvalidFormat);
        }
        let decoded = self.decoder.decode(&packet).map_err(decode_error)?;
        if *decoded.spec() != self.spec {
            return Err(Error::InvalidFormat);
        }
        // The pinned FLAC codec emits S32 with valid bits left-aligned. Never
        // let its integer adapter silently quantize a future floating result.
        if self.integer_output {
            let AudioBufferRef::S32(samples) = &decoded else {
                return Err(Error::InvalidFormat);
            };
            use symphonia::core::audio::Signal;
            let padding_mask = (1_u32 << (32 - self.bits_per_sample)) - 1;
            for channel in 0..usize::from(self.channels) {
                if samples
                    .chan(channel)
                    .iter()
                    .any(|sample| (*sample as u32) & padding_mask != 0)
                {
                    return Err(Error::InvalidFormat);
                }
            }
        }
        let frames = decoded.frames() as u64;
        if frames == 0 || packet.dur != frames || packet.trim_start != 0 || packet.trim_end != 0 {
            return Err(decode_error(
                "FLAC packet disagrees with its decoded frame count",
            ));
        }
        self.decoded_frames = self
            .decoded_frames
            .checked_add(frames)
            .ok_or(Error::InvalidFormat)?;
        if self
            .declared_frames
            .is_some_and(|expected| self.skipped_frames + self.decoded_frames > expected)
        {
            return Err(decode_error("FLAC exceeds its declared source-frame count"));
        }
        let capacity = decoded.capacity() * usize::from(self.channels);
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| buffer.capacity() < capacity)
        {
            self.buffer = Some(SampleBuffer::new(decoded.capacity() as u64, self.spec));
        }
        let buffer = self.buffer.as_mut().ok_or(Error::InvalidBuffer)?;
        buffer.copy_interleaved_ref(decoded);
        Ok(Some(buffer.samples().to_vec()))
    }

    fn finish(&mut self) -> Result<Option<Vec<S>>, Error> {
        if self
            .declared_frames
            .is_some_and(|expected| self.skipped_frames + self.decoded_frames != expected)
        {
            return Err(decode_error(
                "FLAC ended before its declared source-frame count",
            ));
        }
        if self.status == FlacMd5Status::Pending && self.skipped_frames == 0 {
            match self.decoder.finalize().verify_ok {
                Some(true) => self.status = FlacMd5Status::Verified,
                Some(false) => {
                    self.status = FlacMd5Status::Mismatch;
                    return Err(Error::FlacMd5Mismatch);
                }
                None => {
                    return Err(decode_error(
                        "FLAC decoder did not provide MD5 verification",
                    ));
                }
            }
        }
        self.finished = true;
        Ok(None)
    }
}

impl IntegerFlacStream {
    /// Reuse native FLAC validation on the same descriptor used for admission.
    pub(super) fn open_integer(file: File) -> Result<Self, Error> {
        let stream = catch_unwind(AssertUnwindSafe(|| Self::open_file_inner(file)))
            .unwrap_or_else(|_| Err(decode_error("FLAC decoder rejected a malformed header")))?;
        let mut stream = stream.ok_or(Error::UnsupportedIntegerSource(
            "integer playback requires native FLAC or PCM WAV",
        ))?;
        if !stream.native_container
            || !matches!(stream.bits_per_sample, 16 | 24 | 32)
            || !matches!(stream.layout, ChannelLayout::MONO | ChannelLayout::STEREO)
        {
            return Err(Error::UnsupportedIntegerSource(
                "integer FLAC playback requires native 16/24/32-bit mono or stereo",
            ));
        }
        stream.integer_output = true;
        Ok(stream)
    }

    pub(super) fn bits_per_sample(&self) -> u32 {
        self.bits_per_sample
    }
}

/// Compute the FLAC STREAMINFO MD5 from a complete, validated original PCM
/// stream. Works when the stored MD5 is absent and never edits the input.
pub fn compute_flac_md5(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<[u8; 16], Error> {
    let mut stream = FlacDecoder::<i32>::open(path)?
        .ok_or_else(|| decode_error("not a supported FLAC stream"))?;
    stream.decoder.enable_md5();
    loop {
        if cancelled() {
            return Err(decode_error("cancelled"));
        }
        if stream.next_chunk()?.is_none() {
            break;
        }
    }
    if cancelled() {
        return Err(decode_error("cancelled"));
    }
    if stream.decoded_frames == 0 {
        return Err(decode_error("FLAC stream contains no audio frames"));
    }
    stream
        .decoder
        .decoded_md5()
        .ok_or_else(|| decode_error("FLAC decoder did not compute an MD5"))
}

// Ogg's FLAC mapper checks frame CRCs, but unlike the native reader it does
// not check format declarations against STREAMINFO. Inspect only the small
// header; the validated UTF-8 counter and block-size suffix precede the rate.
fn frame_sample_rate(data: &[u8], stream_rate: u32) -> Option<u32> {
    let codes = [
        0, 88_200, 176_400, 192_000, 8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000,
    ];
    let code = data.get(2)? & 15;
    match code {
        0 => Some(stream_rate),
        1..=11 => Some(codes[usize::from(code)]),
        12..=14 => {
            let counter_bytes = match data.get(4)?.leading_ones() {
                0 => 1,
                size @ 2..=7 => size as usize,
                _ => return None,
            };
            let block_bytes = match data[2] >> 4 {
                6 => 1,
                7 => 2,
                _ => 0,
            };
            let offset = 4 + counter_bytes + block_bytes;
            if code == 12 {
                Some(u32::from(*data.get(offset)?) * 1000)
            } else {
                let bytes: [u8; 2] = data.get(offset..offset + 2)?.try_into().ok()?;
                Some(u32::from(u16::from_be_bytes(bytes)) * if code == 14 { 10 } else { 1 })
            }
        }
        _ => None,
    }
}

fn decode_error(error: impl std::fmt::Display) -> Error {
    Error::Decode(error.to_string())
}

#[cfg(test)]
#[path = "flac_seek_tests.rs"]
mod seek_tests;
