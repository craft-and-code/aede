//! Separate archive cache for unowned release groups; music folders are never targets.
use crate::subsonic::artwork::{Source, read_image};
use aede_core::coverart::{self, RenderedImage, Size};
use aede_core::json::Json;
use std::path::{Path, PathBuf};

pub(super) fn valid_group(group: &str) -> bool {
    aede_core::musicbrainz::valid_id(group)
}
fn folder(data: &Path, group: &str) -> Result<PathBuf, String> {
    if !valid_group(group) {
        return Err("invalid release-group UUID".into());
    }
    let root = data.join("missing-coverartarchive");
    let target = root.join(group.to_ascii_lowercase());
    for directory in [&root, &target] {
        match std::fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err("unavailable archive cache directory".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(target.clone()),
            Err(_) => return Err("unreadable archive cache directory".into()),
        }
    }
    Ok(target)
}
pub(super) fn cached(data: &Path, group: &str) -> Result<Option<RenderedImage>, String> {
    let folder = folder(data, group)?;
    let mut failure = None;
    for extension in ["jpg", "png"] {
        let path = folder.join(format!("cover.{extension}"));
        match std::fs::symlink_metadata(&path) {
            Ok(_) => match read_image(
                Source {
                    path,
                    folder: folder.clone(),
                },
                Some(512),
            ) {
                Ok(image) => return Ok(Some(image)),
                Err(_) => {
                    failure.get_or_insert("invalid cached archive image");
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                failure.get_or_insert("unreadable cached archive image");
            }
        }
    }
    failure.map_or(Ok(None), |message| Err(message.into()))
}
enum ImageRequestError {
    Unusable(String),
    Request(String),
}
type ImageResponse = Result<Option<Vec<u8>>, ImageRequestError>;

trait Archive {
    fn direct_front(&mut self, _group: &str, _size: Size) -> ImageResponse {
        Ok(None)
    }
    fn index(&mut self, group: &str) -> Result<Option<Json>, String>;
    fn image(&mut self, url: &str) -> ImageResponse;
}
fn archive_image(url: &str) -> bool {
    // Only archive-selected HTTPS media authorities are accepted, never client URLs.
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    (host == "coverartarchive.org" || host == "archive.org" || host.ends_with(".archive.org"))
        && !host.contains(['@', ':', '?', '#'])
        && !path.is_empty()
}
fn obtain(
    data: &Path,
    group: &str,
    archive: &mut dyn Archive,
) -> Result<Option<RenderedImage>, String> {
    if let Some(image) = cached(data, group)? {
        return Ok(Some(image));
    }
    let mut invalid_front = None;
    for size in [Size::Thumbnail(500), Size::Original] {
        match archive.direct_front(group, size) {
            Ok(Some(bytes)) => match coverart::render_image(&bytes, Some(512)) {
                Ok(rendered) => return publish(data, group, &bytes, rendered).map(Some),
                Err(error) => invalid_front = Some(error),
            },
            Ok(None) => {}
            Err(ImageRequestError::Unusable(error)) => invalid_front = Some(error),
            Err(ImageRequestError::Request(error)) => return Err(error),
        }
    }

    let Some(index) = archive.index(group)? else {
        return invalid_front.map_or(Ok(None), Err);
    };
    coverart::validate_index(&index)?;
    let fronts = coverart::front_variants(&index, Size::Thumbnail(500));
    if fronts.is_empty() {
        return invalid_front.map_or(Ok(None), Err);
    }
    let https = |url: String| {
        url.strip_prefix("http://")
            .map(|rest| format!("https://{rest}"))
            .unwrap_or(url)
    };
    let mut attempted = std::collections::BTreeSet::new();
    for front in fronts {
        let candidate = https(front.url);
        if !attempted.insert(candidate.clone()) {
            continue;
        }
        let response = if archive_image(&candidate) {
            archive.image(&candidate)
        } else {
            Err(ImageRequestError::Unusable(
                "unsupported archive image authority".into(),
            ))
        };
        let bytes = match response {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                invalid_front.get_or_insert_with(|| "archive index image no longer exists".into());
                continue;
            }
            Err(ImageRequestError::Unusable(error)) => {
                invalid_front = Some(error);
                continue;
            }
            Err(ImageRequestError::Request(error)) => return Err(error),
        };
        match coverart::render_image(&bytes, Some(512)) {
            Ok(rendered) => return publish(data, group, &bytes, rendered).map(Some),
            Err(error) => invalid_front = Some(error),
        }
    }
    Err(invalid_front.unwrap_or_else(|| "archive index image is unavailable".into()))
}

