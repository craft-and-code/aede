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
pub mod export;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use crate::json::{self, Json};
use crate::model::Catalog;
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
/// Three outcomes make the order of analysis and scanning irrelevant:
///
/// - the path is one the catalog holds — the usual case;
/// - the path is unknown, but one file has the same size and whole-file MD5;
///   older reports without a digest can use a unique name and size instead;
///   the record is refiled under its current location;
/// - nothing matches, and the record is kept as it is. The folder it names has
///   most likely not been scanned yet.
///
/// Exact-path and legacy name-and-size matches also require the old size and
/// modification date. A digest match proves the bytes agree, so a changed
/// timestamp alone is harmless. Duplicate digests remain unresolved.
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
        let wanted_sizes = records
            .iter()
            .filter(|record| !known.contains_key(record.path.as_str()))
            .filter(|record| record.file_md5.is_some())
            .map(|record| record.size_bytes)
            .collect();
        let by_digest = file_md5_index(catalog, &wanted_sizes);

        for mut record in records {
            match known.get(record.path.as_str()) {
                Some(&(size, mtime)) => {
                    if !record.still_applies(size, mtime) {
                        out.stale += 1;
                        note_folder(&mut out.stale_folders, &record.path);
                        continue;
                    }
                    out.matched += 1;
                }
                None => {
                    if let Some(digest) = &record.file_md5 {
                        if let Some(&(path, mtime)) =
                            by_digest.get(&(record.size_bytes, digest.clone()))
                        {
                            record.path = path.to_string();
                            record.modified_unix = mtime;
                            out.moved += 1;
                        } else {
                            out.waiting += 1;
                            note_folder(&mut out.waiting_folders, &record.path);
                        }
                    } else {
                        match by_name_size.get(&(record.file_name(), record.size_bytes)) {
                            Some(&(path, mtime)) => {
                                if !record.still_applies(record.size_bytes, mtime) {
                                    out.stale += 1;
                                    note_folder(&mut out.stale_folders, path);
                                    continue;
                                }
                                record.path = path.to_string();
                                out.moved += 1;
                            }
                            None => {
                                out.waiting += 1;
                                note_folder(&mut out.waiting_folders, &record.path);
                            }
                        }
                    }
                }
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
        let wanted_sizes = catalog
            .analyses
            .iter()
            .filter(|record| !known.contains_key(record.path.as_str()))
            .filter(|record| record.file_md5.is_some())
            .map(|record| record.size_bytes)
            .collect();
        let by_digest = file_md5_index(catalog, &wanted_sizes);
        let mut taken: BTreeMap<(&str, &str), u64> = BTreeMap::new();
        for record in catalog.analyses.iter().filter(|record| {
            known
                .get(record.path.as_str())
                .is_some_and(|&(size, mtime)| record.still_applies(size, mtime))
        }) {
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
            if known.contains_key(record.path.as_str()) {
                continue;
            }
            let candidate = if let Some(digest) = &record.file_md5 {
                by_digest.get(&(record.size_bytes, digest.clone())).copied()
            } else {
                by_name_size
                    .get(&(record.file_name(), record.size_bytes))
                    .filter(|(_, mtime)| record.still_applies(record.size_bytes, *mtime))
                    .copied()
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
    for (index, path, mtime) in moves {
        catalog.analyses[index].path = path;
        catalog.analyses[index].modified_unix = mtime;
    }
    if attached > 0 {
        // Refiling two records onto the same path is possible when a report
        // named the same file by two routes. Apply the import date rule here
        // too, retaining the existing order for equal or unknown dates.
        let mut by_file: BTreeMap<(String, String), FileAnalysis> = BTreeMap::new();
        for record in std::mem::take(&mut catalog.analyses) {
            let key = (record.path.clone(), record.source.clone());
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
        catalog.analyses = by_file.into_values().collect();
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

/// Find byte-identical files for reports whose old paths no longer exist.
/// Duplicate hashes stay unresolved: identical copies still have distinct
/// album placements, and the report cannot say which one it described.
fn file_md5_index<'a>(
    catalog: &'a Catalog,
    wanted_sizes: &BTreeSet<u64>,
) -> BTreeMap<(u64, String), (&'a str, u64)> {
    let mut index = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for file in &catalog.files {
        if !wanted_sizes.contains(&file.size) {
            continue;
        }
        let Ok(digest) = file_md5(Path::new(&file.path)) else {
            continue;
        };
        let key = (file.size, digest);
        if ambiguous.contains(&key) {
            continue;
        }
        if index
            .insert(key.clone(), (file.path.as_str(), file.mtime))
            .is_some()
        {
            index.remove(&key);
            ambiguous.insert(key);
        }
    }
    index
}

fn file_md5(path: &Path) -> std::io::Result<String> {
    // Refuse static special paths before opening them. Rechecking the
    // descriptor preserves this rule but does not close path-replacement races.
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "analysis hash source must be a regular file",
        ));
    }
    let mut file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "analysis hash source must be a regular file",
        ));
    }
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
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "analysis report must be a regular file",
        )
        .into());
    }
    let limit = before.len().checked_add(1).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "analysis report is too large",
        )
    })?;
    let mut text = String::new();
    (&mut *file).take(limit).read_to_string(&mut text)?;
    let after = file.metadata()?;
    if text.len() as u64 != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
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
    let value = json::parse(text).map_err(|e| ImportError::Json(e.to_string()))?;

    let format = value.field_str("format").unwrap_or_default();
    if format != FLACCOMPAGNON_FORMAT {
        return Err(ImportError::NotAReport { found: format });
    }
    let version = match value.get("version") {
        // Preserve the reader's legacy absent-version fallback.
        None => 0,
        Some(value) => value.as_u32().ok_or(ImportError::Malformed(
            "version must be an unsigned 32-bit integer",
        ))?,
    };
    if version > SUPPORTED_VERSION {
        return Err(ImportError::Version { found: version });
    }

    let report = value
        .get("report")
        .filter(|report| matches!(report, Json::Obj(_)))
        .ok_or(ImportError::Malformed("report must be an object"))?;
    let root = report.field_str("root").unwrap_or_default();
    let entries = report
        .get("files")
        .and_then(|f| f.as_arr())
        .ok_or(ImportError::Malformed("report.files must be an array"))?;

    // An entry without a path cannot be attached to anything, ever: it is
    // dropped here rather than stored as a record about no file in particular.
    let files = entries
        .iter()
        .filter(|item| item.field_str("path").is_some())
        .map(|item| from_json(item, version, report_date))
        .collect::<Result<_, _>>()?;

    Ok(Report {
        root,
        version,
        files,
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
    let mut file = flaccompagnon_core::report::open_regular_file(path)?;
    let mut head = [0u8; SNIFF_BYTES];
    let read = file.read(&mut head)?;
    // The peek may cut a multi-byte character; the marker is plain ASCII.
    Ok(String::from_utf8_lossy(&head[..read]).contains(FLACCOMPAGNON_FORMAT))
}

/// Maps one entry of a report onto [`FileAnalysis`].
fn from_json(item: &Json, version: u32, report_date: u64) -> Result<FileAnalysis, ImportError> {
    let detections = item.get("detections");
    let clipping = item.get("clipping");
    let md5 = item.get("flac_md5");

    let real_bit_depth = match item.get("real_bit_depth") {
        None | Some(Json::Null) => None,
        Some(value) => Some(
            value
                .as_u32()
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

    Ok(FileAnalysis {
        path: item.field_str("path").unwrap_or_default(),
        source: "flaccompagnon".to_string(),
        source_version: version,
        imported_at: 0,
        result_at_ns,
        size_bytes: item.field_u64("size_bytes").unwrap_or(0),
        modified_unix: item.field_u64("modified_unix").unwrap_or(0),
        file_md5: item.field_str("file_md5"),

        md5_state: md5.and_then(|m| m.field_str("state")),
        md5_detail: md5.and_then(|m| m.field_str("detail")),

        real_bit_depth,
        requant_rate: item.field_f64("requant_rate"),
        fake_stereo: item.field_optional_bool("fake_stereo"),
        ext_mismatch: item.field_optional_bool("ext_mismatch"),

        transcoding: detections
            .and_then(|d| d.get("transcoding"))
            .and_then(|value| match value {
                Json::Bool(true) => Some("detected".to_string()),
                Json::Bool(false) => Some("none".to_string()),
                Json::Str(value) => Some(value.clone()),
                _ => None,
            }),
        upscaling: detections.and_then(|d| d.field_optional_bool("upscaling")),
        upsampling: detections.and_then(|d| d.field_optional_bool("upsampling")),
        summary: detections.and_then(|d| d.field_str("summary")),
        detail: detections.and_then(|d| d.field_str("detail")),

        cutoff_hz: item.field_f64("cutoff_hz"),
        cutoff_ratio: item.field_f64("cutoff_ratio"),

        dr_db: item.field_f64("dr_db"),
        peak_dbfs: clipping.and_then(|c| c.field_f64("peak_dbfs")),
        true_peak_dbtp: clipping.and_then(|c| c.field_f64("true_peak_dbtp")),
        integrated_lufs: item.field_f64("integrated_lufs"),
        clipped_samples: clipping.and_then(|c| c.field_u64("clipped_samples")),
        clip_events: clipping.and_then(|c| c.field_u64("clip_events")),
        clipped: clipping.and_then(|c| c.field_optional_bool("clipped")),

        error: item.field_str("error"),
        source_data: Some(item.clone()),
    })
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
mod tests;
