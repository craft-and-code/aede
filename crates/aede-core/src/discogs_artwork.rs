//! Explicit, authenticated preview of an exact Discogs label's primary artwork.
use super::*;
use crate::{coverart, http};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_PREVIEW_BYTES: usize = 192 * 1024;
const MAX_IMAGE_SOURCES: usize = 4;

/// Safe failure categories, without provider response bodies or credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelImageError {
    /// The label API refused access with HTTP 401 or 403.
    Authentication,
    /// The service, response or image could not be used.
    Unavailable,
}

fn label_lookup_error(error: http::Error) -> LabelImageError {
    match error {
        http::Error::Status(401 | 403) => LabelImageError::Authentication,
        _ => LabelImageError::Unavailable,
    }
}

/// Validate a personal API token without returning any part of its value in an error.
pub fn validate_token(token: &str) -> Result<(), &'static str> {
    if !(10..=128).contains(&token.len())
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
    {
        return Err("invalid Discogs access token");
    }
    Ok(())
}

/// Return bounded JPEG/PNG data for a temporary preview, without publishing artwork.
pub fn download_label_image(
    id: u64,
    token: &str,
) -> Result<Option<coverart::RenderedImage>, LabelImageError> {
    validate_token(token).map_err(|_| LabelImageError::Authentication)?;
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().map_err(|_| LabelImageError::Unavailable)?;
        if let Some(started) = *last {
            std::thread::sleep(REQUEST_INTERVAL.saturating_sub(started.elapsed()));
        }
        *last = Some(Instant::now());
    }
    let mut client = http::Client::fixed_provider(
        http::Client::identify(
            "Aede",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_REPOSITORY"),
        ),
        Duration::from_secs(5),
    );
    let answer =
        match client.get_json_with_auth(&api_url(id), Some(&format!("Discogs token={token}"))) {
            Ok(answer) => answer,
            Err(http::Error::Status(404)) => return Ok(None),
            Err(error) => return Err(label_lookup_error(error)),
        };
    render_label_image(&answer, id, |url| {
        client.get_bytes_limited(url, 1024 * 1024)
    })
}

fn render_label_image(
    answer: &Json,
    id: u64,
    mut download: impl FnMut(&str) -> Result<Vec<u8>, http::Error>,
) -> Result<Option<coverart::RenderedImage>, LabelImageError> {
    let urls = label_images(answer, id).map_err(|_| LabelImageError::Unavailable)?;
    if urls.is_empty() {
        return Ok(None);
    }
    for url in urls {
        let bytes = match download(url) {
            Ok(bytes) => bytes,
            Err(http::Error::Status(404 | 410) | http::Error::BodyTooLarge(_)) => continue,
            Err(_) => return Err(LabelImageError::Unavailable),
        };
        if let Ok(image) = coverart::render_image(&bytes, Some(256))
            && image.bytes.len() <= MAX_PREVIEW_BYTES
        {
            return Ok(Some(image));
        }
    }
    Err(LabelImageError::Unavailable)
}

fn label_images(answer: &Json, id: u64) -> Result<Vec<&str>, &'static str> {
    if label_name(answer, id).is_none() {
        return Err("Discogs returned a different label");
    }
    let images = match answer.get("images") {
        None | Some(Json::Null) => return Ok(Vec::new()),
        Some(Json::Arr(images)) => images,
        Some(_) => return Err("Discogs returned an unreadable label image list"),
    };
    let mut urls = Vec::new();
    for primary in [true, false] {
        let ranked = images.iter().filter(|image| {
            (image.get("type").and_then(Json::as_str) == Some("primary")) == primary
        });
        for image in ranked {
            for url in ["uri", "uri150"]
                .into_iter()
                .filter_map(|field| image.get(field).and_then(Json::as_str))
                .filter(|url| image_url(url))
            {
                if !urls.contains(&url) {
                    urls.push(url);
                    if urls.len() == MAX_IMAGE_SOURCES {
                        return Ok(urls);
                    }
                }
            }
        }
    }
    Ok(urls)
}

fn image_url(url: &str) -> bool {
    let Some(path) = ["https://i.discogs.com/", "https://img.discogs.com/"]
        .into_iter()
        .find_map(|prefix| url.strip_prefix(prefix))
    else {
        return false;
    };
    !path.is_empty()
        && path.len() <= 2048
        && !path.contains(['\\', '#'])
        && !path
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
}

#[cfg(test)]
#[path = "discogs_artwork_tests.rs"]
mod tests;