fn publish(
    data: &Path,
    group: &str,
    bytes: &[u8],
    rendered: RenderedImage,
) -> Result<RenderedImage, String> {
    let target = folder(data, group)?;
    std::fs::create_dir_all(&target).map_err(|_| "archive cache cannot be created")?;
    folder(data, group)?;
    coverart::write_beside(&target, bytes)?;
    Ok(rendered)
}
#[derive(Default)]
struct Network {
    #[cfg(feature = "fetch")]
    client: Option<aede_core::http::Client>,
    absent: std::collections::BTreeMap<String, u64>,
}
impl Network {
    fn recently_absent(&self, group: &str, now: u64) -> bool {
        self.absent
            .get(aede_core::musicbrainz::id_key(group).as_ref())
            .is_some_and(|until| *until > now)
    }

    fn remember_absence(&mut self, group: &str, now: u64) {
        self.absent.retain(|_, until| *until > now);
        if self.absent.len() < 4096 {
            self.absent.insert(
                aede_core::musicbrainz::id_key(group).into_owned(),
                now.saturating_add(86_400),
            );
        }
    }

    #[cfg(feature = "fetch")]
    fn client(&mut self) -> &mut aede_core::http::Client {
        self.client.get_or_insert_with(|| {
            aede_core::http::Client::new(
                aede_core::http::Client::identify(
                    "aede",
                    env!("CARGO_PKG_VERSION"),
                    env!("CARGO_PKG_REPOSITORY"),
                ),
                std::time::Duration::from_secs(1),
            )
        })
    }
}

#[cfg(feature = "fetch")]
fn image_response(response: Result<Vec<u8>, aede_core::http::Error>) -> ImageResponse {
    use aede_core::http::Error;
    match response {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Error::Status(404 | 410)) => Ok(None),
        Err(error @ Error::BodyTooLarge(_)) => Err(ImageRequestError::Unusable(error.to_string())),
        Err(error) => Err(ImageRequestError::Request(error.to_string())),
    }
}

impl Archive for Network {
    fn direct_front(&mut self, group: &str, size: Size) -> ImageResponse {
        #[cfg(feature = "fetch")]
        {
            let suffix = match size {
                Size::Thumbnail(width) => format!("/front-{width}"),
                Size::Original => "/front".to_owned(),
            };
            let url = format!("{}{suffix}", coverart::index_url(group));
            match self.client().get_bytes(&url) {
                Err(aede_core::http::Error::Status(500)) if matches!(size, Size::Thumbnail(_)) => {
                    Ok(None)
                }
                response => image_response(response),
            }
        }
        #[cfg(not(feature = "fetch"))]
        {
            let _ = (group, size);
            Err(ImageRequestError::Request(
                "archive fetching is disabled in this build".into(),
            ))
        }
    }

    fn index(&mut self, group: &str) -> Result<Option<Json>, String> {
        #[cfg(feature = "fetch")]
        {
            let client = self.client();
            match client.get_json(&coverart::index_url(group)) {
                Ok(value) => Ok(Some(value)),
                Err(aede_core::http::Error::Status(404)) => Ok(None),
                Err(error) => Err(error.to_string()),
            }
        }
        #[cfg(not(feature = "fetch"))]
        {
            let _ = group;
            Err("archive fetching is disabled in this build".into())
        }
    }
    fn image(&mut self, url: &str) -> ImageResponse {
        #[cfg(feature = "fetch")]
        {
            image_response(self.client().get_bytes(url))
        }
        #[cfg(not(feature = "fetch"))]
        {
            let _ = url;
            Err(ImageRequestError::Request(
                "archive fetching is disabled in this build".into(),
            ))
        }
    }
}
/// One rate-limited client per server; the caller also holds a bounded worker permit.
#[derive(Default)]
pub(super) struct CoverService(std::sync::Mutex<Network>);
impl CoverService {
    pub(super) fn fetch(&self, data: &Path, group: &str) -> Result<Option<RenderedImage>, String> {
        if let Some(image) = cached(data, group)? {
            return Ok(Some(image));
        }
        let mut network = self
            .0
            .try_lock()
            .map_err(|_| "archive downloading is busy; retry later")?;
        let now = aede_core::clock::now_seconds();
        if network.recently_absent(group, now) {
            return Ok(None);
        }
        let result = obtain(data, group, &mut *network)?;
        if result.is_none() {
            network.remember_absence(group, now);
        }
        Ok(result)
    }
}
#[cfg(test)]
#[path = "missing_cover_cache_tests.rs"]
mod tests;
