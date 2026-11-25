//! Shared programme measurement over original listening PCM, independent of devices and effects.
//! The existing DSP meter owns gating/true peak; adapters only supply admitted decoder blocks.
pub use crate::dsp::loudness::Measurement;
use crate::dsp::{PcmFormat, loudness::LoudnessProgramme};
pub use crate::source_identity::file_revision;
mod cache;
mod native;
pub use cache::{MeasuredProgramme, ProgrammeCache};
/// Decoder adapter for a single source; returned PCM remains owned by the reader.
pub trait ProgrammeReader {
    /// The source's measurement format, before playback gain/effects.
    fn format(&self) -> PcmFormat;
    /// Return complete original frames, checking cancellation during progressive decoding.
    fn next_pcm(
        &mut self,
        current: &dyn Fn() -> Result<(), String>,
    ) -> Result<Option<&[f64]>, String>;
}
/// Measure one ordered programme with a single integrated gate history.
/// `None` from the factory denotes an explicitly unsupported source, not successful EOF.
/// Source failures and cancellation abort the complete result, never a partial album.
pub fn measure_readers<S, R: ProgrammeReader>(
    sources: &[S],
    mut open: impl FnMut(&S) -> Result<Option<R>, String>,
    current: impl Fn() -> Result<(), String>,
) -> Result<Option<Measurement>, String> {
    let mut meter = LoudnessProgramme::new();
    for source in sources {
        current()?;
        let reader = open(source)?;
        current()?;
        let Some(mut reader) = reader else {
            return Ok(None);
        };
        let format = reader.format();
        if !matches!(format.channels(), 1 | 2) {
            return Ok(None);
        }
        loop {
            current()?;
            let Some(samples) = reader.next_pcm(&current)? else {
                break;
            };
            // Decoder priming may consume encoded input without yielding audio yet.
            if !samples.is_empty() {
                meter
                    .push(format, samples)
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    current()?;
    meter.measurement().map_err(|error| error.to_string())
}
#[cfg(test)]
#[path = "loudness_tests.rs"]
mod tests;

#[cfg(feature = "loudness-json")]
mod report;
