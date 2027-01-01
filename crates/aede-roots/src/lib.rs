//! Native path rules for local library scans. Persistence belongs to the caller.
#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

const MAX_LINKS: usize = 40;
const MAX_COMPONENTS: usize = 4096;

/// Catalogue paths must remain exactly representable in both stores.
pub fn resolve_utf8(path: &Path) -> io::Result<PathBuf> {
    let path = resolve_path_identity(path)?;
    if path.to_str().is_none() {
        return Err(io::Error::other("path cannot be represented as UTF-8"));
    }
    Ok(path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    RemoveRoot,
    Exclude,
    Include,
}

/// A validated edit to apply inside the caller's catalogue transaction.
#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub path: PathBuf,
    /// Removing a nested exclusion need not make the folder readable.
    pub enclosing: Option<PathBuf>,
}

/// Supply watched paths for RemoveRoot, or exclusion paths for the other actions.
/// Deletion prioritises the literal saved spelling over today's link target.
pub fn plan<'a>(
    action: Action,
    requested: &Path,
    saved: impl Iterator<Item = &'a Path> + Clone,
) -> io::Result<Edit> {
    let literal = |name: &Path| {
        saved
            .clone()
            .find(|p| p.as_os_str() == name.as_os_str())
            .or_else(|| saved.clone().find(|p| *p == name))
    };
    // A trailing separator or a relative argument must not redirect deletion
    // through a link now occupying a saved directory. Never flatten raw '..'.
    let named = if action == Action::Exclude || requested.as_os_str().is_empty() {
        None
    } else {
        literal(requested).or_else(|| {
            if requested.components().any(|c| c == Component::ParentDir) {
                return None;
            }
            literal(&catalogue_path(requested).ok()?)
        })
    };
    let resolved = if let Some(name) = named {
        name.to_owned()
    } else {
        resolve_utf8(requested).map_err(|error| io::Error::new(error.kind(), format!(
            "cannot establish root identity for {requested:?}: {error}; reconnect the folder or select its real path before replacing the catalog"
        )))?
    };
    let matched = named.or_else(|| literal(&resolved)).or_else(|| {
        saved
            .clone()
            .find(|p| alternate_spelling(p).as_deref() == Some(&resolved))
    });
    let path = matched.map_or(resolved, Path::to_owned);
    let problem = match (action, matched.is_some()) {
        (Action::RemoveRoot, false) => Some("is not a watched folder"),
        (Action::Include, false) => Some("is not excluded"),
        (Action::Exclude, true) => Some("is already excluded"),
        _ => None,
    };
    if let Some(reason) = problem {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("\"{}\" {reason}", requested.display()),
        ));
    }
    let enclosing = if action == Action::Include {
        saved
            .clone()
            .find(|p| *p != path && path.starts_with(p))
            .or_else(|| {
                let current = alternate_spelling(&path).unwrap_or_else(|| path.clone());
                saved.clone().find(|p| {
                    *p != path && current.starts_with(alternate_spelling(p).as_deref().unwrap_or(p))
                })
            })
            .map(Path::to_owned)
    } else {
        None
    };
    Ok(Edit { path, enclosing })
}

/// Ask the volume for the current spelling of a saved directory. A missing
/// folder may have appeared with different case or Unicode normalization.
/// Never extend the rule through a replacement symlink or junction.
pub fn alternate_spelling(folder: &Path) -> Option<PathBuf> {
    if !folder.is_absolute() || folder.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    // A missing suffix has no spelling on this volume yet. Only correct the
    // existing prefix and keep the remaining components exactly as saved.
    let mut existing = folder;
    let mut current = loop {
        match canonical_spelling(existing) {
            Ok(path) => break path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                existing = existing.parent()?
            }
            Err(_) => return None,
        }
    };
    if current == existing || current.to_str().is_none() {
        return None;
    }
    for component in existing.ancestors().take_while(|p| !current.starts_with(p)) {
        let metadata = component.symlink_metadata().ok()?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return None;
        }
    }
    if existing != folder {
        current.push(folder.strip_prefix(existing).ok()?);
    }
    Some(current)
}

