//! Costly conclusions about audio bytes, independent of the rebuildable catalog.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::analysis::FileAnalysis;
use crate::fingerprint::Fingerprint;
use crate::json::{self, Json};
use crate::model::{AudioFile, Catalog, Id, IntegrityRecord};
use crate::playback::loudness::{CachedProgramme, CachedTrack, Measurement, ProgrammeFile};
use crate::store::{self, StoreError};
use aede_dsp::loudness::MEASURED_LUFS_RANGE;

/// Independent on-disk format version for the conclusions store.
pub const FORMAT_VERSION: u32 = 1;
// Version 7 admits explicit album preparation over the canonical listening
// stereo programme; older unavailable captures may describe original surround
// channels instead. Imported source analyses retain their own attribution.
const LOUDNESS_METHOD_VERSION: u32 = 7;
/// File name inside Aède's data directory.
pub const CONCLUSIONS_FILE: &str = "conclusions.json";

/// Conclusions keyed by stable paths rather than scan-local identifiers.
#[derive(Debug, Clone, Default)]
pub struct Conclusions {
    /// Path-keyed results, including results waiting for a file to return.
    pub files: BTreeMap<String, FileConclusion>,
    /// Imported measurements, including those waiting for a file to appear.
    pub analyses: Vec<FileAnalysis>,
    /// Playback loudness measurements keyed by file path and byte identity.
    pub loudness_tracks: BTreeMap<String, CachedTrack>,
    /// Album programme measurements keyed by their ordered file identities.
    pub loudness_programmes: Vec<CachedProgramme>,
}

/// Results tied to a particular version of a file's bytes.
#[derive(Debug, Clone)]
pub struct FileConclusion {
    /// File size when these results were produced.
    pub size: u64,
    /// Modification time when these results were produced.
    pub mtime: u64,
    /// Nanosecond fraction when known. Legacy results without precision only
    /// match legacy catalog rows; a fresh read must not guess their identity.
    pub mtime_subseconds: Option<u32>,
    /// The most recent integrity check.
    pub integrity: Option<IntegrityRecord>,
    /// The computed acoustic fingerprint.
    pub fingerprint: Option<Fingerprint>,
}

impl FileConclusion {
    fn applies_to(&self, file: &AudioFile, fraction: Option<u32>) -> bool {
        // A fallback zero without precision says nothing about bytes. A real
        // timestamp at the epoch still has explicit precision.
        (file.mtime > 0 || fraction.is_some())
            && self.size == file.size
            && self.mtime == file.mtime
            && self.mtime_subseconds == fraction
    }
}

/// Returns the conclusions file inside a data directory.
pub fn conclusions_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONCLUSIONS_FILE)
}

impl Conclusions {
    /// Extracts the non-derivable portion of a legacy catalog or a backup.
    pub fn from_catalog(catalog: &Catalog) -> Self {
        let mut result = Self::default();
        result.update_from_catalog(catalog);
        result
    }

    /// Current files are authoritative; absent paths are kept for later scans.
    pub fn update_from_catalog(&mut self, catalog: &Catalog) {
        for file in &catalog.files {
            self.update_file(catalog, file, file.fingerprint.as_ref());
        }
        self.analyses = catalog.analyses.clone();
    }

    fn update_file(
        &mut self,
        catalog: &Catalog,
        file: &AudioFile,
        fingerprint: Option<&Fingerprint>,
    ) {
        if file.integrity.is_some() || fingerprint.is_some() {
            self.files.insert(
                file.path.clone(),
                FileConclusion {
                    size: file.size,
                    mtime: file.mtime,
                    mtime_subseconds: catalog.file_mtime_subseconds.get(&file.path).copied(),
                    integrity: file.integrity.clone(),
                    fingerprint: fingerprint.cloned(),
                },
            );
        } else {
            self.files.remove(&file.path);
        }
    }

    /// Imports legacy fields only when no independent store exists yet.
    pub fn merge_legacy(&mut self, catalog: &Catalog) -> bool {
        let legacy = Self::from_catalog(catalog);
        let changed = !legacy.files.is_empty() || !legacy.analyses.is_empty();
        if changed {
            *self = legacy;
        }
        changed
    }

