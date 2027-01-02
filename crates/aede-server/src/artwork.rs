//! Native bearer artwork uses the same bounded descriptor checks as Subsonic.
use super::*;
use crate::subsonic::artwork::{Source, available, candidate, read_image};
use aede_core::coverart::{self, Kind};

pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/artwork", get(read))
        .route("/api/admin/v1/artist-artwork", post(import::update))
        .route("/api/v1/artwork/missing", get(report::read))
}

#[path = "artist_artwork_import.rs"]
pub(super) mod import;

#[path = "artwork_report.rs"]
mod report;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    #[serde(rename = "ref")]
    reference: String,
    kind: String,
    size: Option<u32>,
}

pub(super) fn is_spectrum_preview(uri: &axum::http::Uri) -> bool {
    Query::<Parameters>::try_from_uri(uri)
        .is_ok_and(|Query(parameters)| parameters.kind == "spectrum-preview")
}

pub(super) fn artist_folder(catalog: &Catalog, id: Id, data_dir: &Path) -> Option<PathBuf> {
    let artist = catalog.artist(id)?;
    let releases: Vec<_> = catalog
        .releases
        .iter()
        .filter(|release| release.album_artist_id == Some(id))
        .collect();
    let mbid = artist.mbid.as_deref().filter(|value| {
        value.len() == 36
            && value.bytes().enumerate().all(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    });
    if let Some(folder) = coverart::shared_artist_folder(&releases)
        && !catalog
            .roots
            .iter()
            .any(|root| root == folder.to_string_lossy().as_ref())
    {
        return Some(folder);
    }
    mbid.and_then(|mbid| coverart::artist_destination(catalog, &releases, data_dir, mbid))
}

/// Shared artwork can be stored under a confirmed provider ID even when local
/// tags have no MBID or still use a verified merged alias. Keep existing local
/// images first, and retain both confirmed cache locations after retagging.
pub(super) fn artist_folders(
    catalog: &Catalog,
    sources: &aede_core::sources::Sources,
    id: Id,
    data_dir: &Path,
) -> Vec<PathBuf> {
    let mut folders: Vec<_> = artist_folder(catalog, id, data_dir).into_iter().collect();
    for folder in coverart::artist_source_folders(catalog, sources, id, data_dir) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// An existing `folder.jpg` in the folder named after this artist. It answers last: a picture
/// saved as `artist.jpg`, or imported on purpose, says explicitly what it shows.
pub(super) fn folder_portrait(catalog: &Catalog, id: Id) -> Option<Source> {
    let artist = catalog.artist(id)?;
    let releases: Vec<_> = catalog
        .releases
        .iter()
        .filter(|release| release.album_artist_id == Some(id))
        .collect();
    let folder = coverart::named_artist_folder(catalog, &artist.name, &releases)?;
    // An album filed directly under that name owns the picture as its cover.
    if releases
        .iter()
        .any(|release| Path::new(&release.folder) == folder)
    {
        return None;
    }
    let canonical = folder.canonicalize().ok()?;
    if !catalog
        .roots
        .iter()
        .filter_map(|root| Path::new(root).canonicalize().ok())
        .any(|root| canonical != root && canonical.starts_with(root))
    {
        return None;
    }
    let mut pictures: Vec<_> = std::fs::read_dir(&folder)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            let part = |part: Option<&std::ffi::OsStr>| {
                part.and_then(|part| part.to_str())
                    .map(str::to_ascii_lowercase)
            };
            part(path.file_stem()).as_deref() == Some("folder")
                && matches!(
                    part(path.extension()).as_deref(),
                    Some("jpg" | "jpeg" | "png")
                )
        })
        .collect();
    pictures.sort();
    pictures.into_iter().find_map(|path| {
        let source = Source {
            path,
            folder: folder.clone(),
        };
        available(&source).then_some(source)
    })
}

pub(super) fn beside(folder: PathBuf, kind: Kind) -> Option<Source> {
    ["jpg", "png"]
        .into_iter()
        .map(|format| folder.join(coverart::image_name(kind, format, 0, 1)))
        .find_map(|path| {
            let source = Source {
                path,
                folder: folder.clone(),
            };
            available(&source).then_some(source)
        })
}

