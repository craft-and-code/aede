//! Shared filesystem operations for catalogue copies. Hosts own selection,
//! source admission, watched roots, reporting and format-specific exports.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
pub mod names;
pub mod output;
mod space;
pub use output::{
    TemporaryOutput, files_match, same_file_snapshot, validate_destination,
    validate_filesystem_names, validate_new_publication,
};
pub use space::free_space;

/// Original directories have stable placements; each output parent has its
/// own namespace shared by files and directories. Conservative matching keys make
/// the plan portable without allowing a case variant to silently merge albums.
#[derive(Default)]
pub struct Placement {
    directories: BTreeMap<String, PathBuf>,
    names: BTreeMap<PathBuf, BTreeSet<String>>,
}

impl Placement {
    /// Reserve a slash-separated output and reuse the placement of its source
    /// ancestors. The host resolves parents in its native catalogue syntax.
    pub fn place(
        &mut self,
        relative: &str,
        source: &str,
        restrict: bool,
        folder_of: fn(&str) -> &str,
    ) -> PathBuf {
        let parts: Vec<&str> = relative
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let Some((file, folders)) = parts.split_last() else {
            return PathBuf::new();
        };
        let adapt = |part: &str| {
            if restrict {
                names::adapt(part).unwrap_or_else(|| part.to_string())
            } else {
                part.to_string()
            }
        };
        // Output folder names may be virtual or adapted. Their source ancestry
        // distinguishes directories without splitting a shared physical parent.
        let mut originals = Vec::with_capacity(folders.len());
        let mut original = folder_of(source);
        for _ in folders {
            originals.push(original);
            original = folder_of(original);
        }
        let mut parent = PathBuf::new();
        for (folder, original) in folders.iter().zip(originals.into_iter().rev()) {
            parent = match self.directories.get(original) {
                Some(held) => held.clone(),
                None => {
                    let name = names::make_unique_portable(
                        &adapt(folder),
                        self.names.entry(parent.clone()).or_default(),
                    );
                    let placed = parent.join(name);
                    self.directories
                        .insert(original.to_string(), placed.clone());
                    placed
                }
            };
        }
        let name = names::make_unique_portable(
            &adapt(file),
            self.names.entry(parent.clone()).or_default(),
        );
        parent.join(name)
    }
}

/// What became of one file the plan named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrote {
    /// Written, and verified if verification was asked for.
    Copied,
    /// Already there, the same size, and left alone — which is what makes an
    /// interrupted run cheap to finish.
    Skipped,
}

/// Copies one file through isolated temporary output.
///
/// `verify` flushes and compares newly copied bytes using constant memory.
/// Read-back may still come from the operating-system cache; it does not prove
/// durable media contents. Existing same-size files are a resume heuristic and
/// remain unchecked by this wrapper. Use [`copy_one_checked`] to check them.
/// Call [`validate_destination`] first when the destination belongs to a plan.
pub fn copy_one(
    source: &Path,
    destination: &Path,
    expected_size: u64,
    verify: bool,
    replace: bool,
) -> Result<Wrote, String> {
    copy_one_checked(source, destination, expected_size, verify, replace, false)
}

/// Copies a file, optionally requiring matching bytes for an existing output.
///
/// A mismatching existing output is retained and reported as an error; explicit
/// replacement is required to refresh it. Verification has fixed memory use.
/// A pending write must match the planned `expected_size`, including zero bytes.
pub fn copy_one_checked(
    source: &Path,
    destination: &Path,
    expected_size: u64,
    verify: bool,
    replace: bool,
    verify_existing: bool,
) -> Result<Wrote, String> {
    copy_checked(
        source,
        destination,
        expected_size,
        Options {
            verify,
            replace,
            verify_existing,
        },
        || TemporaryOutput::new(destination),
        |_| Ok(()),
    )
}

/// Copy a planned file below an existing destination base without recreating that base.
pub fn copy_one_checked_below(
    source: &Path,
    base: &Path,
    relative: &Path,
    expected_size: u64,
    verify: bool,
    replace: bool,
    verify_existing: bool,
) -> Result<Wrote, String> {
    copy_guarded_below(
        source,
        base,
        relative,
        expected_size,
        Options {
            verify,
            replace,
            verify_existing,
        },
        |_| Ok(()),
    )
}