    /// Matches results to bytes, never to scan-local numeric identifiers.
    pub fn attach(&self, catalog: &mut Catalog) {
        self.attach_files(catalog);
        catalog.analyses = self.analyses.clone();
    }

    /// Attach byte-verified fingerprints and integrity results without copying analysis rows.
    pub fn attach_files(&self, catalog: &mut Catalog) {
        for file in &mut catalog.files {
            file.integrity = None;
            file.fingerprint = None;
            if let Some(record) = self.files.get(&file.path)
                && record.applies_to(file, catalog.file_mtime_subseconds.get(&file.path).copied())
            {
                file.integrity = record.integrity.clone();
                file.fingerprint = record.fingerprint.clone();
            }
        }
    }
}

/// Serializes the independent store.
pub fn to_json(conclusions: &Conclusions) -> Json {
    let mut root = Json::obj();
    root.set("format_version", FORMAT_VERSION.into());
    root.set("loudness_method_version", LOUDNESS_METHOD_VERSION.into());
    root.set(
        "pcm_admission_revision",
        crate::PCM_ADMISSION_REVISION.into(),
    );
    root.set(
        "loudness_decoder_revision",
        crate::PCM_DECODER_PROVENANCE.into(),
    );
    let mut files = Vec::with_capacity(conclusions.files.len());
    for (path, record) in &conclusions.files {
        let mut row = Json::obj();
        row.set("path", path.clone().into());
        row.set("size", record.size.into());
        row.set("mtime", record.mtime.into());
        if let Some(fraction) = record.mtime_subseconds {
            row.set("mtime_subseconds", fraction.into());
        }
        if let Some(verdict) = &record.integrity {
            let mut value = Json::obj();
            value.set("state", verdict.verdict.key().into());
            value.set("method", verdict.method.clone().into());
            value.set("checked_at", verdict.checked_at.into());
            if let crate::audit::integrity::Verdict::Damaged { detail } = &verdict.verdict {
                value.set("detail", detail.clone().into());
            }
            row.set("integrity", value);
        }
        if let Some(print) = &record.fingerprint {
            let mut value = Json::obj();
            value.set("data", print.data.clone().into());
            value.set("seconds", u64::from(print.seconds).into());
            row.set("fingerprint", value);
        }
        files.push(row);
    }
    root.set("file", Json::Arr(files));
    root.set(
        "analysis",
        Json::Arr(
            conclusions
                .analyses
                .iter()
                .map(store::analysis_to_json)
                .collect(),
        ),
    );
    root.set(
        "loudness_track",
        Json::Arr(
            conclusions
                .loudness_tracks
                .iter()
                .map(|(path, cached)| {
                    let mut row = Json::obj();
                    row.set("path", path.clone().into());
                    row.set("size", cached.size.into());
                    row.set("mtime", cached.mtime.into());
                    row.set("file_revision", cached.file_revision.clone().into());
                    if let Some(fraction) = cached.mtime_subseconds {
                        row.set("mtime_subseconds", fraction.into());
                    }
                    row.set("measurement", measurement_json(cached.measurement));
                    row
                })
                .collect(),
        ),
    );
    root.set(
        "loudness_programme",
        Json::Arr(
            conclusions
                .loudness_programmes
                .iter()
                .map(|cached| {
                    let mut row = Json::obj();
                    row.set("listening_stereo", cached.listening_stereo.into());
                    row.set(
                        "file",
                        Json::Arr(
                            cached
                                .files
                                .iter()
                                .map(|file| {
                                    let mut value = Json::obj();
                                    value.set("path", file.path.clone().into());
                                    value.set("dsd_pcm_rate", file.dsd_pcm_rate.into());
                                    if file.assume_alac_layout {
                                        value.set("assume_alac_layout", true.into());
                                    }
                                    if let Some(selection) = file.selection {
                                        value.set("sacd", selection.json());
                                    }
                                    value.set("size", file.size.into());
                                    value.set("mtime", file.mtime.into());
                                    value.set("file_revision", file.file_revision.clone().into());
                                    if let Some(fraction) = file.mtime_subseconds {
                                        value.set("mtime_subseconds", fraction.into());
                                    }
                                    value
                                })
                                .collect(),
                        ),
                    );
                    row.set("measurement", measurement_json(cached.measurement));
                    row
                })
                .collect(),
        ),
    );
    root
}

