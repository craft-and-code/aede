//! Directory traversal and parallel file reading.
//!
//! The scan is **incremental**: a file whose path, size and modification date
//! have not changed is not read again, its tags are taken from the previous
//! catalog. On a library of 50,000 titles, that is the difference between
//! several minutes and a few seconds.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crate::analysis;
use crate::clock::{mtime_seconds, now_seconds};
use crate::model::{self, Catalog, ScannedFile};
use crate::tags::{self, RawTags};

#[path = "scan_exclusions.rs"]
mod retained_exclusions;
pub use retained_exclusions::resolve_path_identity;

/// Image file names recognised as album cover art, in order of preference.
const COVER_NAMES: &[&str] = &["cover", "folder", "front", "albumart", "album", "artwork"];
const COVER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp"];

/// Knobs governing a traversal. [`Default`] gives the settings suited to a
/// personal library: automatic parallelism, no symlink following, hidden
/// entries left alone.
#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Read every accessible file again while retaining the previous catalog
    /// as evidence for inaccessible paths. This does not discard cached data
    /// merely because a watched drive or subfolder cannot be read.
    pub force_read: bool,
    /// Number of reader threads. 0 = automatic detection.
    pub threads: usize,
    /// Follow symbolic links (with loop detection).
    pub follow_symlinks: bool,
    /// Skip files and folders starting with a dot.
    pub skip_hidden: bool,
    /// Folders never to walk into, canonical, whatever a root says.
    ///
    /// A music folder is rarely only music: `Audiobooks`, `Podcasts`,
    /// `_incoming`, a `Samples` folder for a DAW. Without this the only way to
    /// keep them out of the catalog is to reorganise the disk to suit the
    /// program, which is the wrong way round.
    ///
    /// The caller supplies the effective rules, normally from the previous
    /// catalog. The scan records the same rules in the rebuilt catalog.
    pub excluded: Vec<PathBuf>,
    /// Subtrees explicitly known to be unmounted, even when an empty mountpoint remains.
    /// Only their intersection with the selected traversal is retained, including followed links.
    pub unavailable_roots: Vec<PathBuf>,
    /// Spellings the owner of the disk has said are one artist.
    ///
    /// The half of artist identity no identifier can settle, and the reason it
    /// travels here rather than in the catalog: it is **the user's**, it lives
    /// in `user.json`, and this crate does not read that file — the caller
    /// does, as it does for every other statement in it.
    ///
    /// It is applied when the graph is built, which is why a merge takes
    /// effect on the next `aede scan` and not before: the spelling a track is
    /// filed under is decided as the artist is interned, and there is no later
    /// moment at which one row can become another without rebuilding
    /// everything that points at it.
    pub same_artist: Vec<crate::model::identity::Chosen>,
    /// Names entered for untitled disc tracks. They shape the graph only; the scanned tags kept
    /// with each file stay exactly as read.
    pub disc_names: Vec<crate::disc_names::DiscName>,
    /// Films listed by chapter, see [`crate::film_chapters`].
    pub split_films: Vec<String>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions {
            force_read: false,
            threads: 0,
            follow_symlinks: false,
            skip_hidden: true,
            excluded: Vec::new(),
            unavailable_roots: Vec::new(),
            same_artist: Vec::new(),
            disc_names: Vec::new(),
            split_films: Vec::new(),
        }
    }
}

/// Summary of a scan.
#[derive(Debug, Default)]
pub struct ScanReport {
    /// Audio files spotted during traversal, after deduplication. Always the
    /// sum of `read` and `reused`, failures included.
    pub found: usize,
    /// Files selected for a fresh read, including unsuccessful attempts.
    pub read: usize,
    /// Files taken unchanged from the previous catalog.
    pub reused: usize,
    /// Files present in the old catalog and omitted from the rebuilt catalog.
    pub removed: usize,
    /// Previous files retained because their file or directory was inaccessible.
    /// These are separate from unchanged files counted in `reused`.
    pub preserved: usize,
    /// File paths newly entering the catalog, sorted by path.
    pub added_paths: Vec<String>,
    /// Existing file paths whose stamp, source metadata, lyrics or cover attachment changed.
    pub changed_paths: Vec<String>,
    /// Paths of previously catalogued files omitted from the rebuilt catalog.
    pub removed_paths: Vec<String>,
    /// Files or directories that could not be read, sorted by path.
    /// Inaccessible paths retain their previous entries. Invalid audio content
    /// excludes the file, with its parsing failure reported here. Non-UTF-8
    /// entries are skipped and reported with escaped native path spelling.
    pub failures: Vec<(String, String)>,
    /// Analysis reports found inside the folders and taken in.
    pub reports: usize,
    /// Imported analyses that were waiting for a file and found it this time.
    pub attached: usize,
    /// Imported analyses the catalog holds once the scan is done, the ones
    /// carried over from the previous catalog included.
    pub analyses: usize,
    /// Wall-clock time of the whole scan in milliseconds, traversal included.
    pub elapsed_ms: u128,
}

