//! Versioned original-audio features beside the catalogue, never inside source files or personal opinions.
use crate::playback::stream::PcmTrack;
use aede_moods::{Extractor, Features, RATE};
use std::path::Path;
use std::time::{Duration, Instant};
mod cache;
pub use cache::{InputIdentity, Record, load, save};
/// Decode/resample with existing Aède and FlacCompagnon primitives into bounded descriptor state.
/// Checkpoints may wait for foreground playback, or refuse cancellation/source replacement.
/// The active computation budget excludes checkpoint waiting; blocked OS reads retain platform limits.
pub fn extract(
    path: &Path,
    mut checkpoint: impl FnMut() -> Result<(), String>,
) -> Result<Features, String> {
    checkpoint()?;
    let mut track = PcmTrack::open_native(path).map_err(|e| e.to_string())?;
    let format = track.source_format();
    if !(1..=2).contains(&format.channels()) || !(8000..=192000).contains(&format.sample_rate()) {
        return Err("source outside native mono/stereo acoustic profile".into());
    }
    track.set_output_rate(RATE).map_err(|e| e.to_string())?;
    let origin = Instant::now();
    extract_source(
        &mut AnalysisSource {
            track,
            samples: Vec::new(),
        },
        usize::from(format.channels()),
        checkpoint,
        || origin.elapsed(),
    )
}

trait Source {
    fn read_samples(&mut self) -> Result<Option<&[f32]>, String>;
}
struct AnalysisSource {
    track: PcmTrack,
    samples: Vec<f32>,
}
impl Source for AnalysisSource {
    fn read_samples(&mut self) -> Result<Option<&[f32]>, String> {
        let Some(block) = self
            .track
            .read_block::<std::convert::Infallible>(|_| Ok(()))
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        // The descriptor API consumes float32; this branch never returns samples to playback.
        self.samples.clear();
        self.samples
            .extend(block.samples.iter().map(|sample| *sample as f32));
        Ok(Some(&self.samples))
    }
}

fn check_budget(active: Duration) -> Result<(), String> {
    if active > Duration::from_secs(180) {
        Err("acoustic active computation budget exceeded".into())
    } else {
        Ok(())
    }
}

// Keep budget accounting on the same path for native decoding and controlled clocks.
fn extract_source(
    track: &mut impl Source,
    channels: usize,
    mut checkpoint: impl FnMut() -> Result<(), String>,
    mut now: impl FnMut() -> Duration,
) -> Result<Features, String> {
    let mut extractor = Extractor::new(channels)?;
    let mut active = Duration::ZERO;
    loop {
        checkpoint()?;
        let step = now();
        let samples = track.read_samples()?;
        active += now().saturating_sub(step);
        check_budget(active)?;
        let Some(samples) = samples else {
            break;
        };
        let mut parked = Duration::ZERO;
        let step = now();
        extractor.push(samples, || {
            let before = now();
            let result = checkpoint();
            parked += now().saturating_sub(before);
            result
        })?;
        active += now().saturating_sub(step).saturating_sub(parked);
        check_budget(active)?;
    }
    checkpoint()?;
    extractor.finish()
}
#[cfg(test)]
#[path = "audio_features_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "audio_features_budget_tests.rs"]
mod budget_tests;

/// Check that a cached measurement still describes the regular original file.
pub fn original_matches(input: &InputIdentity) -> bool {
    let path = Path::new(&input.path);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return false;
    }
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        !metadata.file_type().is_symlink()
            && crate::user::PlaybackSource {
                size: input.size,
                mtime: input.modified,
                mtime_ns: Some(input.nanos),
            }
            .matches_metadata(&metadata)
    })
}
