//! Core compatibility mapping for the single checked shared FLAC stream.
use super::{Error, integer::map_error};
use std::{ops::Deref, path::Path};
pub(super) struct FlacStream(aede_audio::integer::FlacDecoder<f64>);
impl Deref for FlacStream {
    type Target = aede_audio::integer::FlacDecoder<f64>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl FlacStream {
    pub fn open(path: &Path) -> Result<Option<Self>, Error> {
        aede_audio::integer::FlacDecoder::open(path)
            .map(|v| v.map(Self))
            .map_err(map_error)
    }
    pub fn seek_frame(&mut self, frame: u64) -> Result<Option<u64>, Error> {
        self.0.seek_frame(frame).map_err(map_error)
    }
    pub fn next_chunk(&mut self) -> Result<Option<Vec<f64>>, Error> {
        self.0.next_chunk().map_err(map_error)
    }
}
#[cfg(test)]
#[path = "flac_tests.rs"]
mod tests;
