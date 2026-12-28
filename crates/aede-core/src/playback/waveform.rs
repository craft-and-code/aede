//! Progressive complete-track peak envelope, bounded independently of track length.
use super::stream::PcmTrack;
use std::convert::Infallible;
use std::path::Path;
use std::time::{Duration, Instant};
// The analysis crate owns the envelope algorithm; this adapter only acquires
// checked catalogue sources and preserves the existing display-wire contract.
use flaccompagnon_core::waveform::Envelope;
pub use flaccompagnon_core::waveform::Waveform;
/// Decode an explicitly selected local source with bounded memory and a wall-clock budget.
/// The caller must validate source identity before and after this read.
pub fn decode(path: &Path, budget: Duration) -> Result<Waveform, String> {
    decode_selected(path, budget, None)
}

/// Decode only the chosen native source, including source-relative duration.
pub fn decode_selected(
    path: &Path,
    budget: Duration,
    selection: Option<crate::sacd::Selection>,
) -> Result<Waveform, String> {
    decode_catalogue(path, budget, selection, None, None)
}

/// The failure that another attempt at the same source would repeat.
pub const OVER_BUDGET: &str = "waveform decode budget exceeded";

/// Long enough to measure a source's real pace, short enough to give up early.
const TRIAL: Duration = Duration::from_secs(3);

/// Whether decoding at the pace so far would still end within the budget.
fn within_reach(elapsed: Duration, budget: Duration, decoded_ms: u64, expected_ms: u64) -> bool {
    elapsed < TRIAL
        || elapsed.as_millis() * u128::from(expected_ms)
            <= budget.as_millis() * u128::from(decoded_ms)
}

/// Decode one exact data-image member or native SACD selection.
/// With a known duration, a source too slow for the budget is abandoned after a
/// short trial: a two-hour concert must not hold a worker for the whole minute.
pub fn decode_catalogue(
    path: &Path,
    budget: Duration,
    selection: Option<crate::sacd::Selection>,
    member: Option<&crate::data_image::Entry>,
    expected_ms: Option<u64>,
) -> Result<Waveform, String> {
    let start = Instant::now();
    if selection.is_some() && member.is_some() {
        return Err("conflicting waveform sources".into());
    }
    let decoder = if let Some(member) = member {
        super::decoder::FileDecoder::open_image_member_cancellable(
            path,
            member,
            Default::default(),
            Default::default(),
            || start.elapsed() > budget,
        )
    } else {
        super::decoder::FileDecoder::open_selected(path, selection)
    }
    .map_err(|error| error.to_string())?;
    let mut track = PcmTrack::from_decoder(decoder).map_err(|error| error.to_string())?;
    let format = track.format();
    let mut envelope = Envelope::new();
    while let Some(block) = track
        .read_block::<Infallible>(|_| Ok(()))
        .map_err(|error| error.to_string())?
    {
        // This display envelope is bounded at unity. Clamp the finite f64
        // samples before narrowing so a valid over cannot turn into infinity.
        let display_samples = block
            .samples
            .iter()
            .map(|sample| sample.abs().min(1.) as f32)
            .collect::<Vec<_>>();
        envelope
            .push_interleaved(&display_samples, usize::from(format.channels()))
            .map_err(|error| error.to_string())?;
        let decoded_ms = envelope.frames() * 1_000 / u64::from(format.sample_rate());
        if expected_ms.is_some_and(|ms| !within_reach(start.elapsed(), budget, decoded_ms, ms)) {
            return Err(OVER_BUDGET.into());
        }
        if start.elapsed() > budget || envelope.frames() > u64::from(format.sample_rate()) * 86400 {
            return Err(OVER_BUDGET.into());
        }
    }
    // EOF/header validation can also consume the remaining time budget.
    if start.elapsed() > budget {
        return Err(OVER_BUDGET.into());
    }
    if envelope.frames() == 0 {
        return Err("empty audio source".into());
    }
    envelope
        .finish(format.sample_rate())
        .map_err(|error| error.to_string())
}
#[cfg(test)]
#[path = "waveform_tests.rs"]
mod tests;