/// Progress event, for display.
#[derive(Debug, Clone, Copy)]
pub enum Progress {
    /// Directory traversal finished: number of audio files spotted.
    Discovered(usize),
    /// `n` files processed out of `total`.
    Read {
        /// Files pulled off the read queue so far, failures included.
        done: usize,
        /// Files needing a fresh read. On an incremental scan this stays well
        /// below the count announced by [`Progress::Discovered`], since reused
        /// files never enter the queue.
        total: usize,
    },
}

/// Scans the given folders and builds a catalog.
///
/// `previous` enables incremental reuse and retention of inaccessible paths.
/// To reread accessible files while keeping that evidence, set
/// [`ScanOptions::force_read`]. Passing `None` starts without any prior data.
///
/// Only ordinary files are opened as audio. Roots and directory entries are
/// traversed in native path order so followed directory aliases choose the
/// same spelling. Roots and exclusions must be nonempty UTF-8 paths without
/// NUL bytes. Unrepresentable directory entries are reported and skipped.
///
/// Fresh reads compare filesystem metadata before and after tag parsing. An
/// observed rewrite is reported as temporary unavailability rather than
/// cached or mistaken for permanent corruption. This is a filesystem snapshot
/// check, not a content hash or a transaction with concurrent file writers.
pub fn scan(
    roots: &[PathBuf],
    previous: Option<&Catalog>,
    options: &ScanOptions,
    mut on_progress: impl FnMut(Progress) + Send,
) -> std::io::Result<(Catalog, ScanReport)> {
    let started = Instant::now();
    let mut report = ScanReport::default();
    // The persistent path contract is UTF-8. Refuse an unrepresentable root
    // before a lossy spelling could become watched or collide with another.
    let mut roots_str = persistent_paths(roots)?;
    let excluded = persistent_paths(&options.excluded)?;
    roots_str.sort();
    roots_str.dedup();
    let mut traversal_roots: Vec<&PathBuf> = roots.iter().collect();
    traversal_roots.sort();
    traversal_roots.dedup();

    // --- 1. Traversal ------------------------------------------------------
    let mut walker = Walker::new(options, &traversal_roots);
    walker.mark_unavailable();
    for &root in &traversal_roots {
        walker.walk(root, true)?;
    }
    let Walker {
        mut audio_files,
        reports: mut reports_found,
        folder_covers,
        sidecars,
        cue_sheets,
        failures: traversal_failures,
        inaccessible,
        enumerated,
        mut exclusions,
        ..
    } = walker;
    reports_found.sort();
    audio_files.sort();
    audio_files.dedup();
    report.found = audio_files.len();
    on_progress(Progress::Discovered(audio_files.len()));

    // --- 2. What can be taken as is ----------------------------------------
    let mut cache: HashMap<&str, &model::AudioFile> = HashMap::new();
    if let Some(prev) = previous {
        for file in &prev.files {
            cache.insert(file.path.as_str(), file);
        }
    }

    let mut to_read: Vec<PathBuf> = Vec::new();
    let mut reused: Vec<ScannedFile> = Vec::new();
    // Per-file markers retain old metadata for unavailable sources until read.
    // Revision 11 names MP4 AC-3 codecs and reads their real speaker counts.
    // Revision 12 describes an MP4 with AC-3 by the sound track that plays.
    const METADATA_REVISION: u32 = 12;
    let mut metadata_revisions = previous
        .map(|c| c.file_metadata_revisions.clone())
        .unwrap_or_default();
    let mut fractions = BTreeMap::new();

    for path in &audio_files {
        let path_str = path.to_string_lossy().to_string();
        let Ok(meta) = file_metadata(path, options.follow_symlinks) else {
            to_read.push(path.clone());
            continue;
        };
        let size = meta.len();
        let mtime = mtime_seconds(&meta);
        let fraction = cache_modification_fraction(&meta);

        match (cache.get(path_str.as_str()), fraction) {
            (Some(old), Some(fraction))
                if !options.force_read
                    && (old.properties.container != "sacd" || old.sacd.is_some())
                    && metadata_revisions.get(&path_str).copied().unwrap_or(0)
                        >= required_metadata_revision(old)
                    && old.size == size
                    && old.mtime == mtime
                    && previous
                        .and_then(|catalog| catalog.file_mtime_subseconds.get(&path_str))
                        == Some(&fraction) =>
            {
                fractions.insert(path_str.clone(), fraction);
                let tags = RawTags {
                    data_image: old.data_image.clone(),
                    sacd: old.sacd.clone(),
                    fields: old.tags.clone(),
                    properties: old.properties.clone(),
                    has_embedded_art: old.has_embedded_art,
                };
                reused.push(ScannedFile {
                    path: path_str,
                    size,
                    mtime,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    // The file has not moved and has not changed, so what was
                    // concluded about it still holds — both of the expensive
                    // conclusions, the checksum verdict and the fingerprint.
                    integrity: old.integrity.clone(),
                    fingerprint: old.fingerprint.clone(),
                });
            }
            _ => to_read.push(path.clone()),
        }
    }
    report.reused = reused.len();
    report.read = to_read.len();

    // --- 3. Parallel reading ----------------------------------------------
    let thread_count = resolve_threads(options.threads).min(to_read.len().max(1));
    let queue = Mutex::new(to_read);
    let results: Mutex<Vec<(ScannedFile, Option<u32>)>> = Mutex::new(Vec::new());
    let failures: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let unavailable: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
    let done = AtomicUsize::new(0);
    let total = report.read;

    std::thread::scope(|scope| {
        for _ in 0..thread_count {
            scope.spawn(|| {
                loop {
                    let Some(path) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop() else {
                        break;
                    };
                    let path_str = path.to_string_lossy().to_string();
                    let outcome = read_fresh(&path, options.follow_symlinks, tags::read);
                    match outcome {
                        Ok((metadata, tags)) => {
                            let fraction = cache_modification_fraction(&metadata);
                            let metadata_only =
                                cache.get(path_str.as_str()).copied().filter(|old| {
                                    !options.force_read
                                        && required_metadata_revision(old) > 0
                                        && old.size == metadata.len()
                                        && old.mtime == mtime_seconds(&metadata)
                                        && fraction.is_some()
                                        && previous
                                            .and_then(|c| c.file_mtime_subseconds.get(&path_str))
                                            .copied()
                                            == fraction
                                });
                            let integrity = metadata_only.and_then(|old| old.integrity.clone());
                            let fingerprint = metadata_only
                                .filter(|old| {
                                    same_programme_durations(
                                        old,
                                        tags.properties.duration_ms,
                                        tags.data_image.as_ref(),
                                    )
                                })
                                .and_then(|old| old.fingerprint.clone());
                            let file = ScannedFile {
                                path: path_str,
                                size: metadata.len(),
                                mtime: mtime_seconds(&metadata),
                                tags,
                                folder_cover: None,
                                sidecar: None,
                                // Metadata-only upgrades retain unchanged-byte evidence;
                                // a changed programme cannot retain a prefix fingerprint.
                                integrity,
                                fingerprint,
                            };
                            results
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push((file, fraction));
                        }
                        Err(error) => {
                            // Traversal already saw this path. Even NotFound is
                            // inconclusive until a later listing omits it.
                            if matches!(&error, tags::TagError::Io(_)) {
                                unavailable
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(path_str.clone());
                            }
                            failures
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push((path_str, error.to_string()));
                        }
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }

        // The main thread only reports progress.
        let mut last = 0usize;
        while done.load(Ordering::Relaxed) < total {
            let current = done.load(Ordering::Relaxed);
            if current != last {
                last = current;
                on_progress(Progress::Read {
                    done: current,
                    total,
                });
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    });

    let mut scanned: Vec<ScannedFile> = results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .map(|(file, fraction)| {
            metadata_revisions.insert(file.path.clone(), METADATA_REVISION);
            if let Some(fraction) = fraction {
                fractions.insert(file.path.clone(), fraction);
            }
            file
        })
        .collect();
    report.failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    report.failures.extend(traversal_failures.iter().cloned());
    scanned.extend(reused);
    // A successful listing can establish absence below an unreadable ancestor.
    let walk_incomplete = |path: &Path| {
        path.ancestors()
            .take_while(|ancestor| !enumerated.contains(*ancestor))
            .any(|ancestor| inaccessible.contains(ancestor))
            && (!options.skip_hidden
                || traversal_roots.iter().any(|root| visible_below(path, root)))
    };
    crate::cue::attach(
        &mut scanned,
        &cue_sheets,
        &mut report.failures,
        &fractions,
        options.follow_symlinks,
        |file| {
            let old = cache.get(file.path.as_str()).copied()?;
            let fraction = fractions.get(&file.path)?;
            if old.size == file.size
                && old.mtime == file.mtime
                && previous?.file_mtime_subseconds.get(&file.path) == Some(fraction)
            {
                old.data_image.as_ref()
            } else {
                None
            }
        },
        |path| {
            walk_incomplete(path)
                && path
                    .to_str()
                    .is_some_and(|path| !exclusions.contains_file(path))
        },
    );
    crate::film_chapters::attach(&mut scanned, &options.split_films, &mut report.failures);
    // An unsuccessful walk cannot establish absence. Preserve only entries
    // below the failed paths, never excluded folders or intentionally removed
    // roots. An I/O failure while opening an audio file has the same meaning.
    let unavailable = unavailable.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(previous) = previous {
        let present: HashSet<&str> = scanned.iter().map(|file| file.path.as_str()).collect();
        let retained: Vec<&model::AudioFile> = previous
            .files
            .iter()
            .filter(|file| {
                !present.contains(file.path.as_str())
                    && (walk_incomplete(Path::new(&file.path)) || unavailable.contains(&file.path))
                    && !exclusions.contains_file(&file.path)
            })
            .collect();
        for file in retained {
            if let Some(fraction) = previous.file_mtime_subseconds.get(&file.path) {
                fractions.insert(file.path.clone(), *fraction);
            }
            scanned.push(cached_file(file));
            report.preserved += 1;
        }
    }
    let previous_covers = if inaccessible.is_empty() {
        Vec::new()
    } else {
        previous.map(cover_assignments).unwrap_or_default()
    };
    // Audio, cover images and lyrics can each become unavailable independently.
    for file in &mut scanned {
        let path = Path::new(&file.path);
        let old = cache.get(file.path.as_str());
        file.folder_cover = cover_for(&folder_covers, path).or_else(|| {
            let old = old?;
            cover_paths(&previous_covers, old.id)
                .find(|&cover| {
                    let cover_path = Path::new(cover);
                    // A release can span several folders. A cached track from one
                    // disc cannot carry a deleted cover from a readable sibling.
                    cover_folder(path) == cover_path.parent()
                        && walk_incomplete(cover_path)
                        && !exclusions.contains_file(cover)
                })
                .map(str::to_owned)
        });
        let expected = crate::lyrics::sidecar_of(path);
        file.sidecar = sidecars
            .get(&expected)
            .and_then(|path| path.to_str())
            .map(str::to_owned)
            .or_else(|| {
                let old = old?.lyrics_path.as_deref()?;
                let path = Path::new(old);
                (crate::lyrics::is_sidecar(old)
                    && path.with_extension(crate::lyrics::EXTENSION) == expected
                    && walk_incomplete(path)
                    && !exclusions.contains_file(old))
                .then(|| old.to_owned())
            });
    }
    on_progress(Progress::Read { done: total, total });

    // --- 4. Building the graph ---------------------------------------------
    let mut catalog = model::build_named(
        scanned,
        roots_str,
        now_seconds(),
        &options.same_artist,
        &options.disc_names,
    );
    catalog.excluded = excluded;
    if let Some(previous) = previous {
        catalog.legacy_symbolic_releases =
            Some(crate::user::retained_symbolic_release_refs(previous));
    }
    catalog.file_mtime_subseconds = fractions;
    catalog.file_metadata_revisions = catalog
        .files
        .iter()
        .filter_map(|f| {
            metadata_revisions
                .get(&f.path)
                .map(|r| (f.path.clone(), *r))
        })
        .collect();
    let previous_paths: HashSet<&str> = previous
        .into_iter()
        .flat_map(|c| c.files.iter().map(|f| f.path.as_str()))
        .collect();
    for file in &catalog.files {
        let added = previous
            .and_then(|c| c.file_added_at.get(&file.path))
            .copied()
            .or_else(|| {
                (catalog.scanned_at > 0 && !previous_paths.contains(file.path.as_str()))
                    .then_some(catalog.scanned_at)
            });
        if let Some(added) = added {
            catalog.file_added_at.insert(file.path.clone(), added);
        }
    }
    let current_paths: HashSet<&str> = catalog
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    catalog
        .file_mtime_subseconds
        .retain(|path, _| current_paths.contains(path.as_str()));
    record_changes(&catalog, previous, &mut report);

    // Analyses are keyed by path, so they simply travel: nothing to remap, and
    // nothing to lose. They are the one thing in a catalog that reading the
    // files again cannot recompute.
    if let Some(previous) = previous {
        catalog.analyses = previous.analyses.clone();
    }
    // Reports lying in the library are taken in, so that analysing a folder and
    // then scanning it works as well as the other way round.
    report.reports = import_reports(&reports_found, &mut catalog, &mut report.failures);
    report.failures.sort();
    report.failures.dedup();
    // And whatever was waiting is given another chance now that the files are
    // known — including records naming the same file by another route, which
    // is what a report written against a symbolic link looks like.
    report.attached = analysis::reconcile(&mut catalog);
    report.analyses = catalog.analyses.len();

    report.elapsed_ms = started.elapsed().as_millis();
    Ok((catalog, report))
}

// An explicitly watched root can itself be under a hidden folder.
fn visible_below(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|relative| {
        !relative.components().any(|part| {
            matches!(part, Component::Normal(name) if name.as_encoded_bytes().starts_with(b"."))
        })
    })
}

fn persistent_paths(paths: &[PathBuf]) -> std::io::Result<Vec<String>> {
    paths
        .iter()
        .map(|path| {
            let spelling = path.to_str().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("{path:?}: path is not valid UTF-8"),
                )
            })?;
            if !crate::store::valid_file_path(spelling) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("{path:?}: path is empty or contains a NUL byte"),
                ));
            }
            Ok(spelling.to_owned())
        })
        .collect()
}

