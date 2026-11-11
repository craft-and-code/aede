//! Imported album proofs use the same complete-programme admission as native preview.
use super::loudness::{Measurement, ProgrammeFile};
use crate::analysis::FileAnalysis;
/// A missing, malformed, differently decoded or stale proof is an explicit miss.
/// A current silent/unmeasurable programme is known evidence with no gain.
/// Keep imported report bytes as historical evidence; never rewrite their attribution.
pub(super) fn preferred(
    analyses: &[FileAnalysis],
    files: &[ProgrammeFile],
) -> Option<Option<Measurement>> {
    if files
        .iter()
        .any(|f| f.selection.is_some() || f.assume_alac_layout || f.dsd_pcm_rate != 88200)
    {
        return None;
    }
    preferred_paths(
        analyses,
        &files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
    )
}

pub(super) fn preferred_paths(
    analyses: &[FileAnalysis],
    paths: &[&str],
) -> Option<Option<Measurement>> {
    if paths.is_empty() {
        return None;
    }
    // Producers anchor the proof on a member row. Ignore unrelated album records before
    // JSON conversion and metadata admission, even in a large imported library.
    let members: std::collections::HashSet<_> = paths.iter().copied().collect();
    let paths = paths
        .iter()
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    let mut cache = aede_audio::loudness::ProgrammeCache::default();
    analyses
        .iter()
        .rev()
        .filter(|a| a.source == "flaccompagnon" && members.contains(a.path.as_str()))
        .find_map(|analysis| {
            let raw = analysis.source_data.as_ref()?.get("album_loudness")?;
            let value = serde_json::from_str(&raw.to_string_compact()).ok()?;
            // No cancellation is requested in this synchronous metadata-only adapter.
            cache
                .import_report(&paths, &value, crate::PCM_DECODER_PROVENANCE, || Ok(()))
                .ok()
                .flatten()
                .map(|programme| programme.measurement())
        })
}
