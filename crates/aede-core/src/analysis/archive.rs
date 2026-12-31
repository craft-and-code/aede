//! Explicit sidecar archival for a report imported from an album page.
use super::Report;
use crate::model::{Catalog, Id};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const NAME: &str = "FlacCompagnon-import.json";
const MAX_REPORT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SCAN_BYTES: u64 = 4 * MAX_REPORT_BYTES;
type ExpectedFiles = BTreeMap<String, (u64, u64)>;

/// A validated catalogue destination and the folders checked for existing reports.
pub struct Plan {
    destination: PathBuf,
    folders: BTreeSet<PathBuf>,
    excluded: BTreeSet<PathBuf>,
    expected: ExpectedFiles,
}

/// Resolve the uploaded files using the same matching policy as ordinary imports.
/// A single album stays in its folder; several albums require a common artist
/// and a shared parent below a watched root. The report's `root` never chooses
/// an output directory. Unknown, stale or ambiguous files require ordinary import.
pub fn plan(catalog: &Catalog, report: &Report, selected: Id) -> Result<Plan, String> {
    let selection = catalog.release(selected).ok_or("Unknown archive album.")?;
    let (resolved, outcome) = super::resolve_records(catalog, report.files.clone(), 0);
    if resolved.is_empty() || outcome.waiting != 0 || outcome.stale != 0 {
        return Err("Every archived report file must match a current catalogue file.".into());
    }
    let mut releases_by_path: BTreeMap<_, BTreeSet<Id>> = resolved
        .iter()
        .map(|entry| (entry.path.as_str(), BTreeSet::new()))
        .collect();
    for track in &catalog.tracks {
        if let Some(release) = track.release_id
            && let Some(file) = catalog.file(track.file_id)
            && let Some(matches) = releases_by_path.get_mut(file.path.as_str())
        {
            matches.insert(release);
        }
    }
    if releases_by_path.values().any(|matches| matches.len() != 1) {
        return Err("Report file has no unambiguous album destination.".into());
    }
    let releases: BTreeSet<_> = releases_by_path.values().flatten().copied().collect();
    if !releases.contains(&selected) {
        return Err("The report does not describe the selected album.".into());
    }
    let selected_folder = checked_folder(catalog, Path::new(&selection.folder), false)?;
    let group = selected_folder
        .parent()
        .and_then(|parent| checked_folder(catalog, parent, true).ok());
    let destination_folder = if releases.len() == 1 {
        selected_folder.clone()
    } else {
        let artist = selection
            .album_artist_id
            .ok_or("Multiple albums require one album artist.")?;
        let group = group
            .as_ref()
            .ok_or("No artist folder below a watched root.")?;
        for id in &releases {
            let release = catalog.release(*id).ok_or("Unknown archive album.")?;
            let folder = checked_folder(catalog, Path::new(&release.folder), false)?;
            if release.album_artist_id != Some(artist) || folder.parent() != Some(group) {
                return Err("Multiple albums do not share one artist folder.".into());
            }
        }
        group.clone()
    };
    let folders = report_folders(catalog, selection, selected_folder)?;
    let expected = catalog
        .files
        .iter()
        .filter(|file| releases_by_path.contains_key(file.path.as_str()))
        .map(|file| (file.path.clone(), (file.size, file.mtime)))
        .collect();
    Ok(Plan {
        destination: destination_folder.join(NAME),
        folders,
        excluded: excluded_paths(catalog),
        expected,
    })
}

/// Detect existing reports using exactly the folders used by explicit archival.
pub fn has_report(catalog: &Catalog, selected: Id) -> Result<bool, String> {
    Ok(report_status(catalog, selected)? == ReportStatus::Present)
}

/// Availability of the selected album and its FlacCompagnon report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportStatus {
    /// The album directory or its volume is missing.
    MissingFolder,
    /// The album is accessible but has no complete, current report.
    Absent,
    /// Current reports cover the whole album.
    Present,
}

/// Inspect the selected album without granting permission to archive a report.
pub fn report_status(catalog: &Catalog, selected: Id) -> Result<ReportStatus, String> {
    let selection = catalog.release(selected).ok_or("Unknown archive album.")?;
    let expected = selection
        .track_ids
        .iter()
        .map(|&id| {
            catalog
                .track(id)
                .and_then(|track| catalog.file(track.file_id))
                .map(|file| (file.path.clone(), (file.size, file.mtime)))
                .ok_or("Album file unavailable.")
        })
        .collect::<Result<ExpectedFiles, _>>()?;
    let path = Path::new(&selection.folder);
    let excluded = excluded_paths(catalog);
    let selected_folder = match checked_folder(catalog, path, false) {
        Ok(folder) => folder,
        Err(_) if missing_album_folder(catalog, path, &excluded) => {
            return Ok(ReportStatus::MissingFolder);
        }
        Err(error) => return Err(error),
    };
    let folders = report_folders(catalog, selection, selected_folder)?;
    Ok(if existing_report(&folders, &excluded, &expected, None)? {
        ReportStatus::Present
    } else {
        ReportStatus::Absent
    })
}