fn measurement_json(measurement: Option<Measurement>) -> Json {
    let Some(measurement) = measurement else {
        return Json::Null;
    };
    let mut value = Json::obj();
    value.set("integrated_lufs", measurement.integrated_lufs.into());
    if let Some(peak) = measurement.true_peak {
        value.set("true_peak", peak.into());
    }
    value
}

fn measurement_from_json(value: Option<&Json>) -> Result<Option<Measurement>, StoreError> {
    let Some(value) = value else {
        return Err(StoreError::ConclusionsInvalid(
            "missing loudness measurement",
        ));
    };
    if *value == Json::Null {
        return Ok(None);
    }
    let loudness = value
        .field_f64("integrated_lufs")
        .ok_or(StoreError::ConclusionsInvalid("invalid loudness"))?;
    let peak = value.field_f64("true_peak");
    if value.get("true_peak").is_some() && peak.is_none() {
        return Err(StoreError::ConclusionsInvalid("invalid true peak"));
    }
    if !MEASURED_LUFS_RANGE.contains(&loudness)
        || peak.is_some_and(|peak| !peak.is_finite() || peak < 0.0 || peak > f32::MAX as f64)
    {
        return Err(StoreError::ConclusionsInvalid(
            "out-of-range loudness measurement",
        ));
    }
    Ok(Some(Measurement {
        integrated_lufs: loudness,
        true_peak: peak,
    }))
}