/// Keep the saved spelling for retained entries and the volume's spelling
/// for new directory entries. Do not persist the additional lookup keys.
pub fn exclusion_paths<'a>(saved: impl IntoIterator<Item = &'a PathBuf>) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    for path in saved {
        paths.insert(path.clone());
        paths.extend(alternate_spelling(path));
    }
    paths
}

/// An ancestor rule covers the directory itself and its entire subtree.
pub fn covers(folders: &BTreeSet<PathBuf>, path: &Path) -> bool {
    path.ancestors().any(|ancestor| folders.contains(ancestor))
}

/// Removes duplicates and roots covered by an ordinary parent traversal.
/// Explicit roots must survive adding a parent that would skip their path or
/// cannot currently reach them.
pub fn traversal_roots(
    mut roots: Vec<PathBuf>,
    unavailable: &[(PathBuf, PathBuf)],
) -> Vec<PathBuf> {
    let mut walkable = HashMap::new();
    let mut covers = |parent: &Path, child: &Path| {
        // An empty mountpoint is not proof that the parent can scan the volume.
        if unavailable
            .iter()
            .any(|(raw, identity)| child.starts_with(raw) || child.starts_with(identity))
        {
            return false;
        }
        child.strip_prefix(parent).is_ok_and(|suffix| {
            !suffix.components().any(|part| {
                matches!(part, std::path::Component::Normal(name) if name.to_string_lossy().starts_with('.'))
            }) && child
                .ancestors()
                .take_while(|ancestor| ancestor.starts_with(parent))
                .all(|ancestor| {
                    let is_explicit_root = ancestor == parent;
                    *walkable
                        .entry((ancestor.to_path_buf(), is_explicit_root))
                        .or_insert_with(|| {
                            (is_explicit_root
                                || ancestor.symlink_metadata().is_ok_and(|meta| meta.is_dir()))
                                && ancestor.read_dir().is_ok()
                        })
                })
        })
    };
    roots.sort();
    roots.dedup();
    let mut kept: Vec<PathBuf> = Vec::new();
    for root in roots {
        if kept.iter().any(|parent| covers(parent, &root)) {
            continue;
        }
        kept.retain(|child| !covers(&root, child));
        kept.push(root);
    }
    kept
}

