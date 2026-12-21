//! Acoustic analysis of catalogued albums with FlacCompagnon's Rust library.
//!
//! Album membership comes from Aède's catalog, including multi-disc releases.
//! Measurements retain FlacCompagnon's provenance in Aède's analysis table.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use flaccompagnon_core::{self as fc, FileAnalysis, FolderReport, ScanOptions};

use crate::model::{Catalog, Id};
use crate::text;

/// A reusable upstream result together with its complete attributed source entry.
#[derive(Debug, Clone)]
pub struct SavedFileAnalysis {
    /// Typed fields used for cache validity and human presentation.
    pub analysis: FileAnalysis,
    /// Original measurement date, independent of later report rewrites.
    pub result_at_ns: u64,
    // Shared because one artist report may be reused by several album groups.
    source: std::sync::Arc<serde_json::Value>,
}

/// Read reusable results without discarding fields unknown to this upstream build.
///
/// The upstream reader validates its report contract, and the catalog reader
/// validates the interpreted measurements and exact per-entry dates. Raw source
/// entries remain separate from the typed projection used to select cache hits.
pub fn saved_report(
    text: &str,
    report_date: u64,
) -> Result<Vec<SavedFileAnalysis>, crate::analysis::ImportError> {
    use crate::analysis::{ImportError, UTF8_BOM};
    let text = text.strip_prefix(UTF8_BOM).unwrap_or(text);
    let report = fc::report::parse_json(text).map_err(ImportError::Json)?;
    let dates: Vec<_> = crate::analysis::parse_report_at(text, report_date)?
        .files
        .into_iter()
        .map(|file| file.result_at_ns)
        .collect();
    let mut value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| ImportError::Json(error.to_string()))?;
    let files = value
        .get_mut("report")
        .and_then(|report| report.get_mut("files"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or(ImportError::Malformed("report.files must be an array"))?;
    if report.files.len() != files.len() || dates.len() != files.len() {
        return Err(ImportError::Malformed(
            "report entries must have valid paths",
        ));
    }
    Ok(report
        .files
        .into_iter()
        .zip(dates)
        .zip(std::mem::take(files))
        .map(|((analysis, result_at_ns), source)| SavedFileAnalysis {
            analysis,
            result_at_ns,
            source: std::sync::Arc::new(source),
        })
        .collect())
}

/// Serialize an upstream report while preserving the date of every measurement.
///
/// Dates are decimal strings in an additive file-entry field ignored by upstream
/// readers. Reused results retain their original date, even in a newly written
/// report containing freshly decoded tracks. Reused entries retain all original
/// fields, including nested unknown measurements. The current complete-programme
/// evidence replaces that one derived field without refreshing the track's date.
/// Fresh entries keep upstream float stabilization; integer precision is retained in both cases.
pub fn report_json_with_dates(
    report: &FolderReport,
    dates: &BTreeMap<String, u64>,
    reused: &BTreeMap<String, &SavedFileAnalysis>,
) -> Result<String, crate::analysis::ImportError> {
    use crate::analysis::{ImportError, RESULT_DATE_FIELD};
    let text =
        fc::report::build_json(report).map_err(|error| ImportError::Json(error.to_string()))?;
    let mut value: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| ImportError::Json(error.to_string()))?;
    drop(text);
    let files = value
        .get_mut("report")
        .and_then(|report| report.get_mut("files"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or(ImportError::Malformed("report.files must be an array"))?;
    for file in files {
        let album_loudness = file.get("album_loudness").cloned();
        let path = file
            .get("path")
            .and_then(serde_json::Value::as_str)
            .ok_or(ImportError::Malformed("report entries must have paths"))?;
        let date = dates.get(path).ok_or(ImportError::Malformed(
            "a measurement date is required for each report entry",
        ))?;
        if let Some(saved) = reused.get(path) {
            if saved.analysis.path != path
                || saved.source.get("path").and_then(serde_json::Value::as_str) != Some(path)
            {
                return Err(ImportError::Malformed(
                    "reused report entry has a different path",
                ));
            }
            *file = saved.source.as_ref().clone();
        }
        let fields = file
            .as_object_mut()
            .ok_or(ImportError::Malformed("report entries must be objects"))?;
        if let Some(proof) = album_loudness {
            fields.insert("album_loudness".into(), proof);
        } else {
            fields.remove("album_loudness");
        }
        fields.insert(
            RESULT_DATE_FIELD.into(),
            serde_json::Value::String(date.to_string()),
        );
    }
    serde_json::to_string_pretty(&value).map_err(|error| ImportError::Json(error.to_string()))
}

/// Prepare programme evidence only after every current album member has been assembled in order.
///
/// Cached and freshly measured tracks must be present together. The shared upstream
/// pass reuses valid ordered evidence or measures the complete programme; it never
/// derives album loudness by averaging track values. Track measurement dates stay unchanged.
/// Returns whether the report's album evidence changed, including removal after a failed member.
pub fn complete_album_loudness(
    report: &mut FolderReport,
    programmes: &[Vec<PathBuf>],
) -> Result<bool, String> {
    let mut proofs = vec![None; report.files.len()];
    for indices in programme_rows(report, programmes) {
        // The upstream helper groups disc paths into physical albums. Never
        // promote one of its subgroups to a complete catalogue programme.
        let mut files = indices
            .iter()
            .map(|&index| report.files[index].clone())
            .collect::<Vec<_>>();
        let folder = fc::album_loudness::album_folder(Path::new(&files[0].path));
        if files
            .iter()
            .any(|file| fc::album_loudness::album_folder(Path::new(&file.path)) != folder)
        {
            continue;
        }
        fc::album_loudness::analyze(&mut files, &|| false)?;
        for (index, file) in indices.into_iter().zip(files) {
            proofs[index] = file.album_loudness;
        }
    }
    let mut changed = false;
    for (file, proof) in report.files.iter_mut().zip(proofs) {
        changed |= file.album_loudness != proof;
        file.album_loudness = proof;
    }
    Ok(changed)
}

fn programme_rows(report: &FolderReport, programmes: &[Vec<PathBuf>]) -> Vec<Vec<usize>> {
    let rows: BTreeMap<_, _> = report
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| (Path::new(&file.path), index))
        .collect();
    programmes
        .iter()
        .filter(|paths| !paths.is_empty())
        .filter_map(|paths| {
            paths
                .iter()
                .map(|path| rows.get(path.as_path()).copied())
                .collect()
        })
        .collect()
}

/// Validated programme evidence ready for an in-memory catalogue overlay.
/// Source access belongs to preparation, outside the shared writer lock.
#[derive(Debug)]
pub struct PreparedAlbumLoudness(Vec<AlbumLoudnessUpdate>);
#[derive(Debug)]
struct AlbumLoudnessUpdate {
    path: String,
    size: u64,
    modified_unix: u64,
    file_md5: Option<String>,
    proof: crate::json::Json,
}
impl PreparedAlbumLoudness {
    /// Overlay only `source_data.album_loudness` on matching FlacCompagnon rows.
    /// No source is opened or inspected here; newer track fields and dates stay intact.
    /// Playback independently revalidates the proof's identities before using gain.
    pub fn attach(&self, catalog: &mut Catalog) -> usize {
        let mut attached = 0;
        for update in &self.0 {
            let Some(held) = catalog.analyses.iter_mut().find(|held| {
                held.source == "flaccompagnon"
                    && held.path == update.path
                    && held.still_applies(update.size, update.modified_unix)
                    && held
                        .file_md5
                        .as_ref()
                        .zip(update.file_md5.as_ref())
                        .is_none_or(|(a, b)| a == b)
            }) else {
                continue;
            };
            let Some(source @ crate::json::Json::Obj(_)) = held.source_data.as_mut() else {
                continue;
            };
            if source.get("album_loudness") != Some(&update.proof) {
                source.set("album_loudness", update.proof.clone());
                attached += 1;
            }
        }
        attached
    }
}
/// Validate complete current programme evidence before acquiring the catalogue writer lock.
/// Partial, stale or differently decoded programmes use the same SDK refusal as playback.
/// The returned snapshot does not replace playback's later source revalidation.
pub fn prepare_album_loudness(
    report: &FolderReport,
    programmes: &[Vec<PathBuf>],
) -> Result<PreparedAlbumLoudness, String> {
    let mut cache = aede_audio::loudness::ProgrammeCache::default();
    let mut updates = Vec::new();
    for indices in programme_rows(report, programmes) {
        let paths: Vec<_> = indices
            .iter()
            .map(|&index| PathBuf::from(&report.files[index].path))
            .collect();
        for index in indices {
            let file = &report.files[index];
            let Some(proof) = &file.album_loudness else {
                continue;
            };
            if cache
                .import_report(&paths, proof, crate::PCM_DECODER_PROVENANCE, || Ok(()))?
                .is_none()
            {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&file.path) else {
                continue;
            };
            updates.push(AlbumLoudnessUpdate {
                path: file.path.clone(),
                size: metadata.len(),
                modified_unix: crate::clock::mtime_seconds(&metadata),
                file_md5: file.file_md5.clone(),
                proof: crate::json::parse(&proof.to_string()).map_err(|error| error.to_string())?,
            });
        }
    }
    Ok(PreparedAlbumLoudness(updates))
}

/// Physical report content and complete catalogue programmes are distinct.
#[derive(Default)]
pub struct AlbumFiles {
    /// Distinct files selected for this sidecar, sorted by path.
    pub files: Vec<PathBuf>,
    /// Each exact release programme, ordered like catalogue playback.
    pub programmes: Vec<Vec<PathBuf>>,
}

/// Group catalogued files by their physical album folder.
///
/// Multiple releases in one directory produce one report, with separate programme
/// proofs. A scoped file subset cannot become a new complete programme.
pub fn album_files(catalog: &Catalog, scope: &[String]) -> BTreeMap<PathBuf, AlbumFiles> {
    let mut by_file: BTreeMap<Id, PathBuf> = BTreeMap::new();
    let mut folders: BTreeMap<PathBuf, AlbumFiles> = BTreeMap::new();
    for release in &catalog.releases {
        let folder = PathBuf::from(&release.folder);
        let mut unique = BTreeSet::new();
        let mut complete = true;
        let mut programme = Vec::new();
        for id in &release.track_ids {
            if let Some(track) = catalog.track(*id)
                && let Some(file) = catalog.file(track.file_id)
            {
                by_file.insert(track.file_id, folder.clone());
                let path = PathBuf::from(&file.path);
                if track.sacd.is_some() || track.image_member.is_some() || !unique.insert(file.id) {
                    complete = false;
                }
                programme.push(path);
            } else {
                complete = false;
            }
        }
        if complete && !programme.is_empty() {
            folders
                .entry(folder)
                .or_default()
                .programmes
                .push(programme);
        }
    }

    let mut loose = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for file in &catalog.files {
        if !scope.is_empty() && !scope.iter().any(|root| text::is_under(&file.path, root)) {
            continue;
        }
        let path = PathBuf::from(&file.path);
        if let Some(folder) = by_file.get(&file.id) {
            folders.entry(folder.clone()).or_default().files.push(path);
        } else if let Some(folder) = path.parent() {
            loose.entry(folder.to_path_buf()).or_default().push(path);
        }
    }
    for (folder, mut paths) in loose {
        paths.sort();
        paths.dedup();
        let entry = folders.entry(folder).or_default();
        entry.files.extend(paths.iter().cloned());
        entry.programmes.push(paths);
    }
    folders.retain(|_, album| {
        album.files.sort();
        album.files.dedup();
        !album.files.is_empty()
    });
    folders
}

/// Analyze an album's selected files concurrently, preserving catalog order.
pub fn analyze_album(
    folder: &Path,
    paths: &[PathBuf],
    options: &ScanOptions,
    threads: usize,
) -> FolderReport {
    analyze_album_with_progress(folder, paths, options, threads, |_, _, _| {})
}

/// Analyze selected album files while reporting each starting file to the caller.
/// Finish programme evidence only after merging every reused member with this file pass.
///
/// The callback runs on an analysis worker before decoding its file, so
/// a terminal client can show useful progress without changing ordering or
/// requiring the core to write to a terminal itself.
pub fn analyze_album_with_progress<F>(
    folder: &Path,
    paths: &[PathBuf],
    options: &ScanOptions,
    threads: usize,
    on_progress: F,
) -> FolderReport
where
    F: Fn(usize, usize, &Path) + Sync,
{
    let next = AtomicUsize::new(0);
    let slots: Vec<OnceLock<FileAnalysis>> = (0..paths.len()).map(|_| OnceLock::new()).collect();
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1).min(paths.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= paths.len() {
                        break;
                    }
                    on_progress(index + 1, paths.len(), &paths[index]);
                    let _ = slots[index].set(fc::analyze_file(&paths[index], options));
                }
            });
        }
    });
    let files: Vec<FileAnalysis> = slots.into_iter().filter_map(OnceLock::into_inner).collect();
    let has_flac = files.iter().any(|file| file.flac_md5.is_some());
    FolderReport {
        root: folder.to_string_lossy().to_string(),
        files,
        has_flac,
    }
}

#[cfg(test)]
#[path = "acoustic_tests.rs"]
mod tests;