// Reader-specific thresholds avoid invalidating unrelated current metadata.
fn required_metadata_revision(file: &model::AudioFile) -> u32 {
    std::iter::once(&file.properties)
        .chain(
            file.data_image
                .iter()
                .flat_map(|image| image.entries.iter().map(|entry| &entry.tags.properties)),
        )
        .map(
            |properties| match (properties.container.as_str(), properties.codec.as_str()) {
                ("mp4", "ac3" | "eac3") => 12,
                ("mp4", "ac-3" | "ec-3") => 11,
                ("aiff", "twos") => 10,
                ("wav", "pcm")
                    if properties.channels.is_none()
                        && properties.sample_rate.is_none()
                        && properties.bit_depth.is_none() =>
                {
                    4
                }
                ("matroska", _) => 9,
                ("mp4", "aac") => 7,
                ("mp4", _) => 5,
                ("mp3", _) => 6,
                (_, "vorbis") => 1,
                _ => 0,
            },
        )
        .max()
        .unwrap_or(0)
}

/// Whether cached programme identity/duration facts still match after a metadata refresh.
///
/// Callers separately establish physical byte identity before reusing a fingerprint.
/// Image members also compare their ordered paths and encoded sizes.
pub fn same_programme_durations(
    old: &model::AudioFile,
    duration_ms: Option<u64>,
    image: Option<&crate::data_image::Metadata>,
) -> bool {
    if old.properties.duration_ms != duration_ms {
        return false;
    }
    // A physical image has no programme duration of its own. Each selected
    // member must retain its identity and duration before keeping a fingerprint.
    match (old.data_image.as_ref(), image) {
        (None, None) => true,
        (Some(old), Some(new)) => {
            old.entries.len() == new.entries.len()
                && old.entries.iter().zip(&new.entries).all(|(old, new)| {
                    old.path == new.path
                        && old.size == new.size
                        && old.tags.properties.duration_ms == new.tags.properties.duration_ms
                })
        }
        _ => false,
    }
}