/// Parses the independent store, refusing an incompatible version.
pub fn from_json(value: &Json) -> Result<Conclusions, StoreError> {
    let found = value.field_u32("format_version").unwrap_or(0);
    if found != FORMAT_VERSION {
        return Err(StoreError::ConclusionsVersion {
            found,
            expected: FORMAT_VERSION,
        });
    }
    for table in ["file", "analysis", "loudness_track", "loudness_programme"] {
        if value.get(table).is_some_and(|rows| rows.as_arr().is_none()) {
            return Err(StoreError::ConclusionsInvalid(
                "conclusion table must be an array",
            ));
        }
    }
    let mut result = Conclusions::default();
    for row in value.get("file").and_then(Json::as_arr).unwrap_or(&[]) {
        let path = row
            .field_str("path")
            .filter(|path| store::valid_file_path(path))
            .ok_or(StoreError::ConclusionsInvalid(
                "missing or invalid conclusion path",
            ))?;
        let size = row
            .field_u64("size")
            .ok_or(StoreError::ConclusionsInvalid("conclusion without size"))?;
        let mtime = row
            .field_u64("mtime")
            .ok_or(StoreError::ConclusionsInvalid("conclusion without mtime"))?;
        let integrity = store::integrity_from_json(row.get("integrity"))
            .map_err(|_| StoreError::ConclusionsInvalid("unreadable integrity verdict"))?;
        let fingerprint = store::fingerprint_from_json(row.get("fingerprint"));
        if integrity.is_none()
            && row
                .get("integrity")
                .is_some_and(|value| *value != Json::Null)
        {
            return Err(StoreError::ConclusionsInvalid(
                "unreadable integrity verdict",
            ));
        }
        if row
            .get("fingerprint")
            .is_some_and(|value| *value != Json::Null)
            && fingerprint.is_none()
        {
            return Err(StoreError::ConclusionsInvalid("unreadable fingerprint"));
        }
        let record = FileConclusion {
            size,
            mtime,
            mtime_subseconds: modification_fraction(row)?,
            integrity,
            fingerprint,
        };
        if result.files.insert(path, record).is_some() {
            return Err(StoreError::ConclusionsInvalid("duplicate conclusion path"));
        }
    }
    for row in value.get("analysis").and_then(Json::as_arr).unwrap_or(&[]) {
        result.analyses.push(store::analysis_from_json(row)?);
    }
    if value.field_u32("loudness_method_version") == Some(LOUDNESS_METHOD_VERSION)
        && value.get("pcm_admission_revision").and_then(Json::as_str)
            == Some(crate::PCM_ADMISSION_REVISION)
        && value
            .get("loudness_decoder_revision")
            .and_then(Json::as_str)
            == Some(crate::PCM_DECODER_PROVENANCE)
    {
        for row in value
            .get("loudness_track")
            .and_then(Json::as_arr)
            .unwrap_or(&[])
        {
            let path = row
                .field_str("path")
                .filter(|path| store::valid_file_path(path))
                .ok_or(StoreError::ConclusionsInvalid(
                    "missing or invalid loudness track path",
                ))?
                .to_owned();
            let cached = CachedTrack {
                size: row.field_u64("size").ok_or(StoreError::ConclusionsInvalid(
                    "loudness track without size",
                ))?,
                mtime: row
                    .field_u64("mtime")
                    .ok_or(StoreError::ConclusionsInvalid(
                        "loudness track without mtime",
                    ))?,
                mtime_subseconds: modification_fraction(row)?,
                file_revision: revision_from_json(row)?,
                measurement: measurement_from_json(row.get("measurement"))?,
            };
            if result.loudness_tracks.insert(path, cached).is_some() {
                return Err(StoreError::ConclusionsInvalid("duplicate loudness track"));
            }
        }
        for row in value
            .get("loudness_programme")
            .and_then(Json::as_arr)
            .unwrap_or(&[])
        {
            let files =
                row.get("file")
                    .and_then(Json::as_arr)
                    .ok_or(StoreError::ConclusionsInvalid("programme without files"))?
                    .iter()
                    .map(|file| {
                        Ok(ProgrammeFile {
                            dsd_pcm_rate: match file.get("dsd_pcm_rate") {
                                None => 88200,
                                Some(value) => value
                                    .as_u64()
                                    .and_then(|v| u32::try_from(v).ok())
                                    .filter(|v| matches!(v, 88200 | 176400 | 352800))
                                    .ok_or(StoreError::ConclusionsInvalid(
                                        "invalid cached DSD PCM clock",
                                    ))?,
                            },
                            assume_alac_layout: match file.get("assume_alac_layout") {
                                None => false,
                                Some(Json::Bool(v)) => *v,
                                _ => {
                                    return Err(StoreError::ConclusionsInvalid(
                                        "invalid ALAC layout policy",
                                    ));
                                }
                            },
                            selection: file
                                .get("sacd")
                                .map(crate::sacd::Selection::parse)
                                .transpose()
                                .map_err(|_| {
                                    StoreError::ConclusionsInvalid("invalid SACD selection")
                                })?,
                            path: file
                                .field_str("path")
                                .filter(|path| store::valid_file_path(path))
                                .ok_or(StoreError::ConclusionsInvalid(
                                    "missing or invalid programme file path",
                                ))?
                                .to_owned(),
                            size: file
                                .field_u64("size")
                                .ok_or(StoreError::ConclusionsInvalid(
                                    "programme file without size",
                                ))?,
                            mtime: file.field_u64("mtime").ok_or(
                                StoreError::ConclusionsInvalid("programme file without mtime"),
                            )?,
                            mtime_subseconds: modification_fraction(file)?,
                            file_revision: revision_from_json(file)?,
                        })
                    })
                    .collect::<Result<Vec<_>, StoreError>>()?;
            if files.is_empty() {
                return Err(StoreError::ConclusionsInvalid("empty loudness programme"));
            }
            result.loudness_programmes.push(CachedProgramme {
                listening_stereo: match row.get("listening_stereo") {
                    None => false,
                    Some(Json::Bool(value)) => *value,
                    Some(_) => {
                        return Err(StoreError::ConclusionsInvalid(
                            "invalid programme listening scope",
                        ));
                    }
                },
                files,
                measurement: measurement_from_json(row.get("measurement"))?,
            });
        }
    }
    Ok(result)
}

