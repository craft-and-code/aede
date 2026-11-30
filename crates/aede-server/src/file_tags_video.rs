//! Stable album-relative video selections retain original-file authority and complete media verification.
use super::*;
use aede_core::booklets::AlbumSource;
pub(super) fn selected(catalog: &Catalog, reference: &str) -> Result<(Id, PathBuf), ApiError> {
    let (release, key) = reference
        .strip_prefix("video:")
        .and_then(|r| r.rsplit_once('#'))
        .ok_or_else(|| denied("invalid video reference"))?;
    if key.len() != 16 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(denied("invalid video selection"));
    }
    let entity = EntityRef::parse_token(release)
        .filter(|r| r.kind == EntityKind::Release)
        .ok_or_else(|| denied("choose a catalogue album"))?;
    let id = entity
        .resolve(catalog)
        .ok_or_else(|| denied("album unavailable"))?;
    let release = catalog
        .release(id)
        .ok_or_else(|| denied("album unavailable"))?;
    let path = AlbumSource::new(catalog, release)
        .and_then(|s| s.video_tag_path(key))
        .map_err(|_| denied("video changed or unavailable"))?;
    Ok((id, path))
}
pub(super) fn read(
    catalog: &Catalog,
    reference: &str,
    path: &Path,
    cached: bool,
) -> Result<Value, ApiError> {
    let (id, _) = selected(catalog, reference)?;
    let release = catalog
        .release(id)
        .ok_or_else(|| denied("album unavailable"))?;
    let cover = EntityRef::of(catalog, EntityKind::Release, id)
        .ok_or_else(|| denied("album unavailable"))?
        .to_token();
    let source = AlbumSource::new(catalog, release).map_err(|_| denied("album unavailable"))?;
    let key = reference
        .rsplit_once('#')
        .ok_or_else(|| denied("invalid video reference"))?
        .1;
    let video = source
        .videos()
        .map_err(|_| denied("video unavailable"))?
        .into_iter()
        .find(|v| v.selection_key == key)
        .ok_or_else(|| denied("video changed"))?;
    let (snapshot, read_only) = if cached {
        // Adjacent videos have discovery facts but no persisted file-tag cache.
        (cache::snapshot(None), None)
    } else {
        let (snapshot, reason) = tag_edit::video_snapshot(path).map_err(denied)?;
        (
            serde_json::to_value(snapshot).map_err(|_| denied("tag serialization failed"))?,
            reason,
        )
    };
    Ok(
        json!({"cached":cached,"reference":reference,"file_name":video.name,"snapshot":snapshot,"read_only":read_only,"cover_reference":cover,"album":crate::presentation::playback_album(catalog,release,&cover),"video":{"id":video.id,"selection_key":video.selection_key,"name":video.name,"bytes":video.bytes,"duration_ms":video.duration_ms,"mime":video.mime}}),
    )
}