// A missing mount cannot be canonicalized. Resolve the existing ancestors of
// both paths, without relaxing the checks on exclusions or archive writes.
fn missing_album_folder(catalog: &Catalog, path: &Path, excluded: &BTreeSet<PathBuf>) -> bool {
    use crate::scan::resolve_path_identity;
    if !matches!(path.try_exists(), Ok(false)) || is_excluded(path, excluded) {
        return false;
    }
    let Ok(identity) = resolve_path_identity(path) else {
        return false;
    };
    !is_excluded(&identity, excluded)
        && catalog.roots.iter().any(|root| {
            resolve_path_identity(Path::new(root)).is_ok_and(|root| identity.starts_with(root))
        })
}

fn excluded_paths(catalog: &Catalog) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    for raw in &catalog.excluded {
        let path = PathBuf::from(raw);
        if let Ok(resolved) = crate::scan::resolve_path_identity(&path) {
            paths.insert(resolved);
        }
        paths.insert(path);
    }
    paths
}

fn is_excluded(path: &Path, excluded: &BTreeSet<PathBuf>) -> bool {
    excluded.iter().any(|rule| path.starts_with(rule))
}

fn report_folders(
    catalog: &Catalog,
    selection: &crate::model::Release,
    selected_folder: PathBuf,
) -> Result<BTreeSet<PathBuf>, String> {
    let group = selected_folder
        .parent()
        .and_then(|parent| checked_folder(catalog, parent, true).ok());
    let mut folders = BTreeSet::from([selected_folder]);
    add_disc_folders(catalog, selection, &mut folders)?;
    if let Some(group) = group {
        folders.insert(group.clone());
        // Recognize album and disc sidecars in this artist's catalogue without
        // recursively traversing unrelated, hidden or unavailable directories.
        for release in catalog.releases.iter().filter(|release| {
            release.id != selection.id
                && selection.album_artist_id.is_some()
                && release.album_artist_id == selection.album_artist_id
        }) {
            let path = Path::new(&release.folder);
            if path
                .parent()
                .is_some_and(|parent| parent.canonicalize().is_ok_and(|parent| parent == group))
                && let Some(folder) = available_folder(catalog, path, false)?
            {
                folders.insert(folder);
                add_disc_folders(catalog, release, &mut folders)?;
            }
        }
    }
    Ok(folders)
}

fn add_disc_folders(
    catalog: &Catalog,
    release: &crate::model::Release,
    folders: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let parents: BTreeSet<_> = release
        .track_ids
        .iter()
        .filter_map(|&id| {
            let track = catalog.track(id)?;
            Path::new(&catalog.file(track.file_id)?.path).parent()
        })
        .collect();
    for parent in parents {
        if !folders.contains(parent)
            && let Some(folder) = available_folder(catalog, parent, false)?
        {
            folders.insert(folder);
        }
    }
    Ok(())
}

fn checked_folder(catalog: &Catalog, folder: &Path, below_root: bool) -> Result<PathBuf, String> {
    available_folder(catalog, folder, below_root)?.ok_or_else(|| {
        "Archive folder must be available inside a watched music folder and outside exclusions."
            .into()
    })
}

