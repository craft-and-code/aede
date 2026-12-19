//! Playback loudness measurements over decoded PCM, independent of the output sink.
//!
//! Imported FlacCompagnon values are preferred for a track. Missing values are
//! measured over decoded PCM by `aede-dsp`. Album measurements combine gated
//! block energies for the whole programme, never track LUFS averages.

use std::error::Error;
use std::path::Path;

use aede_audio::loudness::{ProgrammeReader, measure_readers};
use aede_dsp::{PcmFormat, loudness::MEASURED_LUFS_RANGE};

use crate::analysis::FileAnalysis;

use super::decoder::FileDecoder;

pub use aede_dsp::loudness::Measurement;

/// Reuse an imported measurement for the exact original PCM programme.
/// Images and partial programmes cannot borrow a measurement of their container.
pub fn retained_album_measurement(
    catalog: &crate::model::Catalog,
    release: &crate::model::Release,
) -> Option<Measurement> {
    let paths = release
        .track_ids
        .iter()
        .map(|id| {
            let track = catalog.track(*id)?;
            if track.sacd.is_some() || track.image_member.is_some() {
                return None;
            }
            Some(catalog.file(track.file_id)?.path.as_str())
        })
        .collect::<Option<Vec<_>>>()?;
    super::album_report::preferred_paths(&catalog.analyses, &paths).flatten()
}

/// One version of a file's measured playback loudness.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedTrack {
    /// File size at measurement time.
    pub size: u64,
    /// File modification time at measurement time.
    pub mtime: u64,
    /// Nanosecond fraction captured by current measurements.
    /// Legacy caches without precision cannot match a freshly read identity.
    pub mtime_subseconds: Option<u32>,
    /// Supplemental file-change evidence supplied by the shared audio SDK.
    pub file_revision: String,
    /// `None` records silence or an unsupported channel layout.
    pub measurement: Option<Measurement>,
}

/// A file's identity within an ordered album programme.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProgrammeFile {
    /// Effective DSD listening clock; non-DSD sources retain the canonical 88.2-kHz policy.
    pub dsd_pcm_rate: u32,
    /// Explicit ALAC layout policy used by this measurement.
    pub assume_alac_layout: bool,
    /// Explicit native source; the path remains a physical file path.
    pub selection: Option<crate::sacd::Selection>,
    /// Audio file path retained as supplied by the playback selection.
    pub path: String,
    /// File size at measurement time.
    pub size: u64,
    /// File modification time at measurement time.
    pub mtime: u64,
    /// Nanosecond fraction, absent only in older serialized cache entries.
    pub mtime_subseconds: Option<u32>,
    /// Supplemental file-change evidence supplied by the shared audio SDK.
    pub file_revision: String,
}

impl ProgrammeFile {
    /// Cache key, distinct from the physical filesystem path.
    pub fn key(&self) -> String {
        let key = self
            .selection
            .map_or_else(|| self.path.clone(), |s| s.key(&self.path));
        let key = if self.dsd_pcm_rate != 88200 {
            format!("dsd-pcm-{}:{key}", self.dsd_pcm_rate)
        } else {
            key
        };
        if self.assume_alac_layout {
            format!("alac-apple:{key}")
        } else {
            key
        }
    }
}

impl CachedTrack {
    pub(crate) fn matches(&self, file: &ProgrammeFile) -> bool {
        self.size == file.size
            && self.mtime == file.mtime
            && self.mtime_subseconds == file.mtime_subseconds
            && self.file_revision == file.file_revision
    }
}

/// One programme loudness measurement, invalidated when any member changes.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedProgramme {
    /// True for listening stereo, distinct from original source-channel evidence.
    pub listening_stereo: bool,
    /// Ordered file identities in the programme.
    pub files: Vec<ProgrammeFile>,
    /// `None` records silence or an unsupported layout.
    pub measurement: Option<Measurement>,
}

/// Read a regular file's precise identity for playback measurements.
///
/// Unavailable and pre-epoch modification times are explicit errors. Imported
/// analyses retain their original whole-second evidence; no added precision is
/// inferred for those externally supplied measurements. Paths that cannot be
/// represented exactly as UTF-8 are refused before accessing the filesystem,
/// because a lossy persisted spelling could identify another audio file.
pub fn identity(path: &Path) -> Result<ProgrammeFile, std::io::Error> {
    identity_selected(path, None)
}

/// Identify a selected source without confusing it with its enclosing image.
pub fn identity_selected(
    path: &Path,
    selection: Option<crate::sacd::Selection>,
) -> Result<ProgrammeFile, std::io::Error> {
    identity_decoding(
        path,
        selection,
        aede_audio::decode::DecodeOptions::default(),
    )
}

