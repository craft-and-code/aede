//! Compatibility adapter over the single shared source-depth reader.
use super::{Error, FlacMd5Status, SeekResult};
use crate::playback::format::IntegerPcmFormat;
use std::path::Path;
/// Shared integer FLAC/WAV decoding; the core only maps application errors.
pub struct IntegerFileDecoder(aede_audio::integer::IntegerFileDecoder);
impl IntegerFileDecoder {
    /// Open a regular source without DSP or fallback.
    pub fn open(path: &Path) -> Result<Self, Error> {
        aede_audio::integer::IntegerFileDecoder::open(path)
            .map(Self)
            .map_err(map_error)
    }
    /// Original precision, source clock and speaker order.
    pub fn format(&self) -> IntegerPcmFormat {
        self.0.format()
    }
    /// Original FLAC PCM signature, finalized only at EOF.
    pub fn flac_md5_status(&self) -> Option<FlacMd5Status> {
        self.0.flac_md5_status()
    }
    /// Read complete source-depth interleaved frames.
    pub fn read_frames(&mut self, output: &mut [i32]) -> Result<usize, Error> {
        self.0.read_frames(output).map_err(map_error)
    }
    /// Discard a checked prefix without producing listening history.
    pub fn skip_frames(
        &mut self,
        frames: u64,
        cancelled: impl FnMut() -> bool,
    ) -> Result<SeekResult, Error> {
        self.0.skip_frames(frames, cancelled).map_err(map_error)
    }
}
pub(super) fn map_error(error: aede_audio::integer::Error) -> Error {
    use aede_audio::integer::Error as E;
    match error {
        E::Decode(s) => Error::Decode(flaccompagnon_core::AnalysisError::Decode(s)),
        E::InvalidFormat => Error::InvalidFormat,
        E::InvalidBuffer => Error::InvalidBuffer,
        E::IncompleteFrame => Error::IncompleteFrame,
        E::ChannelLayout(s) => Error::ChannelLayout(s),
        E::SeekCancelled => Error::SeekCancelled,
        E::FlacMd5Mismatch => Error::FlacMd5Mismatch,
        E::UnsupportedIntegerSource(s) => Error::UnsupportedIntegerSource(s),
    }
}
#[cfg(test)]
#[path = "integer_tests.rs"]
mod tests;