// Zero in the unsigned second field also represents unavailable/pre-epoch
// times. Omitting their precision prevents that fallback from becoming cache
// evidence that two otherwise unrelated file versions are identical.
pub(crate) fn cache_modification_fraction(metadata: &std::fs::Metadata) -> Option<u32> {
    metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|modified| modified.subsec_nanos())
}

fn read_fresh(
    path: &Path,
    follow_symlinks: bool,
    read_tags: impl FnOnce(&Path) -> Result<RawTags, tags::TagError>,
) -> Result<(std::fs::Metadata, RawTags), tags::TagError> {
    let before = file_metadata(path, follow_symlinks)?;
    let tags = read_tags(path);
    let changed = || {
        std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "file changed while its tags were read; scan again once it is stable",
        )
    };
    let after = file_metadata(path, follow_symlinks).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            changed()
        } else {
            error
        }
    })?;
    if !same_file_snapshot(&before, &after) {
        return Err(changed().into());
    }
    tags.map(|tags| (after, tags))
}

fn file_metadata(path: &Path, follow_symlinks: bool) -> std::io::Result<std::fs::Metadata> {
    let metadata = if follow_symlinks {
        std::fs::metadata(path)?
    } else {
        std::fs::symlink_metadata(path)?
    };
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "audio path is no longer an ordinary file",
        ));
    }
    Ok(metadata)
}

