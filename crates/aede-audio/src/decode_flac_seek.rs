use std::panic::{AssertUnwindSafe, catch_unwind};
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo};

use super::DecodeError;

pub(crate) fn packet_origin(
    format: &mut dyn FormatReader,
    track_id: u32,
    frame: u64,
) -> Result<u64, DecodeError> {
    let seek = catch_unwind(AssertUnwindSafe(|| {
        format.seek(
            SeekMode::Accurate,
            SeekTo::TimeStamp {
                ts: frame,
                track_id,
            },
        )
    }))
    .map_err(|_| DecodeError("FLAC seek rejected malformed source data".into()))?
    .map_err(|error| DecodeError(error.to_string()))?;
    if seek.track_id != track_id || seek.required_ts != frame || seek.actual_ts > frame {
        return Err(DecodeError(
            "FLAC seek returned an invalid source cursor".into(),
        ));
    }
    Ok(seek.actual_ts)
}

#[cfg(feature = "output")]
#[derive(Default)]
pub(crate) struct PlaybackSeek {
    pub(crate) target_frames: u64,
    pub(crate) discard_frames: u64,
}

#[cfg(feature = "output")]
impl super::PcmStreamDecoder {
    pub(crate) fn open_at_playback_offset(
        path: &std::path::Path,
        seconds: f64,
        current: &impl Fn() -> Result<(), String>,
    ) -> Result<(Self, PlaybackSeek), String> {
        let open = || {
            current()?;
            let decoder = Self::open_for_playback(path).map_err(|error| error.to_string());
            current()?;
            decoder
        };
        let mut decoder = open()?;
        let target = |decoder: &Self| (seconds * f64::from(decoder.sample_rate)) as u64;
        let requested = target(&decoder);
        match decoder.seek_playback_prefix(requested, || current().map_err(DecodeError)) {
            Ok(discard_frames) => Ok((
                decoder,
                PlaybackSeek {
                    target_frames: requested,
                    discard_frames,
                },
            )),
            // Some FLACs cannot be positioned reliably by the demuxer. Start a
            // fresh reader and retain the progressively validated path.
            Err(_) => open().map(|decoder| {
                let frames = target(&decoder);
                (
                    decoder,
                    PlaybackSeek {
                        target_frames: frames,
                        discard_frames: frames,
                    },
                )
            }),
        }
    }

    /// Position a fresh decoder at a native FLAC packet and return the remaining
    /// number of source frames to discard. Other sources retain their pre-roll.
    fn seek_playback_prefix(
        &mut self,
        frames: u64,
        current: impl Fn() -> Result<(), DecodeError>,
    ) -> Result<u64, DecodeError> {
        use super::{DecoderOptions, StreamSource, make_decoder};

        current()?;
        let StreamSource::Pcm(pcm) = &mut self.source else {
            return Ok(frames);
        };
        let Some(total) = pcm.expected_frames else {
            return Ok(frames);
        };
        if !pcm.native_flac || frames == 0 || frames >= total {
            return Ok(frames);
        }
        if pcm.seek_origin.is_some() || pcm.decoded_frames != 0 || pcm.decoder_eof || pcm.failed {
            return Err(DecodeError("FLAC seek requires a fresh decoder".into()));
        }
        let result = (|| {
            let origin = packet_origin(pcm.format.as_mut(), pcm.track_id, frames)?;
            current()?;
            if origin > 0 {
                // A suffix still checks each packet, but cannot verify the full-stream digest.
                pcm.decoder = make_decoder(
                    pcm.decoder.codec_params(),
                    &DecoderOptions { verify: false },
                )
                .map_err(|error| DecodeError(error.to_string()))?;
                pcm.expected_frames = Some(total - origin);
                pcm.digest_verdict = crate::integrity::Verdict::Partial;
            } else {
                pcm.decoder.reset();
            }
            pcm.seek_origin = Some(origin);
            current()?;
            Ok(frames - origin)
        })();
        if result.is_err() {
            pcm.failed = true;
        }
        result
    }
}

#[cfg(all(test, feature = "output"))]
#[path = "decode_flac_seek_tests.rs"]
mod tests;
