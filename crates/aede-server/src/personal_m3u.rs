//! Native private M3U publication, using canonical playlist rendering and storage.
use super::*;
#[path = "personal_m3u_artwork.rs"]
mod artwork;
#[path = "personal_m3u_files.rs"]
pub(super) mod files;
#[path = "personal_m3u_library.rs"]
mod library;
#[path = "personal_m3u_playback.rs"]
mod playback;

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/m3u", get(list).post(save))
        .route("/api/me/v1/m3u/:id", get(download))
        .route("/api/me/v1/m3u/:id/playback", get(playback::private))
        .merge(files::routes())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    release: Option<String>,
    tracks: Option<Vec<String>>,
    name: String,
    #[serde(default)]
    library: bool,
    library_scope: Option<String>,
    #[serde(default)]
    include_hidden: bool,
}
#[derive(Serialize)]
struct Published {
    id: String,
    name: String,
    filename: String,
    content: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    library_files: Vec<String>,
}
fn target_path(data_dir: &Path, owner: &str, id: &str) -> Result<PathBuf, ApiError> {
    if owner.is_empty()
        || !owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        || !id.starts_with("playlist-")
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(invalid_query("invalid private playlist identity"));
    }
    Ok(data_dir
        .join("playlists")
        .join(owner)
        .join(format!("{id}.m3u")))
}
fn published(catalog: &Catalog, playlist: &user::Playlist) -> Result<Published, ApiError> {
    let index = aede_core::playlist::selection::Index::new(catalog);
    let tracks = playlist
        .tracks
        .iter()
        .map(|reference| {
            index.reference(reference).ok_or_else(|| {
                error(
                    StatusCode::CONFLICT,
                    "playlist_changed",
                    "a stored track has no unique catalogued match",
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let content = aede_core::playlist::try_render(
        catalog,
        &tracks,
        None,
        aede_core::playlist::Style::Extended,
    )
    .map_err(|message| error(StatusCode::BAD_REQUEST, "m3u_refused", message))?;
    if content.len() > 8 * 1024 * 1024 {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "m3u_too_large",
            "playlist is too large",
        ));
    }
    Ok(Published {
        id: playlist.id.clone(),
        name: playlist.name.clone(),
        filename: format!("{}.m3u", playlist.id),
        content,
        library_files: Vec::new(),
    })
}
async fn save(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Published>, ApiError> {
    no_query(&request)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    let publication_admin = require_admin(&state, &request).map(|_| ());
    let input: Selection = json_body(request).await?;
    if input.library {
        publication_admin?;
    }
    let scope = match input.library_scope.as_deref() {
        None | Some("both") => aede_core::playlist::folders::PublicationScope::Both,
        Some("album") => aede_core::playlist::folders::PublicationScope::Album,
        Some("artist") => aede_core::playlist::folders::PublicationScope::Artist,
        _ => return Err(invalid_query("invalid library M3U scope")),
    };
    if input.library_scope.is_some() && !input.library {
        return Err(invalid_query("M3U scope requires library publication"));
    }
    validate_collection_name(&input.name)?;
    if input.library && input.release.is_none() {
        return Err(invalid_query("library publication requires an album"));
    }
    let data_dir = state.data_dir.clone();
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, mut data) = locked_personal(&state)?;
        owner.recheck(&state)?;
        let (album, mut tracks) =
            selection(&catalog, input.release.as_deref(), input.tracks.as_deref())?;
        let policy = user::AlbumSelection::new(&data, &owner.id);
        if !input.include_hidden {
            tracks.retain(|track| policy.includes(track, None));
        }
        if tracks.is_empty() {
            return Err(invalid_query(
                "all selected tracks are hidden for this account",
            ));
        }
        // Refuse unavailable destinations before persisting the owner's private export.
        let planned = if input.library {
            Some(library::plan(
                &catalog,
                album.ok_or_else(|| invalid_query("album required"))?,
                (!input.include_hidden).then_some(&policy),
                scope,
            )?)
        } else {
            None
        };
        let mut answer = save_selection(
            &catalog,
            &mut data,
            &data_dir,
            &owner.id,
            &input.name,
            tracks,
            || owner.recheck(&state),
        )?;
        if let Some(planned) = planned {
            owner.recheck(&state)?;
            answer.library_files = library::publish(planned)?;
        }
        owner.admit(&state, Json(answer))
    })?
    .await
    .map_err(|_| unavailable())?
}
fn selection(
    catalog: &Catalog,
    release: Option<&str>,
    tracks: Option<&[String]>,
) -> Result<(Option<Id>, Vec<EntityRef>), ApiError> {
    match (release, tracks) {
        (Some(token), None) if token.len() <= MAX_REFERENCE_BYTES => {
            let id = crate::catalog::filter_reference(catalog, token, EntityKind::Release)?;
            let tracks = catalog
                .release(id)
                .ok_or_else(unavailable)?
                .track_ids
                .iter()
                .map(|id| EntityRef::of(catalog, EntityKind::Track, *id).ok_or_else(unavailable))
                .collect::<Result<_, _>>()?;
            Ok((Some(id), tracks))
        }
        (None, Some(tracks)) if !tracks.is_empty() && tracks.len() <= 4096 => {
            let tracks = tracks
                .iter()
                .map(|token| {
                    if token.len() > MAX_REFERENCE_BYTES {
                        return Err(invalid_query("track reference too long"));
                    }
                    let id = crate::catalog::filter_reference(catalog, token, EntityKind::Track)?;
                    EntityRef::of(catalog, EntityKind::Track, id).ok_or_else(unavailable)
                })
                .collect::<Result<_, _>>()?;
            Ok((None, tracks))
        }
        _ => Err(invalid_query(
            "select exactly one album or a nonempty ordered track list",
        )),
    }
}
// Repeated explicit saves restore the same retained selection instead of consuming playlist slots.
fn save_selection(
    catalog: &Catalog,
    data: &mut UserData,
    data_dir: &Path,
    owner: &str,
    name: &str,
    tracks: Vec<EntityRef>,
    confirm: impl Fn() -> Result<(), ApiError>,
) -> Result<Published, ApiError> {
    let retained = data
        .playlists
        .iter()
        .filter(|p| p.owner == owner && p.name == name && p.tracks == tracks)
        .max_by_key(|playlist| playlist.created_at)
        .map(|p| p.id.clone());
    let existing = retained.is_some();
    let id = match retained {
        Some(id) => id,
        None => data
            .create_playlist(owner, name, tracks, clock::now_seconds())
            .map_err(|message| error(StatusCode::BAD_REQUEST, "playlist_refused", message))?,
    };
    let answer = published(catalog, data.playlist(owner, &id).ok_or_else(unavailable)?)?;
    let path = target_path(data_dir, owner, &id)?;
    confirm()?;
    let folder = path.parent().ok_or_else(unavailable)?;
    std::fs::create_dir_all(folder).map_err(|_| unavailable())?;
    if !std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        return Err(unavailable());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| unavailable())?;
    }
    let created =
        store::write_new_atomic(&path, answer.content.as_bytes()).map_err(|_| unavailable())?;
    if !created {
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| unavailable())?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() != answer.content.len() as u64
            || {
                use std::io::Read;
                let mut held = Vec::new();
                std::fs::File::open(&path)
                    .map_err(|_| unavailable())?
                    .take(8 * 1024 * 1024 + 1)
                    .read_to_end(&mut held)
                    .map_err(|_| unavailable())?;
                held != answer.content.as_bytes()
            }
        {
            return Err(error(
                StatusCode::CONFLICT,
                "playlist_exists",
                "existing playlist file differs; it has not been overwritten",
            ));
        }
    }
    if !existing {
        let saved = confirm().and_then(|_| {
            user::save(data, &user::user_path(data_dir)).map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "store_error",
                    "private playlist could not be saved",
                )
            })
        });
        if let Err(failure) = saved {
            if created && let Err(cleanup) = std::fs::remove_file(path) {
                eprintln!("API unregistered private playlist cleanup failed: {cleanup}");
            }
            return Err(failure);
        }
    }
    Ok(answer)
}
async fn list(
    State(state): State<ApiState>,
    input: Result<Query<files::Parameters>, QueryRejection>,
    request: Request,
) -> Result<Json<Page<Summary>>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    let include_artwork = query.artwork.unwrap_or(false);
    let (offset, limit, q) = files::parameters(query)?;
    if include_artwork && limit > 50 {
        return Err(invalid_query("artwork pages are limited to 50 M3U files"));
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let supervised = crate::parental::supervised(&state);
        let indexed_scanned_at = if !include_artwork && !supervised {
            runtime::sqlite_page(&state, |reader| Ok(reader.scanned_at))?
        } else {
            None
        };
        let (_guard, data, catalog, scanned_at) = if let Some(scanned_at) = indexed_scanned_at {
            // Grouping only compares saved selections. Reconciliation cannot
            // merge distinct track identities within an owner.
            (guard, read_personal(&state.data_dir)?, None, scanned_at)
        } else {
            let (guard, catalog, data) = load_locked_personal(&state, guard)?;
            let scanned_at = catalog.scanned_at;
            (guard, data, Some(catalog), scanned_at)
        };
        let q = q.as_deref().and_then(text::SearchText::new);
        let own = unique_summaries(&data, &owner.id)
            .into_iter()
            .filter(|row| {
                !supervised
                    || catalog.as_ref().is_some_and(|catalog| {
                        data.playlist(&owner.id, &row.id).is_some_and(|playlist| {
                            playlist
                                .tracks
                                .iter()
                                .all(|track| track.resolve(catalog).is_some())
                        })
                    })
            })
            .filter(|row| q.as_ref().is_none_or(|q| q.occurs_in(&row.name)))
            .collect::<Vec<_>>();
        let artwork_catalog = catalog.as_ref().filter(|_| include_artwork);
        let index = artwork_catalog.map(aede_core::playlist::selection::Index::new);
        let items = own
            .iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .map(|mut row| {
                if let Some((index, catalog)) = index.as_ref().zip(artwork_catalog) {
                    row.artwork = data.playlist(&owner.id, &row.id).and_then(|playlist| {
                        let tracks = playlist
                            .tracks
                            .iter()
                            .map(|reference| index.reference(reference))
                            .collect::<Option<Vec<_>>>()?;
                        artwork::for_tracks(catalog, &tracks)
                    });
                }
                row
            })
            .collect();
        owner.admit(
            &state,
            Json(Page::new(items, own.len(), offset, limit, scanned_at)),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}
#[derive(Clone, Serialize)]
struct Summary {
    id: String,
    name: String,
    track_count: usize,
    duplicates: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork: Option<artwork::Artwork>,
}
// Legacy repeated saves remain stored; only exact ordered selections with the same name share one row.
fn unique_summaries(data: &UserData, owner: &str) -> Vec<Summary> {
    let mut rows: Vec<Summary> = Vec::new();
    let mut keys = BTreeMap::new();
    let mut newest: Vec<_> = data
        .playlists
        .iter()
        .rev()
        .filter(|p| p.owner == owner)
        .collect();
    newest.sort_by_key(|playlist| std::cmp::Reverse(playlist.created_at));
    for playlist in newest {
        let key = (
            playlist.name.clone(),
            playlist
                .tracks
                .iter()
                .map(EntityRef::to_token)
                .collect::<Vec<_>>(),
        );
        if let Some(index) = keys.get(&key).copied() {
            let row: &mut Summary = &mut rows[index];
            row.duplicates += 1;
        } else {
            keys.insert(key, rows.len());
            rows.push(Summary {
                id: playlist.id.clone(),
                name: playlist.name.clone(),
                track_count: playlist.tracks.len(),
                duplicates: 1,
                artwork: None,
            });
        }
    }
    rows
}
async fn download(
    State(state): State<ApiState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    request: Request,
) -> Result<Json<Published>, ApiError> {
    no_query(&request)?;
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let data_dir = state.data_dir.clone();
    target_path(&data_dir, &owner.id, &id)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal_read(&state)?;
        owner.recheck(&state)?;
        let playlist = data.playlist(&owner.id, &id).ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "playlist_not_found",
                "no private playlist has this identity",
            )
        })?;
        owner.admit(&state, Json(published(&catalog, playlist)?))
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_m3u_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "personal_m3u_visibility_tests.rs"]
mod visibility_tests;
