//! Resolve only the CLI's canonical album-playlist destination, under confirmed shared roots.
use super::*;

pub(super) fn target(
    state: &ApiState,
    scope: &Scope,
    reference: &str,
) -> Result<(Vec<String>, Option<PathBuf>), ApiError> {
    bounded_text(reference, "ref", MAX_REFERENCE_BYTES)?;
    let key = reference
        .strip_prefix("release:")
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| invalid_query("filter must be a release reference"))?;
    let folder_of = |catalog: &Catalog| {
        if catalog.scanned_at != scope.scanned_at {
            return Err(failure(library_files::Error::Changed));
        }
        let id = crate::catalog::filter_reference(catalog, reference, EntityKind::Release)?;
        Ok(PathBuf::from(
            &catalog.release(id).ok_or_else(unavailable)?.folder,
        ))
    };
    let folder = if let Some(folder) = runtime::sqlite_page(state, |reader| {
        if Some(reader.revision) != scope.sqlite_revision {
            return Err(failure(library_files::Error::Changed));
        }
        let catalog = reader
            .release_artwork(key)
            .map_err(runtime::sqlite_read_failed)?;
        folder_of(&catalog)
    })? {
        folder
    } else {
        let held = state.catalog.blocking_read();
        folder_of(held.as_ref().ok_or_else(unavailable)?)?
    };
    // Release paths are catalog facts, never client-selected filesystem arguments.
    // Resolve them after releasing the catalog guard; final Scope confirmation catches retargeted roots.
    let canonical = folder
        .canonicalize()
        .map_err(|_| failure(library_files::Error::Unavailable))?;
    let admitted = scope
        .canonical_paths
        .iter()
        .take(scope.roots.len())
        .flatten()
        .any(|root| canonical.starts_with(root));
    let excluded = scope
        .canonical_paths
        .iter()
        .skip(scope.roots.len())
        .flatten()
        .any(|path| canonical.starts_with(path))
        || scope
            .excluded
            .iter()
            .any(|path| canonical.starts_with(path));
    if !admitted || excluded {
        return Ok((Vec::new(), None));
    }
    let target = canonical.join(aede_core::playlist::file_name(&folder));
    Ok((
        vec![
            canonical
                .to_str()
                .ok_or_else(|| failure(library_files::Error::InvalidPath))?
                .to_owned(),
        ],
        Some(target),
    ))
}
