//! FlacCompagnon analyses produced in-process or imported from a saved report.
//!
//! Aède describes what a file *contains* by reading its structure; it does not
//! decode. A decoder answers questions no structural read can: is this FLAC a
//! re-encoded MP3, was it upsampled, where does its spectrum stop, how loud is
//! it really, and — the decisive one — does the audio still match the MD5 the
//! encoder wrote in STREAMINFO.
//!
//! [FlacCompagnon](https://craft-and-code.github.io/FlacCompagnon/) does that
//! pass through `aede analyze`; its saved reports can also be imported later.
//!
//! **Acoustic values are never merged into Aède's own.** They sit beside them,
//! attributed to their source, because a verdict carries the method that
//! produced it: overwriting `effective_bit_depth` — read from the wasted-bits
//! counts of the frames — with a figure obtained by decoding would leave the
//! catalog unable to say where the number came from, and unable to notice that
//! the two disagree. Noticing is the point.

pub mod archive;
mod coverage;
pub mod export;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use crate::json::Json;
use crate::model::{AudioFile, Catalog};
use md5::{Digest, Md5};

/// The report format this reader understands.
pub const FLACCOMPAGNON_FORMAT: &str = "flaccompagnon-report";

/// Exact per-entry measurement date retained when Aède rewrites reused results.
pub const RESULT_DATE_FIELD: &str = "aede_result_at_ns";

/// One file, as FlacCompagnon measured it.
///
/// Every measurement is optional: a report may predate a field, omit one, or
/// come from a tool that does not compute it. Nothing here is required for the
/// catalog to work — this is entirely additional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileAnalysis {
    /// Absolute path of the file this describes.
    ///
    /// The primary key is the **path**, not an identifier into the catalog. Two
    /// reasons, and the second is the important one. Identifiers are positions
    /// that a scan renumbers, so an identifier would have to be remapped after
    /// every scan. And an analysis may perfectly well describe a file the
    /// catalog does not hold *yet*: someone can run the analysis first and
    /// build their library afterwards. Keying on the path lets such a record
    /// wait, and attach itself the day the file is scanned. A whole-file MD5
    /// can identify a renamed copy when the old path no longer exists.
    pub path: String,
    /// Tool that produced the measurements, `flaccompagnon` for now.
    pub source: String,
    /// Version of the report format, kept so an old import stays readable.
    pub source_version: u32,
    /// When it was imported, in seconds since the Unix epoch.
    pub imported_at: u64,
    /// Original report modification time, or in-process measurement completion, in
    /// nanoseconds since the Unix epoch. Zero means an older stored result
    /// whose date is unknown. Distinct from the audio file's own mtime.
    pub result_at_ns: u64,
    /// Size the analysed file had, in bytes.
    ///
    /// With [`FileAnalysis::modified_unix`], this makes an exact-path or legacy
    /// name-and-size match expire when the file changes. A moved file with a
    /// matching whole-file MD5 can keep its analysis after a timestamp change.
    pub size_bytes: u64,
    /// Modification date the analysed file had.
    pub modified_unix: u64,
    /// MD5 of the entire file, including tags and artwork, when supplied.
    /// Used to identify a moved file without trusting its name or timestamp.
    pub file_md5: Option<String>,
    /// Complete file entry from the source report, including measurements that
    /// Aède does not interpret yet. It keeps the source path when a matching
    /// file is later moved; [`FileAnalysis::path`] is the attached path.
    pub source_data: Option<Json>,

    /// Verdict on the MD5 stored in STREAMINFO: `Match`, `Mismatch`,
    /// `NoSignature`, `Present`, `Error`.
    ///
    /// A *state*, not a hash — the tool compares and reports, it does not
    /// publish the digest. `Match` is equivalent to a successful `flac -t`.
    pub md5_state: Option<String>,
    /// What went wrong, when the state is an error.
    pub md5_detail: Option<String>,

    /// Bit depth actually carried, as measured by decoding.
    pub real_bit_depth: Option<u16>,
    /// Proportion of samples that show requantisation.
    pub requant_rate: Option<f64>,
    /// Both channels hold the same signal.
    pub fake_stereo: Option<bool>,
    /// The extension does not match the container found inside.
    pub ext_mismatch: Option<bool>,

    /// The file was made from a lower-resolution source: `none`, `suspected`,
    /// `detected`.
    pub transcoding: Option<String>,
    /// A lossless file built from a lossy one.
    pub upscaling: Option<bool>,
    /// Sample rate raised above what the content justifies.
    pub upsampling: Option<bool>,
    /// One-word verdict, as the tool words it.
    pub summary: Option<String>,
    /// The same verdict in a sentence, worth showing as it stands.
    pub detail: Option<String>,

    /// Frequency where the spectrum stops, in hertz. A cutoff well below half
    /// the sample rate is the signature of a lossy ancestry.
    pub cutoff_hz: Option<f64>,
    /// That frequency as a fraction of the Nyquist limit.
    pub cutoff_ratio: Option<f64>,

    /// Dynamic range in decibels: the lower, the more compressed the master.
    pub dr_db: Option<f64>,
    /// Highest sample value, in dBFS.
    pub peak_dbfs: Option<f64>,
    /// True peak, in dBTP — what a converter will actually have to produce.
    pub true_peak_dbtp: Option<f64>,
    /// FlacCompagnon's measured integrated track loudness, in LUFS.
    pub integrated_lufs: Option<f64>,
    /// Samples sitting at full scale.
    pub clipped_samples: Option<u64>,
    /// Runs of consecutive clipped samples.
    pub clip_events: Option<u64>,
    /// The tool's own conclusion on clipping.
    pub clipped: Option<bool>,

    /// What stopped the analysis of this file, when something did.
    pub error: Option<String>,
}