/// Existing files are preserved unless replacement is explicit. Verification
/// of new copies and comparison of existing files are independent.
#[derive(Clone, Copy, Default)]
pub struct Options {
    pub verify: bool,
    pub replace: bool,
    pub verify_existing: bool,
}

/// Run a host's catalogue checks inside the source snapshot, including on
/// resume. The callback may reject a changed source before staging begins.
pub fn copy_guarded_below(
    source: &Path,
    base: &Path,
    relative: &Path,
    expected_size: u64,
    options: Options,
    admit: impl FnOnce(&std::fs::Metadata) -> Result<(), String>,
) -> Result<Wrote, String> {
    validate_destination(base, relative)?;
    copy_checked(
        source,
        &base.join(relative),
        expected_size,
        options,
        || TemporaryOutput::new_below(base, relative),
        |snapshot| {
            admit(snapshot)?;
            // Admission may hash several GiB. Even a fast resume must
            // recheck the path after that window.
            validate_destination(base, relative)
        },
    )
}

fn copy_checked(
    source: &Path,
    destination: &Path,
    expected_size: u64,
    options: Options,
    stage: impl FnOnce() -> Result<TemporaryOutput, String>,
    admit: impl FnOnce(&std::fs::Metadata) -> Result<(), String>,
) -> Result<Wrote, String> {
    let source_snapshot = output::regular_source(source)?;
    let Options {
        verify,
        replace,
        verify_existing,
    } = options;
    admit(&source_snapshot)?;
    let source_size = source_snapshot.len();
    let existing = output::independent_destination(source, &source_snapshot, destination)?;
    let existing = existing.filter(|_| !replace);
    // Two empty files cannot verify a transfer planned from a nonempty source.
    if let Some(existing) = &existing
        && (source_size > 0 || expected_size == 0)
    {
        if verify_existing {
            let matches = files_match(source, destination)?;
            output::validate_source_snapshot(source, &source_snapshot)?;
            return match matches {
                true => Ok(Wrote::Skipped),
                false => Err(format!(
                    "{}: existing content does not match the source; use --replace to refresh it",
                    destination.display()
                )),
            };
        }
        if existing.len() == source_size {
            output::validate_source_snapshot(source, &source_snapshot)?;
            return Ok(Wrote::Skipped);
        }
    }
    if source_size != expected_size {
        return Err(format!(
            "{}: source size changed from {expected_size} to {source_size} bytes; run aede scan and retry",
            source.display()
        ));
    }
    if existing.is_some() {
        return Err(format!(
            "{}: existing size differs from the source; use --replace to refresh it",
            destination.display()
        ));
    }
    output::validate_source_snapshot(source, &source_snapshot)?;
    let temporary = stage()?;
    let written = std::fs::copy(source, temporary.path())
        .map_err(|error| format!("{} → {}: {error}", source.display(), destination.display()))?;
    // Windows reports bytes through progress callbacks. A compatibility
    // layer can finish the copy without reporting a single callback.
    let unreported = cfg!(windows) && written == 0 && expected_size != 0;
    if written != expected_size && !unreported {
        return Err(format!(
            "{}: {written} bytes written where {expected_size} were expected",
            destination.display()
        ));
    }
    if verify || unreported {
        #[cfg(windows)]
        if !std::fs::metadata(temporary.path())
            .map_err(|error| error.to_string())?
            .permissions()
            .readonly()
        {
            std::fs::OpenOptions::new()
                .write(true)
                .open(temporary.path())
                .and_then(|file| file.sync_all())
                .map_err(|error| error.to_string())?;
        }
        #[cfg(not(windows))]
        std::fs::File::open(temporary.path())
            .and_then(|file| file.sync_all())
            .map_err(|error| error.to_string())?;
        if !files_match(source, temporary.path())? {
            return Err(format!(
                "{}: what was written back does not match what was read",
                destination.display()
            ));
        }
    }
    output::validate_source_snapshot(source, &source_snapshot)?;
    if replace {
        temporary.publish()?;
    } else {
        temporary.publish_new()?;
    }
    Ok(Wrote::Copied)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