/// Match the explicit label-enrichment destinations without trusting name-only source claims.
pub(super) fn label_logo(
    catalog: &Catalog,
    sources: &aede_core::sources::Sources,
    id: Id,
    data_dir: &Path,
) -> Option<Source> {
    use aede_core::sources::LabelIdentityResolution;
    let label = catalog.label(id)?;
    let sourced = match sources.label_identity(catalog, id) {
        Some(
            LabelIdentityResolution::Confirmed { mbid, .. }
            | LabelIdentityResolution::Agrees { mbid, .. }
            | LabelIdentityResolution::Accepted { mbid, .. },
        ) => Some(mbid),
        _ => None,
    };
    [label.mbid.as_deref(), sourced.as_deref()]
        .into_iter()
        .flatten()
        .filter(|mbid| aede_core::musicbrainz::valid_id(mbid))
        .filter_map(|mbid| coverart::asset_destination(data_dir, EntityKind::Label, mbid))
        .find_map(|folder| beside(folder, Kind::Logo))
}

pub(super) fn has_label_logo(
    catalog: &Catalog,
    sources: &aede_core::sources::Sources,
    id: Id,
    data_dir: &Path,
) -> bool {
    catalog.label(id).is_some_and(|label| {
        aede_core::label_logo::origin(data_dir, &label.key).is_some()
            || label_logo(catalog, sources, id, data_dir).is_some()
    })
}

/// A cover beside the music, or the picture carried by one of the release's files.
enum Cover {
    Beside(Source),
    Inside(Box<playback_api::TrackSource>),
}

/// A catalogued sidecar is the chosen cover, even while it is missing from the disk.
/// The tags answer only for a release that has none.
fn cover(catalog: &Catalog, release: &aede_core::model::Release) -> Option<Cover> {
    if release.cover_path.is_some() {
        return candidate(release).map(Cover::Beside);
    }
    let track = catalog.embedded_cover_track(release)?;
    let reference = EntityRef::of(catalog, EntityKind::Track, track.id)?;
    playback_api::source_from_catalog(catalog, &reference)
        .ok()
        .map(|source| Cover::Inside(Box::new(source)))
}

/// Availability from the catalogue and the sidecar's presence; no audio file is opened.
pub(super) fn release_cover(catalog: &Catalog, release: &aede_core::model::Release) -> bool {
    match cover(catalog, release) {
        Some(Cover::Beside(source)) => available(&source),
        Some(Cover::Inside(_)) => true,
        None => false,
    }
}

/// Read the front picture from an unchanged catalogued file, for this response only.
fn read_embedded(
    source: &playback_api::TrackSource,
    size: Option<u32>,
) -> Result<coverart::RenderedImage, ()> {
    playback_api::validate_source(source).map_err(|_| ())?;
    let bytes = aede_core::artwork::embedded(&source.path)
        .map_err(|_| ())?
        .ok_or(())?;
    let rendered = coverart::render_image(&bytes, size).map_err(|_| ())?;
    playback_api::validate_source(source).map_err(|_| ())?;
    Ok(rendered)
}