impl FileAnalysis {
    /// Whether an imported report is current enough to drive fresh decoded-audio decisions.
    /// Historical reports remain attached and readable when decoder provenance is old.
    pub fn decoder_is_current(&self) -> bool {
        let source = self.source_data.as_ref();
        let format = source
            .and_then(|source| source.get("format"))
            .and_then(Json::as_str);
        let codec = source
            .and_then(|source| source.get("codec"))
            .and_then(Json::as_str);
        if format.is_none() && codec.is_none() {
            // A legacy projection can describe a renamed container. Its suffix
            // cannot establish decoder identity; retain it without gain reuse.
            return false;
        }
        flaccompagnon_core::provenance::decoder_is_current(
            format.unwrap_or_default(),
            codec,
            // Unknown counts cannot prove the legacy ALAC mono/stereo exemption.
            source
                .and_then(|source| source.field_u64("channels"))
                .and_then(|value| usize::try_from(value).ok())
                .filter(|channels| *channels > 0)
                .unwrap_or(usize::MAX),
            source.and_then(|source| source.field_u32("declared_bits")),
            source
                .and_then(|source| source.get("decoder_provenance"))
                .and_then(Json::as_str),
        )
    }

    /// `true` when the analysis still describes the file as it is now.
    ///
    /// Uses the source report's unchanged size and whole-second modification
    /// date. Unlike the scanner's native cache identity, this contract has no
    /// subsecond precision and cannot distinguish all same-second edits.
    pub fn still_applies(&self, size: u64, mtime: u64) -> bool {
        self.size_bytes == size && self.modified_unix == mtime
    }

    fn current_at_path(&self, stamps: &BTreeMap<&str, (u64, u64)>) -> bool {
        stamps
            .get(self.path.as_str())
            .is_some_and(|&(size, mtime)| self.still_applies(size, mtime))
    }

    /// `true` when the decoded audio did not match the file's own MD5.
    pub fn md5_failed(&self) -> bool {
        self.md5_state.as_deref() == Some("Mismatch")
    }

    /// `true` when the file is suspected of being built from a lossy source.
    pub fn suspect_encoding(&self) -> bool {
        matches!(
            self.transcoding.as_deref(),
            Some("detected") | Some("suspected")
        ) || self.upscaling == Some(true)
            || self.upsampling == Some(true)
    }

    /// Last component of [`FileAnalysis::path`].
    ///
    /// With the size, this is what identifies a file that has moved since it
    /// was analysed — a name and a byte count together are very nearly unique
    /// in a music library.
    pub fn file_name(&self) -> &str {
        crate::text::file_name(&self.path)
    }
}

