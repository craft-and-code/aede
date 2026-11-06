//! Raster image inventory derived from an exact artist and the shared folder admission.
use super::*;
use std::collections::VecDeque;
use std::time::Instant;

const MAX_IMAGES: usize = 200;
const MAX_PAGES: usize = 256;
const MAX_DEPTH: usize = 8;
const MAX_BYTES: u64 = 8 * 1024 * 1024;

fn spectrogram_folder(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        aede_core::spectrum::FOLDER
            | "spectrogram"
            | "spectrogramme"
            | "spectrogrammes"
            | "spectre"
            | "spectres"
            | "spectrum"
            | "spectra"
    )
}

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/folders/artist-images", get(read))
}

fn starting_folders(catalog: &Catalog, artist: Id, folders: &folders::Scope) -> BTreeSet<PathBuf> {
    let albums: Vec<_> = catalog
        .releases
        .iter()
        .filter(|album| album.album_artist_id == Some(artist))
        .collect();
    if let Some(parent) = aede_core::coverart::shared_artist_folder(&albums)
        && !albums.iter().any(|album| {
            Path::new(&album.folder)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(spectrogram_folder)
        })
        && !folders.is_watched_root(&parent)
        && folders
            .selector_for_path(&parent)
            .is_ok_and(|selector| selector.is_some())
        && !catalog.releases.iter().any(|album| {
            album.album_artist_id != Some(artist) && Path::new(&album.folder).starts_with(&parent)
        })
    {
        return BTreeSet::from([parent]);
    }
    albums
        .into_iter()
        .map(|album| PathBuf::from(&album.folder))
        .collect()
}

fn other_album_paths(
    catalog: &Catalog,
    artist: Id,
    roots: &BTreeSet<PathBuf>,
) -> BTreeSet<PathBuf> {
    catalog
        .releases
        .iter()
        .filter(|album| album.album_artist_id != Some(artist))
        .map(|album| Path::new(&album.folder))
        .filter(|folder| roots.iter().any(|root| folder.starts_with(root)))
        .map(Path::to_path_buf)
        .collect()
}

fn collect(
    folders: &folders::Scope,
    paths: BTreeSet<PathBuf>,
    excluded_albums: &BTreeSet<PathBuf>,
) -> (Vec<folders::Entry>, bool) {
    let excluded: BTreeSet<_> = excluded_albums
        .iter()
        .filter_map(|path| {
            folders
                .selector_for_path(path)
                .ok()
                .flatten()
                .map(|(id, _)| id)
        })
        .collect();
    let mut queue = VecDeque::new();
    let mut partial = false;
    for path in paths {
        match folders.selector_for_path(&path) {
            Ok(Some((id, _))) => match folders.resolve(&id) {
                Ok(target) if target.directory && target.path != target.root => {
                    queue.push_back((id, 0))
                }
                _ => partial = true,
            },
            _ => partial = true,
        }
    }
    let mut seen = BTreeSet::new();
    let mut images = Vec::new();
    let started = Instant::now();
    let mut pages = 0;
    while let Some((id, depth)) = queue.pop_front() {
        if excluded.contains(&id) || !seen.insert(id.clone()) {
            continue;
        }
        let mut cursor = None;
        loop {
            if pages == MAX_PAGES || started.elapsed() >= Duration::from_secs(3) {
                return (images, true);
            }
            pages += 1;
            let Ok(page) = folders.list(&id, cursor.as_deref()) else {
                partial = true;
                break;
            };
            for entry in page.entries.into_iter().filter(|entry| !entry.hidden) {
                match entry.kind.as_str() {
                    "directory" if spectrogram_folder(&entry.location.name) => {}
                    "directory" if depth < MAX_DEPTH && entry.readable != Some(false) => {
                        queue.push_back((entry.location.id, depth + 1));
                    }
                    "directory" => partial = true,
                    "image"
                        if entry
                            .size
                            .is_some_and(|size| (1..=MAX_BYTES).contains(&size)) =>
                    {
                        if images.len() == MAX_IMAGES {
                            return (images, true);
                        }
                        images.push(entry);
                    }
                    "image" => partial = true,
                    _ => {}
                }
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    (images, partial)
}

async fn read(
    State(state): State<ApiState>,
    query: Result<Query<RefQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let artist = reference(parsed_query(query)?)?;
    if artist.kind != EntityKind::Artist {
        return Err(invalid_reference("provide an artist reference"));
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let (scope, folders) = capture(&state)?;
        let (paths, excluded) = {
            let catalog = state.catalog.blocking_read();
            let catalog = catalog.as_ref().ok_or_else(unavailable)?;
            let id = artist.resolve(catalog).ok_or_else(unavailable)?;
            let paths = starting_folders(catalog, id, &folders);
            let excluded = other_album_paths(catalog, id, &paths);
            (paths, excluded)
        };
        let (entries, partial) = collect(&folders, paths, &excluded);
        folders.confirm().map_err(failure)?;
        scope.confirm(&state, &owner)?;
        owner.admit(
            &state,
            Json(json!({"reference": artist.to_token(), "entries": entries, "partial": partial})),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_artist_images_tests.rs"]
mod tests;