fn select(catalog: &Catalog, state: &ApiState, parameters: &Parameters) -> Result<Cover, ApiError> {
    let data_dir = &state.data_dir;
    let entity = EntityRef::parse_token(&parameters.reference)
        .ok_or_else(|| invalid_query("invalid artwork reference"))?;
    let id = entity.resolve(catalog).ok_or_else(unavailable)?;
    let selected = match (entity.kind, parameters.kind.as_str()) {
        (EntityKind::Release, "cover") => {
            return catalog
                .release(id)
                .and_then(|release| cover(catalog, release))
                .ok_or_else(no_artwork);
        }
        (EntityKind::Label, "logo") => {
            let sources = crate::inspection::held_sources(state)?;
            label_logo(catalog, &sources, id, data_dir)
        }
        (EntityKind::Artist, "banner" | "background" | "portrait" | "logo") => {
            let kind = match parameters.kind.as_str() {
                "banner" => Kind::Banner,
                "background" => Kind::Background,
                "logo" => Kind::Logo,
                _ => Kind::Artist,
            };
            // Ordinary sidecars need no source-store read. On a cache miss,
            // use the same trusted provider identities as the availability view.
            if let Some(source) =
                artist_folder(catalog, id, data_dir).and_then(|folder| beside(folder, kind))
            {
                Some(source)
            } else {
                let sources = crate::inspection::held_sources(state)?;
                artist_folders(catalog, &sources, id, data_dir)
                    .into_iter()
                    .find_map(|folder| beside(folder, kind))
                    .or_else(|| {
                        matches!(kind, Kind::Artist)
                            .then(|| folder_portrait(catalog, id))
                            .flatten()
                    })
            }
        }
        (EntityKind::Track, "spectrum") => catalog
            .track(id)
            .filter(|track| track.sacd.is_none())
            .and_then(|track| catalog.file(track.file_id))
            .and_then(|file| {
                let audio = PathBuf::from(&file.path);
                let folder = audio.parent()?.to_path_buf();
                Some(Source {
                    path: aede_core::spectrum::picture_for(&audio),
                    folder,
                })
            }),
        _ => return Err(invalid_query("unsupported artwork kind for this entity")),
    };
    selected.map(Cover::Beside).ok_or_else(no_artwork)
}

fn no_artwork() -> ApiError {
    error(
        StatusCode::NOT_FOUND,
        "artwork_unavailable",
        "no local artwork is available",
    )
}