/// Compare size, timestamps and, on Unix, inode identity and status-change time.
pub fn same_file_snapshot(before: &std::fs::Metadata, after: &std::fs::Metadata) -> bool {
    if before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || before.created().ok() != after.created().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev()
            || before.ino() != after.ino()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return false;
        }
    }
    true
}

/// Rebuilds a cached file without inspecting an inaccessible directory.
fn cached_file(file: &model::AudioFile) -> ScannedFile {
    ScannedFile {
        path: file.path.clone(),
        size: file.size,
        mtime: file.mtime,
        tags: RawTags {
            data_image: file.data_image.clone(),
            sacd: file.sacd.clone(),
            fields: file.tags.clone(),
            properties: file.properties.clone(),
            has_embedded_art: file.has_embedded_art,
        },
        folder_cover: None,
        sidecar: None,
        integrity: file.integrity.clone(),
        fingerprint: file.fingerprint.clone(),
    }
}

fn record_changes(catalog: &Catalog, previous: Option<&Catalog>, report: &mut ScanReport) {
    let old_covers = previous.map(cover_assignments).unwrap_or_default();
    let covers = if previous.is_some() {
        cover_assignments(catalog)
    } else {
        Vec::new()
    };
    let old: HashMap<&str, &model::AudioFile> = previous
        .into_iter()
        .flat_map(|catalog| &catalog.files)
        .map(|file| (file.path.as_str(), file))
        .collect();
    let current: HashSet<&str> = catalog
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    for file in &catalog.files {
        match old.get(file.path.as_str()) {
            None => report.added_paths.push(file.path.clone()),
            Some(old)
                if old.size != file.size
                    || old.mtime != file.mtime
                    || old.lyrics_path != file.lyrics_path
                    || previous
                        .and_then(|catalog| catalog.file_mtime_subseconds.get(&file.path))
                        != catalog.file_mtime_subseconds.get(&file.path)
                    || old.properties != file.properties
                    || old.tags != file.tags
                    || old.has_embedded_art != file.has_embedded_art
                    || old.data_image != file.data_image
                    || old.sacd != file.sacd
                    || cover_paths(&old_covers, old.id).ne(cover_paths(&covers, file.id)) =>
            {
                report.changed_paths.push(file.path.clone());
            }
            _ => {}
        }
    }
    report.removed_paths = old
        .keys()
        .filter(|path| !current.contains(**path))
        .map(|path| (*path).to_string())
        .collect();
    report.removed_paths.sort();
    report.removed = report.removed_paths.len();
}

fn cover_assignments(catalog: &Catalog) -> Vec<(model::Id, &str)> {
    // A physical source can supply several tracks or releases. Keep distinct
    // paths in one sorted allocation, independent of track and release IDs.
    let mut covers = Vec::new();
    for release in &catalog.releases {
        let Some(cover) = release.cover_path.as_deref() else {
            continue;
        };
        for &id in &release.track_ids {
            if let Some(track) = catalog.track(id) {
                covers.push((track.file_id, cover));
            }
        }
    }
    covers.sort_unstable();
    covers.dedup();
    covers
}

fn cover_paths<'a>(
    covers: &'a [(model::Id, &'a str)],
    file: model::Id,
) -> impl Iterator<Item = &'a str> {
    let start = covers.partition_point(|(id, _)| *id < file);
    covers[start..]
        .iter()
        .take_while(move |(id, _)| *id == file)
        .map(|&(_, path)| path)
}