/// Absolute spelling for comparison with stored canonical paths, without
/// resolving links or requiring the drive to be online.
pub fn catalogue_path(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let mut parts = path.components();
        if let Some(Component::Prefix(prefix)) = parts.next() {
            let mut name = OsString::from(r"\\?\");
            match prefix.kind() {
                Prefix::Disk(_) => name.push(prefix.as_os_str()),
                Prefix::UNC(server, share) => {
                    name.push(r"UNC\");
                    name.push(server);
                    name.push(r"\");
                    name.push(share);
                }
                _ => return Ok(path),
            }
            name.push(parts.as_path());
            return Ok(name.into());
        }
    }
    Ok(path)
}

fn canonical_spelling(path: &Path) -> io::Result<PathBuf> {
    let resolved = path.canonicalize()?;
    #[cfg(windows)]
    let resolved = directory_spelling(&resolved);
    Ok(resolved)
}

// Some Windows volumes return the caller's casing even through a file
// handle. Read the stored directory names without conflating case-sensitive
// siblings or following a junction in their place.
#[cfg(windows)]
fn directory_spelling(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        let Component::Normal(name) = component else {
            result.push(component);
            continue;
        };
        let mut actual = None;
        if let Some(spelling) = name.to_str()
            && let Ok(entries) = fs::read_dir(&result)
        {
            let folded = spelling.to_lowercase();
            for entry in entries.flatten() {
                let found = entry.file_name();
                if found == name {
                    break;
                }
                if found.to_str().is_some_and(|s| {
                    if s.is_ascii() && spelling.is_ascii() {
                        s.eq_ignore_ascii_case(spelling)
                    } else {
                        s.to_lowercase() == folded
                    }
                }) && entry.file_type().is_ok_and(|kind| kind.is_dir())
                    && same_file::is_same_file(result.join(name), entry.path()).unwrap_or(false)
                {
                    actual = Some(found);
                    break;
                }
            }
        }
        result.push(actual.as_deref().unwrap_or(name));
    }
    result
}

/// Resolve existing aliases before preserving a missing suffix.
/// A parent component may only traverse a verified directory.
/// The returned path keeps its native spelling.
pub fn resolve_path_identity(path: &Path) -> io::Result<PathBuf> {
    // Some platform canonicalizers erase file/.. or missing/.. if the final target exists.
    // Inspect those ancestors before allowing a parent component to change identity.
    if !path.components().any(|part| part == Component::ParentDir)
        && let Ok(resolved) = canonical_spelling(path)
    {
        return Ok(resolved);
    }
    let mut pending = absolute_components(path)?;
    let mut resolved = PathBuf::new();
    let mut missing = false;
    let mut links = 0;
    let mut components = 0;
    while let Some(part) = pending.pop_front() {
        components += 1;
        if components > MAX_COMPONENTS {
            return Err(io::Error::other("too many path components"));
        }
        match Path::new(&part).components().next() {
            Some(Component::Prefix(_) | Component::RootDir) => resolved.push(&part),
            Some(Component::CurDir) => {}
            Some(Component::ParentDir) => {
                // An absent component could previously have been a link. Its
                // parent cannot be inferred by flattening the spelling.
                if missing {
                    return Err(io::Error::other("parent of an absent component is unknown"));
                }
                resolved.pop();
            }
            Some(Component::Normal(_)) => {
                if missing {
                    resolved.push(&part);
                    continue;
                }
                resolved.push(&part);
                match fs::symlink_metadata(&resolved) {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        links += 1;
                        if links > MAX_LINKS {
                            return Err(io::Error::other("too many symbolic links"));
                        }
                        let target = fs::read_link(&resolved)?;
                        if target.is_absolute() {
                            resolved.clear();
                        } else {
                            resolved.pop();
                        }
                        for part in target.components().rev() {
                            pending.push_front(part.as_os_str().to_owned());
                        }
                    }
                    Ok(metadata) if !metadata.is_dir() && !pending.is_empty() => {
                        return Err(io::Error::other("path ancestor is not a directory"));
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        resolved.pop();
                        // Preserve the platform's canonical spelling of every
                        // existing ancestor before appending missing names.
                        resolved = canonical_spelling(&resolved)?;
                        resolved.push(&part);
                        missing = true;
                    }
                    Err(error) => return Err(error),
                }
            }
            None => {}
        }
    }
    if missing {
        Ok(resolved)
    } else {
        canonical_spelling(&resolved)
    }
}

fn absolute_components(path: &Path) -> io::Result<VecDeque<OsString>> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty root path",
        ));
    }
    let mut parts = path.components();
    if path.is_absolute() {
        return Ok(parts.map(|part| part.as_os_str().to_owned()).collect());
    }
    // Resolve only the base, never the unvalidated tail: Windows absolute/join
    // can erase `..`. Prefix-only resolution retains per-drive/root-relative semantics.
    let base = match parts.clone().next() {
        Some(Component::Prefix(prefix)) => {
            parts.next();
            std::path::absolute(prefix.as_os_str())?
        }
        Some(Component::RootDir) => {
            parts.next();
            std::path::absolute(std::path::MAIN_SEPARATOR_STR)?
        }
        _ => std::env::current_dir()?,
    };
    Ok(base
        .components()
        .map(|part| part.as_os_str().to_owned())
        .chain(parts.map(|part| part.as_os_str().to_owned()))
        .collect())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