fn revision_from_json(row: &Json) -> Result<String, StoreError> {
    row.field_str("file_revision")
        .filter(|value| !value.is_empty() && value.len() <= 256 && !value.contains('\0'))
        .ok_or(StoreError::ConclusionsInvalid("invalid file revision"))
}

fn modification_fraction(row: &Json) -> Result<Option<u32>, StoreError> {
    row.get("mtime_subseconds")
        .map(|value| {
            value
                .as_u32()
                .filter(|fraction| *fraction < 1_000_000_000)
                .ok_or(StoreError::ConclusionsInvalid(
                    "invalid file modification fraction",
                ))
        })
        .transpose()
}

/// Atomically saves the independent store.
pub fn save(conclusions: &Conclusions, path: &Path) -> Result<(), StoreError> {
    crate::atomic_file::write(path, to_json(conclusions).to_string_compact().as_bytes())?;
    Ok(())
}

/// Persists an analysis-only change without replacing the graph or other evidence.
/// When the independent store is absent, carry forward the loaded legacy conclusions.
/// The caller holds the data-directory writer lock.
pub fn save_analyses(catalog: &Catalog, path: &Path) -> Result<(), StoreError> {
    if let Some(output) = stage_analyses(catalog, path)? {
        output.publish().map_err(std::io::Error::other)?;
    }
    Ok(())
}

/// Prepare an analysis-only replacement before publishing any companion output.
/// The caller holds the data-directory writer lock. An unchanged store needs no write.
pub fn stage_analyses(
    catalog: &Catalog,
    path: &Path,
) -> Result<Option<crate::copy::TemporaryOutput>, StoreError> {
    let updated = match load(path)? {
        Some(held) if held.analyses == catalog.analyses => return Ok(None),
        Some(mut held) => {
            held.analyses.clone_from(&catalog.analyses);
            held
        }
        None => Conclusions::from_catalog(catalog),
    };
    let document = to_json(&updated).to_string_compact();
    Ok(Some(crate::atomic_file::stage(path, document.as_bytes())?))
}

/// Publish integrity outcomes only for attempted files. A failed check clears
/// an applicable verdict while retaining fingerprints and unrelated evidence.
/// The caller holds the data-directory writer lock.
pub fn save_integrity(
    catalog: &Catalog,
    attempted: impl IntoIterator<Item = Id>,
    path: &Path,
) -> Result<(), StoreError> {
    let Some(mut held) = load(path)? else {
        return save(&Conclusions::from_catalog(catalog), path);
    };
    let mut changed = false;
    for id in attempted {
        let file = catalog
            .file(id)
            .ok_or(StoreError::Invalid("missing checked file"))?;
        let fraction = catalog.file_mtime_subseconds.get(&file.path).copied();
        let previous_verdict = held
            .files
            .get(&file.path)
            .is_some_and(|record| record.integrity.is_some() && record.applies_to(file, fraction));
        if file.integrity.is_some() || previous_verdict {
            held.update_file(catalog, file, file.fingerprint.as_ref());
            changed = true;
        }
    }
    if changed {
        save(&held, path)?;
    }
    Ok(())
}

/// Publish only the files for which a new fingerprint was established.
/// The caller holds the data-directory writer lock.
pub fn save_fingerprints(
    catalog: &Catalog,
    measured: &[(Id, Fingerprint)],
    path: &Path,
) -> Result<(), StoreError> {
    let mut held = load(path)?.unwrap_or_else(|| Conclusions::from_catalog(catalog));
    for (id, fingerprint) in measured {
        let file = catalog
            .file(*id)
            .ok_or(StoreError::Invalid("missing fingerprinted file"))?;
        held.update_file(catalog, file, Some(fingerprint));
    }
    save(&held, path)
}

/// Loads the independent store, or returns `None` when it does not exist.
pub fn load(path: &Path) -> Result<Option<Conclusions>, StoreError> {
    let content = match crate::store::read_text(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let value = json::parse(&content).map_err(StoreError::ConclusionsParse)?;
    from_json(&value).map(Some)
}

#[cfg(test)]
#[path = "conclusions_tests.rs"]
mod tests;
