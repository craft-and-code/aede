//! Explicit local-administrator publication uses the CLI's shared folder plan.
use super::*;
use aede_core::playlist::{self, Style, folders};

pub(super) fn plan(
    catalog: &Catalog,
    release_id: aede_core::model::Id,
    policy: Option<&user::AlbumSelection>,
    scope: folders::PublicationScope,
) -> Result<Vec<(PathBuf, String)>, ApiError> {
    let mut selected = folders::publication(catalog, release_id, scope).map_err(invalid_query)?;
    // Explicit publication reflects the requesting owner's album checkboxes,
    // including the discography generated alongside this album.
    if let Some(policy) = policy {
        for tracks in selected.values_mut() {
            tracks.retain(|id| {
                EntityRef::of(catalog, EntityKind::Track, *id)
                    .is_some_and(|track| policy.includes(&track, None))
            });
        }
    }
    let planned = folders::render_folders(catalog, selected, Style::Extended)
        .map_err(|_| invalid_query("M3U cannot represent this selection"))?;
    if planned.is_empty() {
        return Err(invalid_query("no album tracks to publish"));
    }
    for (path, content) in &planned {
        let parent = path
            .parent()
            .ok_or_else(unavailable)?
            .canonicalize()
            .map_err(|_| unavailable())?;
        if !catalog.roots.iter().any(|root| {
            Path::new(root)
                .canonicalize()
                .is_ok_and(|root| parent.starts_with(root))
        }) || content.len() > 8 * 1024 * 1024
        {
            return Err(invalid_query(
                "playlist destination is outside the available library",
            ));
        }
    }
    for (path, _) in &planned {
        regular_target(path)?;
    }
    Ok(planned)
}
fn regular_target(path: &Path) -> Result<(), ApiError> {
    if let Ok(metadata) = std::fs::symlink_metadata(path)
        && (!metadata.is_file() || metadata.file_type().is_symlink())
    {
        return Err(error(
            StatusCode::CONFLICT,
            "playlist_write_failed",
            "library playlist destination is not a regular file",
        ));
    }
    Ok(())
}
pub(super) fn publish(planned: Vec<(PathBuf, String)>) -> Result<Vec<String>, ApiError> {
    let mut files = Vec::new();
    for (path, content) in planned {
        regular_target(&path)?;
        if !playlist::already_says(&path, &content) {
            playlist::write_atomic(&path, &content).map_err(|_| {
                error(
                    StatusCode::CONFLICT,
                    "playlist_write_failed",
                    "library playlist could not be published",
                )
            })?;
        }
        files.push(path.to_string_lossy().into_owned());
    }
    Ok(files)
}