fn available_folder(
    catalog: &Catalog,
    folder: &Path,
    below_root: bool,
) -> Result<Option<PathBuf>, String> {
    let canonical = match folder.canonicalize() {
        Ok(path) => path,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    let excluded = catalog.excluded.iter().any(|path| {
        let path = Path::new(path);
        folder.starts_with(path)
            || canonical.starts_with(path)
            || path
                .canonicalize()
                .is_ok_and(|path| canonical.starts_with(path))
    });
    if excluded
        || !catalog.roots.iter().any(|root| {
            Path::new(root).canonicalize().is_ok_and(|root| {
                canonical.starts_with(&root) && (!below_root || canonical != root)
            })
        })
    {
        return Ok(None);
    }
    match canonical.metadata() {
        Ok(metadata) => Ok(metadata.is_dir().then_some(canonical)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(error.to_string()),
    }
}

fn existing_report(
    folders: &BTreeSet<PathBuf>,
    excluded: &BTreeSet<PathBuf>,
    expected: &ExpectedFiles,
    uploaded: Option<&[u8]>,
) -> Result<bool, String> {
    if expected.is_empty() {
        return Ok(false);
    }
    let mut covered = BTreeSet::new();
    let mut examined = 0;
    let mut read = 0;
    for folder in folders {
        for entry in std::fs::read_dir(folder).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            examined += 1;
            if examined > 20_000 {
                return Err("Too many directory entries to check report archival safely.".into());
            }
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                || is_excluded(&path, excluded)
                || !entry
                    .file_type()
                    .map_err(|error| error.to_string())?
                    .is_file()
                || (!is_archive_filename(&path)
                    && !super::report_marker(&path).map_err(|error| error.to_string())?)
            {
                continue;
            }
            let file = flaccompagnon_core::report::open_regular_file(&path)
                .map_err(|error| error.to_string())?;
            let size = file.metadata().map_err(|error| error.to_string())?.len();
            if size > MAX_REPORT_BYTES {
                continue;
            }
            let remaining = MAX_SCAN_BYTES - read;
            if size > remaining {
                return Err("Too many report bytes to check archival safely.".into());
            }
            let mut bytes = Vec::new();
            file.take(remaining.min(MAX_REPORT_BYTES) + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            read += bytes.len() as u64;
            if read > MAX_SCAN_BYTES {
                return Err("Too many report bytes to check archival safely.".into());
            }
            if bytes.len() as u64 != size {
                continue;
            }
            // Archival preserves the original paths even when import reattached
            // them. The same validated upload need not be archived twice.
            if uploaded.is_some_and(|original| original == bytes) {
                return Ok(true);
            }
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let Ok(report) = super::parse_report(text) else {
                continue;
            };
            for record in report.files {
                if record.error.is_none()
                    && let Some((path, &(size, modified))) = expected.get_key_value(&record.path)
                    && record.still_applies(size, modified)
                {
                    covered.insert(path);
                }
            }
            if covered.len() == expected.len() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn is_archive_filename(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name == NAME
        || name
            .strip_prefix("FlacCompagnon-import-")
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|suffix| suffix.parse::<u8>().ok())
            .is_some_and(|suffix| (2..=32).contains(&suffix))
}

impl Plan {
    /// Preserve the exact uploaded document when existing reports do not cover its files.
    /// Exclusive creation never truncates or follows an existing destination and
    /// also works on filesystems without hard links. An ordinary write failure
    /// removes this operation's partial file; an interrupted process may leave
    /// an incomplete JSON, which normal report parsing refuses.
    pub fn save(&self, document: &str) -> Result<Option<PathBuf>, String> {
        if existing_report(
            &self.folders,
            &self.excluded,
            &self.expected,
            Some(document.as_bytes()),
        )? {
            return Ok(None);
        }
        let (mut file, destination) = self.create_sidecar()?;
        if let Err(error) = file
            .write_all(document.as_bytes())
            // Uploads do not carry the source report's filesystem date. A new
            // sidecar must not promote undated evidence on the next scan.
            // Explicit per-entry dates in the original JSON still take priority.
            .and_then(|()| file.set_times(std::fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH)))
            .and_then(|()| file.sync_all())
        {
            drop(file);
            let _ = std::fs::remove_file(&destination);
            return Err(format!("Cannot save analysis sidecar: {error}"));
        }
        Ok(Some(destination))
    }

    fn create_sidecar(&self) -> Result<(std::fs::File, PathBuf), String> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        if !is_excluded(&self.destination, &self.excluded) {
            match options.open(&self.destination) {
                Ok(file) => return Ok((file, self.destination.clone())),
                Err(error)
                    if error.kind() == ErrorKind::AlreadyExists
                        && std::fs::symlink_metadata(&self.destination).is_ok_and(|metadata| {
                            metadata.is_file()
                                && (metadata.len() == 0
                                    || super::looks_like_a_report(&self.destination))
                        }) => {}
                Err(error) => return Err(format!("Cannot create analysis sidecar: {error}")),
            }
        }
        // Preserve partial FC documents and skip occupied or excluded names.
        for suffix in 2..=32 {
            let path = self
                .destination
                .with_file_name(format!("FlacCompagnon-import-{suffix}.json"));
            if is_excluded(&path, &self.excluded) {
                continue;
            }
            match options.open(&path) {
                Ok(file) => return Ok((file, path)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("Cannot create analysis sidecar: {error}")),
            }
        }
        Err("No available name for the analysis sidecar.".into())
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
