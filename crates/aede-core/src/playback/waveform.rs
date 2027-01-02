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
    decode_catalogue(path, budget, selection, None)
}

/// Decode one exact data-image member or native SACD selection.
pub fn decode_catalogue(
    path: &Path,
    budget: Duration,
    selection: Option<crate::sacd::Selection>,
    member: Option<&crate::data_image::Entry>,
) -> Result<Waveform, String> {
    decode_with_estimate(path, budget, selection, member, None).map_err(|error| error.to_string())
}

/// Why an estimated decode did not return a complete envelope.
#[derive(Debug)]
pub enum DecodeError {
    /// The actual or estimated decode time exceeds the requested budget.
    BudgetExceeded,
    /// The selected source could not produce a valid complete waveform.
    Source(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BudgetExceeded => formatter.write_str("waveform decode budget exceeded"),
            Self::Source(message) => formatter.write_str(message),
        }
    }
}

fn within_reach(elapsed: Duration, budget: Duration, decoded_ms: u64, expected_ms: u64) -> bool {
    // Measure for three seconds and allow a twofold increase in decoding speed.
    elapsed < Duration::from_secs(3)
        || elapsed.as_millis().saturating_mul(u128::from(expected_ms))
            <= budget
                .as_millis()
                .saturating_mul(u128::from(decoded_ms) * 2)
}

/// Decode the complete selection, using a known source duration to abandon slow reads early.
pub fn decode_with_estimate(
    path: &Path,
    budget: Duration,
    selection: Option<crate::sacd::Selection>,
    member: Option<&crate::data_image::Entry>,
    expected_ms: Option<u64>,
) -> Result<Waveform, DecodeError> {
    let start = Instant::now();
    if selection.is_some() && member.is_some() {
        return Err(DecodeError::Source("conflicting waveform sources".into()));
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
    };
    if start.elapsed() > budget {
        return Err(DecodeError::BudgetExceeded);
    }
    let decoder = decoder.map_err(|error| DecodeError::Source(error.to_string()))?;
    let mut track =
        PcmTrack::from_decoder(decoder).map_err(|error| DecodeError::Source(error.to_string()))?;
    let format = track.format();
    let mut envelope = Envelope::new();
    while let Some(block) = track
        .read_block::<Infallible>(|_| Ok(()))
        .map_err(|error| DecodeError::Source(error.to_string()))?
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
            .map_err(|error| DecodeError::Source(error.to_string()))?;
        let elapsed = start.elapsed();
        let rate = u64::from(format.sample_rate());
        if envelope.frames() > rate * 86400 {
            return Err(DecodeError::Source(
                "waveform decode budget exceeded".into(),
            ));
        }
        let decoded_ms = envelope.frames() * 1_000 / rate;
        if elapsed > budget
            || expected_ms.is_some_and(|ms| !within_reach(elapsed, budget, decoded_ms, ms))
        {
            return Err(DecodeError::BudgetExceeded);
        }
    }
    // EOF/header validation can also consume the remaining time budget.
    if start.elapsed() > budget {
        return Err(DecodeError::BudgetExceeded);
    }
    if envelope.frames() == 0 {
        return Err(DecodeError::Source("empty audio source".into()));
    }
    envelope
        .finish(format.sample_rate())
        .map_err(|error| DecodeError::Source(error.to_string()))
}
#[cfg(test)]
#[path = "waveform_tests.rs"]
mod tests;
