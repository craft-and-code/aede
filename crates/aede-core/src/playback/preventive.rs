//! Reuse current attributed true-peak measurements without decoding or changing source files.
use crate::{
    analysis::FileAnalysis,
    conclusions::Conclusions,
    model::{AudioFile, Catalog},
};
pub(crate) fn current_report(a: &FileAnalysis, path: &str, size: u64, mtime: u64) -> bool {
    a.path == path
        && a.source == "flaccompagnon"
        && a.error.is_none()
        && a.still_applies(size, mtime)
        && a.decoder_is_current()
}
pub(crate) fn report_peak(a: &FileAnalysis) -> Option<f32> {
    let linear = |db: f64| {
        let p = 10_f64.powf(db / 20.);
        (db.is_finite() && p.is_finite() && p <= f64::from(f32::MAX)).then_some(p as f32)
    };
    let peak = linear(a.true_peak_dbtp?)?;
    Some(a.peak_dbfs.and_then(linear).map_or(peak, |p| peak.max(p)))
}
/// True peak including the stored sample floor; clipping-only reports need no LUFS value.
pub fn analysis_peak(analyses: &[FileAnalysis], file: &AudioFile) -> Option<f32> {
    analyses.iter().rev().find_map(|a| {
        current_report(a, &file.path, file.size, file.mtime)
            .then(|| report_peak(a))
            .flatten()
    })
}
/// Album scope uses one maximum only if every retained member has a current peak.
/// Missing evidence remains unknown; it never acquires a fabricated zero peak.
pub fn source_peak(
    catalog: &Catalog,
    cache: &Conclusions,
    file: &AudioFile,
    album: bool,
) -> Option<f32> {
    let peak = |f: &AudioFile| {
        analysis_peak(&cache.analyses, f).or_else(|| analysis_peak(&catalog.analyses, f))
    };
    if album {
        let Some(release) = catalog
            .tracks
            .iter()
            .find(|t| t.file_id == file.id)
            .and_then(|t| t.release_id)
        else {
            return peak(file);
        };
        let mut maximum = 0_f32;
        let mut found = false;
        for track in catalog
            .tracks
            .iter()
            .filter(|t| t.release_id == Some(release))
        {
            maximum = maximum.max(peak(catalog.file(track.file_id)?)?);
            found = true;
        }
        if found { Some(maximum) } else { None }
    } else {
        peak(file)
    }
}
#[cfg(test)]
#[path = "preventive_tests.rs"]
mod tests;