/// Reads the reports found while walking, and merges what they hold.
///
/// Returns the number of admitted reports. Unreadable reports appear in the
/// scan's per-path failures while unrelated JSON remains outside the report set.
///
/// The records go through the same matching as `aede import` — the scan has no
/// business being more trusting than the command whose whole job this is.
fn import_reports(
    found: &[PathBuf],
    catalog: &mut Catalog,
    failures: &mut Vec<(String, String)>,
) -> usize {
    let mut count = 0;
    let mut admitted = HashSet::new();
    let now = now_seconds();
    for path in found {
        let identity = match path.canonicalize() {
            Ok(identity) => identity,
            Err(error) => {
                failures.push((path.to_string_lossy().into_owned(), error.to_string()));
                continue;
            }
        };
        if admitted.contains(&identity) {
            continue;
        }
        let result = analysis::read_report(&identity);
        admitted.insert(identity);
        match result {
            Ok(report) => {
                count += 1;
                analysis::merge_into(catalog, report.files, now);
            }
            Err(analysis::ImportError::NotAReport { .. }) => {}
            Err(error) => failures.push((path.to_string_lossy().into_owned(), error.to_string())),
        }
    }
    count
}

/// How many threads a run should use: what was asked for, or what the machine
/// offers.
///
/// Shared with `spectrum`, which spawns one ffmpeg per track and has exactly
/// the same question to answer. Two defaults that could disagree about what
/// `--threads` with no value means is one too many.
pub fn resolve_threads(requested: usize) -> usize {
    if requested > 0 {
        return requested;
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

/// Where a source's cover lives: beside it, or beside a disc's `BDMV` folder.
fn cover_folder(file: &Path) -> Option<&Path> {
    crate::bluray::disc_folder(file).or_else(|| file.parent())
}

fn cover_for(covers: &HashMap<PathBuf, PathBuf>, file: &Path) -> Option<String> {
    covers
        .get(cover_folder(file)?)
        .map(|p| p.to_string_lossy().to_string())
}

// --------------------------------------------------------------------------
// Tree traversal
// --------------------------------------------------------------------------

struct Walker<'a> {
    options: &'a ScanOptions,
    roots: &'a [&'a PathBuf],
    audio_files: Vec<PathBuf>,
    /// Analysis reports met on the way, to be taken in at the end.
    reports: Vec<PathBuf>,
    /// Best cover art found per folder.
    folder_covers: HashMap<PathBuf, PathBuf>,
    sidecars: HashMap<PathBuf, PathBuf>,
    cue_sheets: Vec<PathBuf>,
    /// Folders already visited, so as not to go round in circles on a
    /// circular symbolic link.
    visited: HashSet<PathBuf>,
    /// Failed paths are evidence of an unavailable subtree, not its deletion.
    failures: Vec<(String, String)>,
    /// Native paths used for ancestor lookups. One failed subtree must not
    /// trigger a scan of every recorded failure for every previous file.
    inaccessible: HashSet<PathBuf>,
    /// Complete listings can establish absence below an unreadable ancestor.
    enumerated: HashSet<PathBuf>,
    /// Explicit offline policy, including resolved targets for followed aliases.
    /// Kept separately from traversal roots, which callers may deduplicate.
    offline_targets: BTreeSet<PathBuf>,
    /// Offline paths reached by the walk, including any published alias spellings.
    offline: HashSet<PathBuf>,
    exclusions: retained_exclusions::Exclusions<'a>,
}

const VOLUME_UNAVAILABLE: &str = "watched volume is not mounted";