/// One retained analysis per selected file and source, with its applicability.
/// Current reports take precedence. Dates break ties within each group.
pub fn latest_file_analyses<'a>(
    records: &'a [FileAnalysis],
    files: &BTreeMap<&str, &'a AudioFile>,
) -> impl Iterator<Item = (&'a AudioFile, &'a FileAnalysis, bool)> {
    let mut latest = BTreeMap::new();
    for record in records {
        let Some(&file) = files.get(record.path.as_str()) else {
            continue;
        };
        let rank = (
            record.still_applies(file.size, file.mtime),
            record.result_at_ns,
            record.imported_at,
        );
        let held = latest
            .entry((record.path.as_str(), record.source.as_str()))
            .or_insert((rank, file, record));
        if rank >= held.0 {
            *held = (rank, file, record);
        }
    }
    latest
        .into_values()
        .map(|((current, _, _), file, record)| (file, record, current))
}

/// What a report file turned out to hold.
#[derive(Debug)]
pub struct Report {
    /// Folder the tool was pointed at.
    pub root: String,
    /// Version declared by the report.
    pub version: u32,
    /// One entry per analysed file.
    pub files: Vec<FileAnalysis>,
}

/// Waiting and stale **folders** listed by [`Attachment`]; the rest are
/// counted only.
///
/// Bounded on folders rather than on files because that is the unit a reader
/// acts on: one album of fourteen tracks is one decision, and fourteen rows
/// saying so push the next album off the screen.
const FOLDERS_SHOWN: usize = 10;

/// What became of a batch of records handed to [`merge_into`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Attachment {
    /// Records whose path the catalog already knew.
    pub matched: usize,
    /// Records attached to a file that has moved since it was analysed.
    pub moved: usize,
    /// Records about bytes that have changed since, and therefore dropped.
    pub stale: usize,
    /// Records kept although no file matches them yet.
    pub waiting: usize,
    /// Incoming records superseded by a more recent result for the same file
    /// and source. Re-reading an old report must not undo a newer analysis.
    pub older: usize,
    /// The first few waiting **folders**, each with how many wait in it, for a
    /// report that names rather than counts.
    ///
    /// Folders, not paths, and for the reason a reader would give: what one
    /// does with a waiting record is scan the folder it names, or decide that
    /// folder is gone. The file name inside it settles nothing, and listing
    /// every file of an album spends ten rows to say one thing. It also
    /// survives the column width — a path cut to fit is cut at the *tail*,
    /// where the file name is, leaving the head that identifies the folder
    /// exactly where it cannot be read.
    pub waiting_folders: BTreeMap<String, usize>,
    /// The first few **folders** holding a record dropped as stale, each with
    /// how many, for the same reason `waiting_folders` names rather than
    /// counts: "some files changed" answers how many, not which, and which is
    /// the one thing a reader needs to know where to point FlacCompagnon again.
    pub stale_folders: BTreeMap<String, usize>,
}

impl Attachment {
    /// Records that found their file, one way or the other.
    pub fn attached(&self) -> usize {
        self.matched + self.moved
    }
}

/// Counts one more record against the folder it sits in, capping how many
/// distinct folders are kept rather than how many records count against them
/// — a folder already listed keeps counting past the cap, only a new one is
/// refused room.
fn note_folder(folders: &mut BTreeMap<String, usize>, path: &str) {
    let folder = crate::text::folder(path);
    if let Some(count) = folders.get_mut(folder) {
        *count += 1;
    } else if folders.len() < FOLDERS_SHOWN {
        folders.insert(folder.to_string(), 1);
    }
}

/// Stores records in the catalog, attaching each to the file it describes.
///
/// A matching path, size and date take priority. A unique whole-file MD5 and
/// size can recover a moved file even after its old path is reused. Older
/// reports without a digest can match a unique name, size and date when their
/// old path is absent. Reports naming an unknown file can wait for a scan.
pub fn merge_into(catalog: &mut Catalog, records: Vec<FileAnalysis>, now: u64) -> Attachment {
    let (resolved, mut out) = resolve_records(catalog, records, now);
    for record in resolved {
        if !store_one(catalog, record) {
            out.older += 1;
        }
    }
    sort_analyses(catalog);
    out
}

