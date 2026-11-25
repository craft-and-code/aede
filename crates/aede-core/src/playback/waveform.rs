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
        envelope
            .push_interleaved(
                &block.samples.iter().map(|v| *v as f32).collect::<Vec<_>>(),
                usize::from(format.channels()),
            )
            .map_err(|error| error.to_string())?;
        if start.elapsed() > budget || envelope.frames() > u64::from(format.sample_rate()) * 86400 {
            return Err("waveform decode budget exceeded".into());
        }
    }
    // EOF/header validation can also consume the remaining time budget.
    if start.elapsed() > budget {
        return Err("waveform decode budget exceeded".into());
    }
    if envelope.frames() == 0 {
        return Err("empty audio source".into());
    }
    let mut waveform = envelope
        .finish(format.sample_rate())
        .map_err(|error| error.to_string())?;
    // Existing clients accept [0,1] display heights. The shared analysis data
    // retains overs; only this presentation projection is clipped.
    for peak in &mut waveform.peaks {
        *peak = peak.min(1.);
    }
    Ok(waveform)
}
#[cfg(test)]
#[path = "waveform_tests.rs"]
mod tests;