impl<'a> Walker<'a> {
    fn new(options: &'a ScanOptions, roots: &'a [&'a PathBuf]) -> Self {
        Walker {
            options,
            roots,
            audio_files: Vec::new(),
            reports: Vec::new(),
            folder_covers: HashMap::new(),
            sidecars: HashMap::new(),
            cue_sheets: Vec::new(),
            visited: HashSet::new(),
            failures: Vec::new(),
            inaccessible: HashSet::new(),
            enumerated: HashSet::new(),
            offline_targets: BTreeSet::new(),
            offline: HashSet::new(),
            exclusions: retained_exclusions::Exclusions::new(&options.excluded),
        }
    }

    fn mark_unavailable(&mut self) {
        // A mountpoint can be absent while the aliases in its parent path
        // still resolve. Use both spellings when intersecting the scan roots.
        let mut offline = BTreeSet::new();
        for path in &self.options.unavailable_roots {
            offline.insert(path.clone());
            if let Ok(identity) = resolve_path_identity(path) {
                offline.insert(identity);
            }
        }
        let mut blocked = BTreeSet::new();
        for unavailable in &offline {
            for root in self.roots {
                if unavailable.starts_with(root.as_path()) {
                    blocked.insert(unavailable.clone());
                } else if root.starts_with(unavailable) {
                    blocked.insert(root.to_path_buf());
                }
            }
        }
        for path in blocked {
            let canonical = resolve_path_identity(&path).unwrap_or_else(|_| path.clone());
            if self.is_excluded(&path) || self.is_excluded(&canonical) || self.is_offline(&path) {
                continue;
            }
            // An absent nested mountpoint will never appear in read_dir.
            // Register its selected scope before walking so absence cannot
            // erase its old files or retain an unselected parent's siblings.
            self.offline_failure(&path);
            self.offline.insert(path);
            // A second spelling needs its own retention scope if it was also
            // watched. Merely marking it offline would skip its failure record.
            offline.insert(canonical);
        }
        // A followed link can reach a volume outside every lexical root. Keep
        // its identity for traversal checks without retaining unvisited paths.
        self.offline.extend(offline.iter().cloned());
        self.offline_targets = offline;
    }

    fn mark_unavailable_below_alias(&mut self, alias: &Path, canonical: &Path) {
        // A missing mountpoint below this link has no directory entry to walk.
        // Record its published spelling so the cached subtree survives.
        let blocked: Vec<PathBuf> = self
            .offline_targets
            .iter()
            .filter_map(|path| {
                let relative = path.strip_prefix(canonical).ok()?;
                let published = alias.join(relative);
                (!self.is_excluded(path) && !self.is_excluded(&published)).then_some(published)
            })
            .collect();
        for path in blocked {
            if !self.is_reported_offline(&path) {
                self.offline_failure(&path);
                self.offline.insert(path);
            }
        }
    }

    fn is_offline(&self, path: &Path) -> bool {
        path.ancestors()
            .any(|ancestor| self.offline.contains(ancestor))
    }

    fn is_reported_offline(&self, path: &Path) -> bool {
        self.inaccessible.contains(path) && self.is_offline(path)
    }

    fn failure(&mut self, path: &Path, reason: impl Into<String>) {
        let spelling = path
            .to_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{path:?}"));
        self.failures.push((spelling, reason.into()));
        self.inaccessible.insert(path.to_path_buf());
    }

    fn offline_failure(&mut self, path: &Path) {
        if !self.options.skip_hidden || self.roots.iter().any(|root| visible_below(path, root)) {
            self.failure(path, VOLUME_UNAVAILABLE);
        } else {
            // A separately watched child can still need this retention boundary.
            self.inaccessible.insert(path.to_path_buf());
        }
    }

    /// `true` when a path names or sits inside an excluded folder.
    fn is_excluded(&self, path: &Path) -> bool {
        self.exclusions.contains_spelling(path)
    }

    fn walk(&mut self, dir: &Path, check_alias: bool) -> std::io::Result<()> {
        // A stored excluded path can later become a link to a different folder.
        if self.is_excluded(dir) || self.is_reported_offline(dir) {
            return Ok(());
        }
        let canonical = if dir
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        {
            match resolve_path_identity(dir) {
                Ok(path) => path,
                Err(error) => {
                    self.failure(dir, error.to_string());
                    return Ok(());
                }
            }
        } else {
            std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
        };
        // Tested on the canonical path, so a folder reached through a symbolic
        // link is excluded too — the same reason every comparison against a
        // stored path in this program is made on a resolved one.
        if self.is_excluded(&canonical) {
            return Ok(());
        }
        if self.is_offline(dir) || self.is_offline(&canonical) {
            // Previous files can use either spelling. Preserve the path the
            // walk reached without opening the declared offline target.
            self.offline_failure(dir);
            return Ok(());
        }
        if check_alias && canonical != dir {
            // The first physical walk does not cover the previous catalogue
            // spelling of an offline subtree reached through a second alias.
            self.mark_unavailable_below_alias(dir, &canonical);
        }
        // Check the physical directory entry before following any final link.
        let canonical_parent =
            (!self.options.excluded.is_empty() && canonical != dir).then(|| canonical.clone());
        if !self.visited.insert(canonical) {
            return Ok(()); // already seen: symlink loop
        }

        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            // An unreadable folder must not interrupt the whole scan.
            Err(error) => {
                self.failure(dir, error.to_string());
                return Ok(());
            }
        };

        let mut best_cover: Option<(usize, PathBuf)> = None;
        let mut playlists = BTreeSet::new();

        // Resolve directory aliases in a stable order. ReadDir order is not
        // promised by the filesystem and otherwise decides which native path
        // survives when two links reach the same directory.
        let mut paths = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.failure(dir, error.to_string());
                    continue;
                }
            };
            let path = entry.path();
            if !self.is_reported_offline(&path) {
                paths.push((path, entry.file_type()));
            }
        }
        if !self.inaccessible.contains(dir) {
            self.enumerated.insert(dir.to_path_buf());
        }
        paths.sort_by(|(left, _), (right, _)| left.cmp(right));
        for (path, file_type) in paths {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default();
            if self.options.skip_hidden && name.starts_with('.') {
                continue;
            }
            if path.to_str().is_none() {
                self.failure(
                    &path,
                    "path is not valid UTF-8 and cannot be stored without losing its identity",
                );
                continue;
            }
            if self.is_excluded(&path)
                || canonical_parent.as_ref().is_some_and(|parent| {
                    path.file_name()
                        .is_some_and(|name| self.is_excluded(&parent.join(name)))
                })
                || self.is_reported_offline(&path)
            {
                continue;
            }
            let file_type = match file_type {
                Ok(file_type) => file_type,
                Err(error) => {
                    self.failure(&path, error.to_string());
                    continue;
                }
            };

            let followed_link = file_type.is_symlink();
            if followed_link && !self.options.follow_symlinks {
                continue;
            }
            if followed_link && (!self.options.excluded.is_empty() || !self.offline.is_empty()) {
                // A file link can cross the same policy boundary as a directory
                // link; its lexical parent cannot establish target policy.
                let Some(identity) = self.exclusions.file_identity(&path) else {
                    self.failure(&path, "cannot establish followed path identity");
                    continue;
                };
                if self.is_excluded(&identity) {
                    continue;
                }
                if self.is_offline(&identity) {
                    self.offline_failure(&path);
                    continue;
                }
            }
            let file_type = if followed_link {
                match std::fs::metadata(&path) {
                    Ok(metadata) => metadata.file_type(),
                    Err(error) => {
                        self.failure(&path, error.to_string());
                        continue;
                    }
                }
            } else {
                file_type
            };

            if file_type.is_dir() {
                self.walk(&path, followed_link)?;
            } else if !file_type.is_file() {
                // Opening a FIFO may wait forever; devices and sockets are
                // not library audio regardless of their filename extension.
                continue;
            } else if self.is_offline(&path) {
                self.offline_failure(&path);
            } else if crate::bluray::is_playlist(&path) {
                playlists.insert(path);
            } else if tags::is_audio_path(&path) {
                self.audio_files.push(path);
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("cue"))
            {
                self.cue_sheets.push(path);
            } else if name.to_ascii_lowercase().ends_with(".json") {
                // Someone may analyse a folder before ever scanning it, and
                // leave the report sitting in it. Picking it up here is what
                // makes the order of the two operations irrelevant.
                // The bounded probe opens regular files without following a
                // final link. Resolve only links the walk has already admitted.
                let recognised = if followed_link {
                    path.canonicalize()
                        .is_ok_and(|target| analysis::looks_like_a_report(&target))
                } else {
                    analysis::looks_like_a_report(&path)
                };
                if recognised {
                    self.reports.push(path);
                }
            } else if crate::lyrics::is_sidecar(&name) {
                // Noted while the folder is open rather than looked for later:
                // the walk already has the names in hand, and asking the
                // filesystem again once per track would be ten thousand
                // questions with the answers already on the table.
                let expected = path.with_extension(crate::lyrics::EXTENSION);
                let selected = self
                    .sidecars
                    .entry(expected.clone())
                    .or_insert_with(|| path.clone());
                // Keep the exact lowercase name when present; other suffix
                // spellings retain the first path in the sorted traversal.
                if path == expected {
                    *selected = path;
                }
            } else if let Some(rank) = cover_rank(&name)
                && best_cover
                    .as_ref()
                    .is_none_or(|(seen_rank, seen_path)| (rank, &path) < (*seen_rank, seen_path))
            {
                best_cover = Some((rank, path));
            }
        }

        if !playlists.is_empty() && crate::bluray::is_playlist_folder(dir) {
            match crate::bluray::playlists(dir) {
                // Keep only names this walk admitted under its own policy.
                Ok(found) => self
                    .audio_files
                    .extend(found.into_iter().filter(|path| playlists.contains(path))),
                Err(error) => self.failure(dir, error.to_string()),
            }
        }
        if let Some((_, cover)) = best_cover {
            self.folder_covers.insert(dir.to_path_buf(), cover);
        }
        Ok(())
    }
}