/// Identify original bytes and the explicit decoding policy independently.
pub fn identity_decoding(
    path: &Path,
    selection: Option<crate::sacd::Selection>,
    options: aede_audio::decode::DecodeOptions,
) -> Result<ProgrammeFile, std::io::Error> {
    identity_with_rate(path, selection, options, Default::default())
}
/// Include the effective DSD profile; ordinary PCM keeps its existing measurement identity.
pub fn identity_with_rate(
    path: &Path,
    selection: Option<crate::sacd::Selection>,
    options: aede_audio::decode::DecodeOptions,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<ProgrammeFile, std::io::Error> {
    let stored_path = path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "playback loudness path must be valid UTF-8",
        )
    })?;
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "playback loudness source must be a regular file",
        ));
    }
    let modified = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "playback loudness source timestamp predates the epoch",
            )
        })?;
    // A global DSD preference changes neither PCM samples nor their evidence.
    let rate = if rate == aede_audio::dsd::ListeningRate::default()
        || selection.is_some()
        || native_dsd_source(path)?
    {
        rate
    } else {
        aede_audio::dsd::ListeningRate::default()
    };
    Ok(ProgrammeFile {
        dsd_pcm_rate: rate.hz(),
        assume_alac_layout: options.assume_alac_layout,
        selection,
        path: stored_path.to_owned(),
        size: metadata.len(),
        mtime: modified.as_secs(),
        mtime_subseconds: Some(modified.subsec_nanos()),
        file_revision: aede_audio::loudness::file_revision(&metadata),
    })
}

// Match the native decoder's source signatures, not the pathname suffix.
// Full structural admission still belongs to the decoder.
fn native_dsd_source(path: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut source = std::fs::File::open(path)?;
    if !source.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "playback loudness source must be a regular file",
        ));
    }
    let mut magic = [0; 4];
    match source.read_exact(&mut magic) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(error) => return Err(error),
    }
    if matches!(&magic, b"DSD " | b"FRM8") {
        return Ok(true);
    }
    aede_audio::dsd::sacd::has_signature(&mut source)
}

/// Reuse an attributed analysis while its recorded size/whole-second time match.
/// A missing true peak stays unknown so the output stage can choose its policy.
/// A finite imported sample peak floors the playback peak estimate: incomplete
/// interpolation tails must not justify gain above a known source sample.
/// The attributed report itself is never changed by this conservative bound.
pub fn from_flaccompagnon(analyses: &[FileAnalysis], file: &ProgrammeFile) -> Option<Measurement> {
    if file.selection.is_some() || file.assume_alac_layout || file.dsd_pcm_rate != 88200 {
        return None;
    }
    analyses.iter().rev().find_map(|analysis| {
        if !super::preventive::current_report(analysis, &file.path, file.size, file.mtime) {
            return None;
        }
        let loudness = analysis.integrated_lufs?;
        if !MEASURED_LUFS_RANGE.contains(&loudness) {
            return None;
        }
        let peak = super::preventive::report_peak(analysis);
        Some(Measurement {
            integrated_lufs: loudness,
            true_peak: peak,
        })
    })
}

struct Reader {
    decoder: FileDecoder,
    format: PcmFormat,
    samples: Vec<f64>,
}
impl Reader {
    fn open(path: &Path) -> Result<Option<Self>, String> {
        let decoder = FileDecoder::open(path).map_err(|error| error.to_string())?;
        if !matches!(decoder.channels(), 1 | 2) {
            return Ok(None);
        }
        let format = PcmFormat::new(decoder.sample_rate(), decoder.channels())
            .map_err(|error| error.to_string())?;
        let samples = vec![0.; 4096 * usize::from(decoder.channels())];
        Ok(Some(Self {
            decoder,
            format,
            samples,
        }))
    }
}
impl ProgrammeReader for Reader {
    fn format(&self) -> PcmFormat {
        self.format
    }
    fn next_pcm(
        &mut self,
        current: &dyn Fn() -> Result<(), String>,
    ) -> Result<Option<&[f64]>, String> {
        current()?;
        let frames = self
            .decoder
            .read_frames(&mut self.samples)
            .map_err(|error| error.to_string())?;
        Ok((frames != 0).then(|| &self.samples[..frames * usize::from(self.format.channels())]))
    }
}
/// Measure a track before output with the shared programme gate and verified core decoder.
pub fn measure_track(path: &Path) -> Result<Option<Measurement>, Box<dyn Error>> {
    measure_programme(&[path])
}
/// Measure the complete ordered album; format changes retain one integrated energy history.
pub fn measure_programme(paths: &[&Path]) -> Result<Option<Measurement>, Box<dyn Error>> {
    Ok(measure_readers(
        paths,
        |path| Reader::open(path),
        || Ok(()),
    )?)
}

#[cfg(test)]
#[path = "loudness_tests.rs"]
mod tests;