/// Resolves report paths once for imports and explicit archival scope checks.
fn resolve_records(
    catalog: &Catalog,
    records: Vec<FileAnalysis>,
    now: u64,
) -> (Vec<FileAnalysis>, Attachment) {
    let mut out = Attachment::default();
    let mut resolved: Vec<FileAnalysis> = Vec::with_capacity(records.len());

    {
        let known: BTreeMap<&str, (u64, u64)> = catalog
            .files
            .iter()
            .map(|f| (f.path.as_str(), (f.size, f.mtime)))
            .collect();
        let by_name_size = name_size_index(catalog);
        let by_digest = file_md5_index(catalog, &records, &known);

        for mut record in records {
            if record.current_at_path(&known) {
                out.matched += 1;
            } else if let Some((path, mtime)) = digest_match(&by_digest, &record) {
                if path == record.path.as_str() {
                    out.matched += 1;
                } else {
                    out.moved += 1;
                }
                record.path = path.to_string();
                record.modified_unix = mtime;
            } else if known.contains_key(record.path.as_str()) {
                out.stale += 1;
                note_folder(&mut out.stale_folders, &record.path);
                continue;
            } else if record.file_md5.is_none()
                && let Some(&(path, mtime)) =
                    by_name_size.get(&(record.file_name(), record.size_bytes))
            {
                if !record.still_applies(record.size_bytes, mtime) {
                    out.stale += 1;
                    note_folder(&mut out.stale_folders, path);
                    continue;
                }
                record.path = path.to_string();
                out.moved += 1;
            } else {
                out.waiting += 1;
                note_folder(&mut out.waiting_folders, &record.path);
            }
            record.imported_at = now;
            resolved.push(record);
        }
    }

    (resolved, out)
}

/// Attaches the records that were still waiting for their file.
///
/// Called after a scan. A record waits because nothing matched it at import
/// time, and the usual reason is that its folder had not been scanned yet — but
/// also that the path it names is not the path the catalog settled on. Watched
/// folders are stored canonical, so a report written against a symbolic link,
/// or against `/var` where the system says `/private/var`, names the same file
/// by another route. A whole-file MD5 resolves the path when available; older
/// reports still use a unique name, size and modification date.
///
/// A digest can also recover a stale record whose old path is now occupied.
/// Returns how many were attached.
pub fn reconcile(catalog: &mut Catalog) -> usize {
    let mut moves: Vec<(usize, String, u64)> = Vec::new();
    let known: BTreeMap<&str, (u64, u64)> = catalog
        .files
        .iter()
        .map(|file| (file.path.as_str(), (file.size, file.mtime)))
        .collect();
    {
        let by_name_size = name_size_index(catalog);
        let by_digest = file_md5_index(catalog, &catalog.analyses, &known);
        let mut taken: BTreeMap<(&str, &str), u64> = BTreeMap::new();
        for record in catalog
            .analyses
            .iter()
            .filter(|record| record.current_at_path(&known))
        {
            let date = taken
                .entry((record.path.as_str(), record.source.as_str()))
                .or_insert(record.result_at_ns);
            *date = if *date == 0 || record.result_at_ns == 0 {
                0
            } else {
                (*date).max(record.result_at_ns)
            };
        }

        for (index, record) in catalog.analyses.iter().enumerate() {
            if record.current_at_path(&known) {
                continue;
            }
            let candidate = if record.file_md5.is_some() {
                digest_match(&by_digest, record)
            } else if !known.contains_key(record.path.as_str()) {
                by_name_size
                    .get(&(record.file_name(), record.size_bytes))
                    .filter(|(_, mtime)| record.still_applies(record.size_bytes, *mtime))
                    .copied()
            } else {
                None
            };
            let Some((path, mtime)) = candidate else {
                continue;
            };
            // Current evidence reserves this path unless both dates prove a
            // newer result. Stale records and other sources cannot reserve it.
            if taken
                .get(&(path, record.source.as_str()))
                .is_some_and(|&date| {
                    date == 0 || record.result_at_ns == 0 || record.result_at_ns <= date
                })
            {
                continue;
            }
            moves.push((index, path.to_string(), mtime));
        }
    }
    let attached = moves.len();
    let mut destinations = BTreeSet::new();
    for (index, path, mtime) in moves {
        let record = &mut catalog.analyses[index];
        destinations.insert((path.clone(), record.source.clone()));
        record.path = path;
        record.modified_unix = mtime;
    }
    if attached > 0 {
        // Resolve collisions at the destinations that gained results. Other
        // legacy rows can still carry independent measurements or history.
        let mut by_file: BTreeMap<(String, String), FileAnalysis> = BTreeMap::new();
        for record in std::mem::take(&mut catalog.analyses) {
            let key = (record.path.clone(), record.source.clone());
            if !destinations.contains(&key) {
                catalog.analyses.push(record);
                continue;
            }
            if by_file.get(&key).is_some_and(|held| {
                let preserve_current =
                    known
                        .get(record.path.as_str())
                        .is_some_and(|&(size, mtime)| {
                            held.still_applies(size, mtime) && !record.still_applies(size, mtime)
                        });
                preserve_current || is_older_result(&record, held)
            }) {
                continue;
            }
            by_file.insert(key, record);
        }
        catalog.analyses.extend(by_file.into_values());
        sort_analyses(catalog);
    }
    attached
}