/// The image already serving as cover art in a folder, if there is one.
///
/// Reads the folder using the default scan's cover names and hidden-file policy.
/// Used before anything writes an image beside music: the catalog is a snapshot
/// and the disk is not.
pub fn cover_in(folder: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut best: Option<(usize, std::path::PathBuf)> = None;
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with('.')
            && let Some(rank) = cover_rank(name)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && best
                .as_ref()
                .is_none_or(|(seen_rank, seen_path)| (rank, &path) < (*seen_rank, seen_path))
        {
            best = Some((rank, path));
        }
    }
    best.map(|(_, path)| path)
}

fn cover_rank(name: &str) -> Option<usize> {
    let lower = name.to_ascii_lowercase();
    let (stem, ext) = lower.rsplit_once('.')?;
    if !COVER_EXTENSIONS.contains(&ext) {
        return None;
    }
    if let Some(rank) = COVER_NAMES.iter().position(|candidate| stem == *candidate) {
        return Some(rank);
    }
    let prefix_rank = COVER_NAMES
        .iter()
        .position(|candidate| stem.starts_with(candidate))
        .unwrap_or(COVER_NAMES.len());
    // Prefixed names and other images follow all exact cover names.
    Some(COVER_NAMES.len() + prefix_rank)
}

#[cfg(test)]
#[path = "scan_nested_tests.rs"]
mod nested_tests;

#[cfg(test)]
#[path = "scan_test_support.rs"]
mod test_support;

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "scan_alias_exclusion_tests.rs"]
mod alias_exclusion_tests;

#[cfg(test)]
#[path = "scan_nested_test_support.rs"]
mod nested_test_support;

#[cfg(test)]
#[path = "scan_file_alias_tests.rs"]
mod file_alias_tests;

#[cfg(test)]
#[path = "scan_cue_tests.rs"]
mod cue_tests;