async fn read(
    State(state): State<ApiState>,
    query: Result<Query<Parameters>, QueryRejection>,
    request: Request,
) -> Result<Response, ApiError> {
    let Query(parameters) = query.map_err(|failure| invalid_query(failure.body_text()))?;
    if parameters.reference.len() > MAX_REFERENCE_BYTES
        || parameters.size.is_some_and(|size| size == 0 || size > 2048)
    {
        return Err(invalid_query("invalid artwork reference or size"));
    }
    let identity = auth::SocketIdentity {
        session: request.extensions().get::<auth::Principal>().cloned(),
        administrative: request
            .extensions()
            .get::<auth::AdministrativeAccess>()
            .is_some(),
    };
    let transfer = state
        .artwork_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            error(
                StatusCode::TOO_MANY_REQUESTS,
                "artwork_busy",
                "artwork transfers are busy",
            )
        })?;
    if parameters.kind == "spectrum-preview" {
        if parameters.size.is_some() {
            return Err(invalid_query("the spectrum preview has fixed geometry"));
        }
        let (rendered, transfer) = waveform::inspect(
            state,
            identity,
            &parameters.reference,
            move |_, source, _| {
                let start = std::time::Instant::now();
                let expired = || start.elapsed() >= Duration::from_secs(25);
                let bytes = aede_core::spectrum::preview(
                    &source.path,
                    source.sacd,
                    source.image_member.as_ref(),
                    &expired,
                )
                .map_err(|_| {
                    error(
                        StatusCode::CONFLICT,
                        "artwork_changed",
                        "spectrum preview unavailable",
                    )
                })?;
                Ok((
                    coverart::RenderedImage {
                        bytes,
                        format: "png",
                    },
                    transfer,
                ))
            },
        )
        .await?;
        return response(rendered, transfer);
    }
    let indexed =
        EntityRef::parse_token(&parameters.reference).filter(|reference| match reference.kind {
            EntityKind::Release => parameters.kind == "cover",
            EntityKind::Artist => matches!(
                parameters.kind.as_str(),
                "banner" | "background" | "portrait" | "logo"
            ),
            EntityKind::Label => parameters.kind == "logo",
            _ => false,
        });
    if indexed.is_none() {
        runtime::ensure_graph(&state).await?;
    }
    // Image reads and resizing already have bounded transfer admission. Holding
    // a general inspection slot here lets visible thumbnails delay catalogue pages.
    let (rendered, transfer) = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::task::spawn_blocking(move || {
            let state = &state;
            let projected = indexed
                .as_ref()
                .map(|reference| {
                    runtime::sqlite_page(state, |reader| {
                        match reference.kind {
                            EntityKind::Release => reader.release_artwork(&reference.key),
                            EntityKind::Artist => reader.artist_artwork(&reference.key),
                            EntityKind::Label => reader.label_metadata(&reference.key),
                            _ => unreachable!("only indexed artwork entities"),
                        }
                        .map_err(runtime::sqlite_read_failed)
                    })
                })
                .transpose()?
                .flatten();
            let guard = projected.is_none().then(|| state.catalog.blocking_read());
            let catalog = projected
                .as_ref()
                .or_else(|| guard.as_ref().and_then(|graph| graph.as_ref()))
                .ok_or_else(unavailable)?;
            let rendered = if parameters.kind == "contributor-portrait" {
                let reference = EntityRef::parse_token(&parameters.reference)
                    .ok_or_else(|| invalid_query("invalid artwork reference"))?;
                contributor_portraits::read(state, catalog, &reference, parameters.size)?
            } else {
                let retained = indexed
                    .as_ref()
                    .filter(|_| parameters.kind == "logo")
                    .and_then(|reference| {
                        EntityRef::of(catalog, reference.kind, reference.resolve(catalog)?)
                    })
                    .filter(|reference| {
                        aede_core::label_logo::retained_origin(
                            &state.data_dir,
                            reference.kind,
                            &reference.key,
                        )
                        .is_some()
                    });
                let image = if let Some(reference) = retained {
                    drop(guard);
                    aede_core::label_logo::retained_image(
                        &state.data_dir,
                        reference.kind,
                        &reference.key,
                        parameters.size,
                    )
                    .map_err(|_| ())
                } else {
                    let source = select(catalog, state, &parameters)?;
                    drop(guard);
                    match source {
                        Cover::Beside(source) => {
                            read_image(source, parameters.size).map_err(|_| ())
                        }
                        Cover::Inside(source) => read_embedded(&source, parameters.size),
                    }
                };
                image.map_err(|_| {
                    error(
                        StatusCode::CONFLICT,
                        "artwork_changed",
                        "artwork is unavailable, unsupported or changed",
                    )
                })?
            };
            auth::confirm_access(state, &identity)?;
            // Cancellation/timeout drops the HTTP waiter, not this blocking
            // work. Keep both its transfer slot and its eventual response
            // bytes covered until the real worker or consumer releases them.
            Ok((rendered, transfer))
        }),
    )
    .await
    .map_err(|_| {
        error(
            StatusCode::REQUEST_TIMEOUT,
            "artwork_timeout",
            "artwork rendering did not finish",
        )
    })?
    .map_err(|failure| {
        eprintln!("API artwork rendering failed: {failure}");
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "artwork_failed",
            "artwork rendering could not finish",
        )
    })??;
    response(rendered, transfer)
}

fn response(
    rendered: coverart::RenderedImage,
    transfer: tokio::sync::OwnedSemaphorePermit,
) -> Result<Response, ApiError> {
    let mime = if rendered.format == "jpg" {
        "image/jpeg"
    } else {
        "image/png"
    };
    // Keep the transfer admission permit until the response bytes are consumed.
    let bytes = hyper::body::Bytes::from(rendered.bytes);
    let length = bytes.len();
    let body = ArtworkBody {
        bytes: Some(bytes),
        _transfer: transfer,
    };
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_LENGTH, length)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(axum::body::Body::new(body))
        .map_err(|_| unavailable())
}

struct ArtworkBody {
    bytes: Option<hyper::body::Bytes>,
    _transfer: tokio::sync::OwnedSemaphorePermit,
}
impl hyper::body::Body for ArtworkBody {
    type Data = hyper::body::Bytes;
    type Error = std::convert::Infallible;
    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        std::task::Poll::Ready(
            self.bytes
                .take()
                .map(|bytes| Ok(hyper::body::Frame::data(bytes))),
        )
    }
    fn is_end_stream(&self) -> bool {
        self.bytes.is_none()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        hyper::body::SizeHint::with_exact(self.bytes.as_ref().map_or(0, |bytes| bytes.len() as u64))
    }
}

#[cfg(test)]
#[path = "artwork_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "label_logo_tests.rs"]
mod label_logo_tests;