/// Files indexed by name and size, with ambiguous keys excluded.
///
/// If two albums contain the same name and byte count, guessing the first
/// path would attach a measurement to the wrong music. The report can wait
/// until an exact path is available instead.
fn name_size_index(catalog: &Catalog) -> BTreeMap<(&str, u64), (&str, u64)> {
    let mut index: BTreeMap<(&str, u64), (&str, u64)> = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for file in &catalog.files {
        let key = (file.file_name(), file.size);
        if ambiguous.contains(&key) {
            continue;
        }
        if index
            .insert(key, (file.path.as_str(), file.mtime))
            .is_some()
        {
            index.remove(&key);
            ambiguous.insert(key);
        }
    }
    index
}

/// Find byte-identical files for reports whose old paths no longer match their stamps.
/// Duplicate hashes stay unresolved: identical copies still have distinct
/// album placements, and the report cannot say which one it described.
fn file_md5_index<'a>(
    catalog: &'a Catalog,
    records: &[FileAnalysis],
    known: &BTreeMap<&str, (u64, u64)>,
) -> BTreeMap<(u64, String), (&'a str, u64)> {
    let wanted_sizes: BTreeSet<_> = records
        .iter()
        .filter(|record| record.file_md5.is_some() && !record.current_at_path(known))
        .map(|record| record.size_bytes)
        .collect();
    let mut index = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for file in &catalog.files {
        if !wanted_sizes.contains(&file.size) {
            continue;
        }
        let fraction = catalog.file_mtime_subseconds.get(&file.path).copied();
        let Ok((digest, current)) = file_md5_snapshot(Path::new(&file.path), |opened, metadata| {
            if metadata.len() != file.size {
                return Err(std::io::Error::other(
                    "analysis hash source changed size since the scan",
                ));
            }
            let current = metadata
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .is_ok_and(|modified| {
                    modified.as_secs() == file.mtime
                        && fraction.is_none_or(|expected| modified.subsec_nanos() == expected)
                });
            Ok((hash_file(opened)?, current))
        }) else {
            continue;
        };
        let key = (file.size, digest);
        if ambiguous.contains(&key) {
            continue;
        }
        // Even a candidate with a stale catalogue timestamp can make another match ambiguous.
        let candidate = current.then_some((file.path.as_str(), file.mtime));
        if index.insert(key.clone(), candidate).is_some() {
            index.remove(&key);
            ambiguous.insert(key);
        }
    }
    index
        .into_iter()
        .filter_map(|(key, value)| value.map(|file| (key, file)))
        .collect()
}

fn digest_match<'a>(
    by_digest: &BTreeMap<(u64, String), (&'a str, u64)>,
    record: &FileAnalysis,
) -> Option<(&'a str, u64)> {
    let digest = record.file_md5.as_ref()?;
    by_digest
        .get(&(record.size_bytes, digest.to_ascii_lowercase()))
        .copied()
}

fn hash_file(file: &mut std::fs::File) -> std::io::Result<String> {
    let mut digest = Md5::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn file_md5_snapshot<T>(
    path: &Path,
    hash: impl FnOnce(&mut std::fs::File, &std::fs::Metadata) -> std::io::Result<T>,
) -> std::io::Result<T> {
    // Refuse static special paths before opening them, then bind the digest to
    // both the retained descriptor and the current pathname.
    let before = std::fs::metadata(path)?;
    if !before.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "analysis hash source must be a regular file",
        ));
    }
    let mut file = std::fs::File::open(path)?;
    let opened = file.metadata()?;
    let changed = || {
        std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "analysis hash source changed during reading",
        )
    };
    if !opened.is_file() || !crate::scan::same_file_snapshot(&before, &opened) {
        return Err(changed());
    }
    let digest = hash(&mut file, &opened)?;
    if !crate::scan::same_file_snapshot(&opened, &file.metadata()?)
        || !crate::scan::same_file_snapshot(&opened, &std::fs::metadata(path)?)
    {
        return Err(changed());
    }
    Ok(digest)
}

/// Stores the latest dated result for one path and source. Equal or unknown
/// dates retain the legacy import-order rule; records never accumulate.
fn store_one(catalog: &mut Catalog, record: FileAnalysis) -> bool {
    if catalog.analyses.iter().any(|held| {
        held.path == record.path && held.source == record.source && is_older_result(&record, held)
    }) {
        return false;
    }
    catalog
        .analyses
        .retain(|a| !(a.path == record.path && a.source == record.source));
    catalog.analyses.push(record);
    true
}

/// Whether an incoming result for the same path and source must keep the
/// held measurement of those bytes. Unknown dates retain the legacy order.
fn is_older_result(record: &FileAnalysis, held: &FileAnalysis) -> bool {
    record.result_at_ns != 0
        && held.still_applies(record.size_bytes, record.modified_unix)
        && held.result_at_ns > record.result_at_ns
}

fn sort_analyses(catalog: &mut Catalog) {
    catalog
        .analyses
        .sort_by(|a, b| (&a.path, &a.source).cmp(&(&b.path, &b.source)));
}

/// Anything that can stop a report from being read.
#[derive(Debug)]
pub enum ImportError {
    /// The file could not be opened or read.
    Io(std::io::Error),
    /// The text is not valid JSON.
    Json(String),
    /// A recognized report has an invalid envelope, file list or known measurement.
    Malformed(&'static str),
    /// Valid JSON, but not a report this reader knows.
    NotAReport {
        /// What the file claimed to be.
        found: String,
    },
    /// A report of a version written after this build.
    Version {
        /// Version the file declares.
        found: u32,
    },
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Io(e) => write!(f, "input/output error: {e}"),
            ImportError::Json(e) => write!(f, "not valid JSON: {e}"),
            ImportError::Malformed(detail) => write!(f, "malformed FlacCompagnon report: {detail}"),
            ImportError::NotAReport { found } => write!(
                f,
                "not a FlacCompagnon report (format is \"{found}\", expected \"{FLACCOMPAGNON_FORMAT}\")"
            ),
            ImportError::Version { found } => write!(
                f,
                "report version {found} was written by a later FlacCompagnon; upgrade Aède"
            ),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<std::io::Error> for ImportError {
    fn from(e: std::io::Error) -> Self {
        ImportError::Io(e)
    }
}

/// Highest report version this reader understands.
const SUPPORTED_VERSION: u32 = 1;
pub(crate) const UTF8_BOM: &str = "\u{feff}";

/// Reads a FlacCompagnon report.
///
/// Unknown fields are ignored rather than refused: the tool will grow new
/// measurements, and a report carrying one must still import the rest.
pub fn read_report(path: &Path) -> Result<Report, ImportError> {
    read_report_with_open(path, |path| std::fs::File::open(path))
}

fn read_report_with_open(
    path: &Path,
    open: impl FnOnce(&Path) -> std::io::Result<std::fs::File>,
) -> Result<Report, ImportError> {
    // Refuse static special files before opening, then bind content and date
    // to one descriptor even if another writer replaces the pathname.
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "analysis report must be a regular file",
        )
        .into());
    }
    let mut file = open(path)?;
    let (text, result_at_ns) = read_report_snapshot(&mut file)?;
    parse_report_at(&text, result_at_ns)
}

/// Read a regular report's raw text and fallback date from one open descriptor.
///
/// Growth, truncation or modification during reading is refused. Keeping the
/// text unparsed lets upstream readers retain unknown fields and exact numbers.
pub fn read_report_snapshot(file: &mut std::fs::File) -> Result<(String, u64), ImportError> {
    read_report_snapshot_with(file, |file, limit| {
        let mut text = String::new();
        file.take(limit).read_to_string(&mut text)?;
        Ok(text)
    })
}

fn read_report_snapshot_with(
    file: &mut std::fs::File,
    read: impl FnOnce(&mut std::fs::File, u64) -> std::io::Result<String>,
) -> Result<(String, u64), ImportError> {
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "analysis report must be a regular file",
        )
        .into());
    }
    if before.len() > flaccompagnon_core::report::MAX_JSON_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "analysis report exceeds the 64 MiB import limit",
        )
        .into());
    }
    let text = read(file, before.len() + 1)?;
    let after = file.metadata()?;
    if text.len() as u64 != before.len() || !crate::scan::same_file_snapshot(&before, &after) {
        return Err(std::io::Error::other("analysis report changed while reading; retry").into());
    }
    let result_at_ns = crate::clock::mtime_nanoseconds(&before);
    Ok((text, result_at_ns))
}

/// Parse a report already held in memory, including a newly produced analysis.
pub fn parse_report(text: &str) -> Result<Report, ImportError> {
    parse_report_at(text, 0)
}

/// Parse a report with its file date as fallback for entries without an exact date.
///
/// Rewriting cached measurements must not promote their date to the rewrite time.
/// A present [`RESULT_DATE_FIELD`] is a decimal `u64` string, including zero for
/// an explicitly undated result; ordinary upstream reports use the fallback.
pub fn parse_report_at(text: &str, report_date: u64) -> Result<Report, ImportError> {
    use serde_json::Value;

    let text = text.strip_prefix(UTF8_BOM).unwrap_or(text);
    // Validate keys before serde_json would overwrite earlier values. Keep
    // its integer/decimal distinction for report counts near the f64 boundary.
    crate::json::parse_unique_keys(text).map_err(|error| ImportError::Json(error.to_string()))?;
    let value: Value = serde_json::from_str(text).map_err(|e| ImportError::Json(e.to_string()))?;

    let format = value["format"].as_str().unwrap_or_default();
    if format != FLACCOMPAGNON_FORMAT {
        return Err(ImportError::NotAReport {
            found: format.to_owned(),
        });
    }
    let version = match value.get("version") {
        // Preserve the reader's legacy absent-version fallback.
        None => 0,
        Some(value) => report_count(value)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or(ImportError::Malformed(
                "version must be an unsigned 32-bit integer",
            ))?,
    };
    if version > SUPPORTED_VERSION {
        return Err(ImportError::Version { found: version });
    }

    let report = value
        .get("report")
        .filter(|report| report.is_object())
        .ok_or(ImportError::Malformed("report must be an object"))?;
    let root = report["root"].as_str().unwrap_or_default().to_owned();
    let entries = report
        .get("files")
        .and_then(Value::as_array)
        .ok_or(ImportError::Malformed("report.files must be an array"))?;

    // An entry without a path cannot be attached to anything, ever: it is
    // dropped here rather than stored as a record about no file in particular.
    let mut files = Vec::new();
    for item in entries {
        if !item.is_object() {
            return Err(ImportError::Malformed(
                "report.files entries must be objects",
            ));
        }
        let Some(value) = item.get("path").filter(|value| !value.is_null()) else {
            continue;
        };
        let path = value
            .as_str()
            .filter(|path| crate::store::valid_file_path(path))
            .ok_or(ImportError::Malformed("path must be a nonempty filename"))?;
        files.push(from_json(item, path, version, report_date)?);
    }

    Ok(Report {
        root,
        version,
        files,
    })
}

fn report_count(value: &serde_json::Value) -> Option<u64> {
    // Keep integer tokens exact. At the f64 precision boundary, an adjacent
    // decimal value can already have been rounded to this integer.
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|&number| number < (1u64 << 53) as f64)
            .and_then(|number| Json::Num(number).as_u64())
    })
}

/// Bytes read from a file to decide whether it is worth parsing.
const SNIFF_BYTES: usize = 512;

/// `true` when a file announces itself as a report, on a glance at its head.
///
/// A scan walks past every file in the library and must not parse each `.json`
/// it meets — a cover-art sidecar, a player's own database, anything. The
/// format marker sits in the first object of the file, so half a kilobyte
/// settles it without reading a report that may hold thousands of entries.
pub fn looks_like_a_report(path: &Path) -> bool {
    report_marker(path).unwrap_or(false)
}

fn report_marker(path: &Path) -> std::io::Result<bool> {
    let file = flaccompagnon_core::report::open_regular_file(path)?;
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    file.take(SNIFF_BYTES as u64).read_to_end(&mut head)?;
    Ok(report_format(&head).as_deref() == Some(FLACCOMPAGNON_FORMAT))
}

fn report_format(head: &[u8]) -> Option<String> {
    fn take_value<T: serde::de::DeserializeOwned>(input: &mut &[u8]) -> Option<T> {
        let bytes = *input;
        let mut values = serde_json::Deserializer::from_slice(bytes).into_iter::<T>();
        let value = values.next()?.ok()?;
        *input = &bytes[values.byte_offset()..];
        Some(value)
    }

    // The rest of a genuine report may be truncated or outside the sniff
    // window. Read only enough top-level fields to determine its format.
    let head = head.strip_prefix(UTF8_BOM.as_bytes()).unwrap_or(head);
    let mut input = head.trim_ascii_start().strip_prefix(b"{")?;
    loop {
        let key = take_value::<String>(&mut input)?;
        input = input.trim_ascii_start().strip_prefix(b":")?;
        if key == "format" {
            return take_value(&mut input);
        }
        take_value::<serde::de::IgnoredAny>(&mut input)?;
        input = input.trim_ascii_start().strip_prefix(b",")?;
    }
}

/// Maps one entry of a report onto [`FileAnalysis`].
fn from_json(
    item: &serde_json::Value,
    path: &str,
    version: u32,
    report_date: u64,
) -> Result<FileAnalysis, ImportError> {
    use serde_json::Value;

    let detections = &item["detections"];
    let clipping = &item["clipping"];
    if !clipping.is_null() && !clipping.is_object() {
        return Err(ImportError::Malformed("clipping must be an object or null"));
    }
    let clipping_count = |key| match &clipping[key] {
        Value::Null => Ok(None),
        value => report_count(value).map(Some).ok_or(ImportError::Malformed(
            "clipped_samples and clip_events must be unsigned 64-bit integers",
        )),
    };
    let clipped = match &clipping["clipped"] {
        Value::Null => None,
        Value::Bool(value) => Some(*value),
        _ => return Err(ImportError::Malformed("clipped must be a boolean or null")),
    };
    let md5 = &item["flac_md5"];
    let text = |item: &Value, key| item[key].as_str().map(str::to_owned);
    let file_md5 = match &item["file_md5"] {
        Value::Null => None,
        value => Some(
            value
                .as_str()
                .filter(|hash| {
                    hash.len() == 32 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .ok_or(ImportError::Malformed("file_md5 must be a hexadecimal MD5"))?
                .to_owned(),
        ),
    };
    let identity_count = |key| match &item[key] {
        Value::Null => Ok(0),
        value => report_count(value).ok_or(ImportError::Malformed(
            "size_bytes and modified_unix must be unsigned 64-bit integers",
        )),
    };

    let real_bit_depth = match &item["real_bit_depth"] {
        Value::Null => None,
        value => Some(
            report_count(value)
                .and_then(|value| u16::try_from(value).ok())
                .ok_or(ImportError::Malformed(
                    "real_bit_depth must fit an unsigned 16-bit integer",
                ))?,
        ),
    };
    let result_at_ns = match item.get(RESULT_DATE_FIELD) {
        None => report_date,
        Some(value) => value
            .as_str()
            .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or(ImportError::Malformed(
                "aede_result_at_ns must be a decimal u64 string",
            ))?,
    };
    let error = match &item["error"] {
        Value::Null => None,
        Value::String(error) => Some(error.clone()),
        _ => return Err(ImportError::Malformed("error must be a string or null")),
    };

    FileAnalysis {
        path: path.to_owned(),
        source: "flaccompagnon".to_string(),
        source_version: version,
        imported_at: 0,
        result_at_ns,
        size_bytes: identity_count("size_bytes")?,
        modified_unix: identity_count("modified_unix")?,
        file_md5,

        md5_state: text(md5, "state"),
        md5_detail: text(md5, "detail"),

        real_bit_depth,
        requant_rate: item["requant_rate"].as_f64(),
        fake_stereo: item["fake_stereo"].as_bool(),
        ext_mismatch: item["ext_mismatch"].as_bool(),

        transcoding: match &detections["transcoding"] {
            Value::Bool(true) => Some("detected".to_string()),
            Value::Bool(false) => Some("none".to_string()),
            Value::String(value) => Some(value.clone()),
            _ => None,
        },
        upscaling: detections["upscaling"].as_bool(),
        upsampling: detections["upsampling"].as_bool(),
        summary: text(detections, "summary"),
        detail: text(detections, "detail"),

        cutoff_hz: item["cutoff_hz"].as_f64(),
        cutoff_ratio: item["cutoff_ratio"].as_f64(),

        dr_db: item["dr_db"].as_f64(),
        peak_dbfs: clipping["peak_dbfs"].as_f64(),
        true_peak_dbtp: clipping["true_peak_dbtp"].as_f64(),
        integrated_lufs: item["integrated_lufs"].as_f64(),
        clipped_samples: clipping_count("clipped_samples")?,
        clip_events: clipping_count("clip_events")?,
        clipped,

        error,
        source_data: Some(crate::physical::value_json(item.clone())),
    }
    .with_coverage()
    .map_err(ImportError::Malformed)
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
mod tests;
