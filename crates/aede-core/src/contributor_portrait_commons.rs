use super::*;
use crate::{http::Client, json::Json, url::encode_component};

const COMMONS: &str = "https://commons.wikimedia.org";
const UPLOADS: &str = "https://upload.wikimedia.org/wikipedia/commons/";
const THUMBNAILS: &str = "https://thumb.wikimedia.org/wikipedia/commons/thumb/";

/// Follow an exact MusicBrainz artist's Wikidata link to its declared image.
/// An optional trusted stored link avoids repeating the artist lookup.
pub fn discover_filename(
    client: &mut Client,
    mbid: &str,
    wikidata: Option<&str>,
) -> Result<Option<String>, String> {
    discover_filename_with(mbid, wikidata, |url| client.get_json(url))
}

fn discover_filename_with(
    mbid: &str,
    wikidata: Option<&str>,
    mut get: impl FnMut(&str) -> Result<Json, crate::http::Error>,
) -> Result<Option<String>, String> {
    use crate::{musicbrainz, wikipedia};
    if !musicbrainz::valid_id(mbid) {
        return Err("invalid MusicBrainz artist ID".into());
    }
    let id = if let Some(id) = wikidata.and_then(wikipedia::entity_id) {
        Some(id)
    } else {
        let url = format!(
            "{}/artist/{mbid}?inc=url-rels&fmt=json",
            musicbrainz::WEB_SERVICE
        );
        let response = match get(&url) {
            Ok(response) => response,
            Err(crate::http::Error::Status(404)) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let artist = musicbrainz::artist(&response)
            .filter(|_| musicbrainz::lookup_id(&response, mbid).is_some())
            .ok_or("MusicBrainz returned no valid artist identity")?;
        artist
            .facts
            .wikidata
            .as_deref()
            .and_then(wikipedia::entity_id)
    };
    let Some(id) = id else {
        return Ok(None);
    };
    let response = get(&wikipedia::entity_data_url(&id)).map_err(|failure| failure.to_string())?;
    wikipedia::validate_portrait(&response, &id)?;
    Ok(wikipedia::portrait_file_matching(
        &response,
        &id,
        valid_filename,
    ))
}

/// Accept a single Commons JPEG or PNG filename, without a path or namespace.
pub fn valid_filename(filename: &str) -> bool {
    valid_media_filename(filename, false)
}

pub(crate) fn valid_logo_filename(filename: &str) -> bool {
    valid_media_filename(filename, true)
}

fn valid_media_filename(filename: &str, svg: bool) -> bool {
    filename.len() <= 255
        && !filename.contains(['/', '\\', '|', '#', '<', '>', '[', ']', '{', '}'])
        && !filename.chars().any(char::is_control)
        && filename.rsplit_once('.').is_some_and(|(name, extension)| {
            !name.trim().is_empty()
                && (matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png"
                ) || (svg && extension.eq_ignore_ascii_case("svg")))
        })
}

/// Interpret a direct Commons file link as a filename, never as a download URL.
pub(crate) fn filename_from_logo_link(link: &str) -> Option<String> {
    let path = link
        .strip_prefix("https://commons.wikimedia.org/wiki/")
        .or_else(|| link.strip_prefix("http://commons.wikimedia.org/wiki/"))?;
    let filename = path
        .strip_prefix("File:")
        .or_else(|| path.strip_prefix("Special:FilePath/"))?;
    if filename.len() > 3 * 255 || filename.contains(['?', '#']) {
        return None;
    }
    let mut input = filename.bytes();
    let mut decoded = Vec::with_capacity(filename.len());
    while let Some(byte) = input.next() {
        decoded.push(if byte == b'%' {
            let high = char::from(input.next()?).to_digit(16)?;
            let low = char::from(input.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    let name = String::from_utf8(decoded).ok()?;
    valid_logo_filename(&name).then_some(name)
}

/// A fully decoded and validated portrait ready to be saved.
pub struct Download {
    /// Attribution to retain with the raster.
    pub attribution: Attribution,
    pub(crate) bytes: Vec<u8>,
}

impl Download {
    /// Read attribution and raster from the Commons API and its fixed media hosts.
    pub fn fetch(filename: &str) -> Result<Self, String> {
        Self::fetch_media(filename, false, std::time::Duration::from_secs(12))
    }

    pub(crate) fn fetch_logo(filename: &str) -> Result<Self, String> {
        Self::fetch_media(filename, true, std::time::Duration::from_secs(2))
    }

    fn fetch_media(
        filename: &str,
        svg: bool,
        timeout: std::time::Duration,
    ) -> Result<Self, String> {
        if !valid_media_filename(filename, svg) {
            return Err("invalid Commons filename".into());
        }
        let mut client = Client::fixed_provider(
            Client::identify(
                "Aede",
                env!("CARGO_PKG_VERSION"),
                env!("CARGO_PKG_REPOSITORY"),
            ),
            timeout,
        );
        let title = encode_component(&format!("File:{filename}"));
        let url = format!(
            "{COMMONS}/w/api.php?action=query&titles={title}&prop=imageinfo&format=json&formatversion=2&iiurlwidth=960&iiprop=url%7Csize%7Cmime%7Cthumbmime%7Cextmetadata&iiextmetadatafilter=Artist%7CAttribution%7CLicenseShortName%7CLicenseUrl%7CLicense%7CCopyrighted"
        );
        let response = client
            .get_json(&url)
            .map_err(|failure| failure.to_string())?;
        Self::from_response(&response, svg, |url, limit| {
            client.get_bytes_limited(url, limit)
        })
    }

    fn from_response(
        response: &Json,
        svg: bool,
        mut get: impl FnMut(&str, u64) -> Result<Vec<u8>, crate::http::Error>,
    ) -> Result<Self, String> {
        let (attribution, media) = media_details(response, svg).ok_or(
            "Commons did not provide a supported image with verifiable attribution and license",
        )?;
        let mut failure = "Commons did not provide a readable image".to_owned();
        for image in media {
            let bytes = match get(image.url, image.size.unwrap_or(MAX_IMAGE)) {
                Ok(bytes) => bytes,
                Err(
                    error @ (crate::http::Error::Status(404 | 410)
                    | crate::http::Error::BodyTooLarge(_)),
                ) => {
                    failure = error.to_string();
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            if image.size.is_some_and(|size| bytes.len() as u64 != size)
                || coverart::image_kind(&bytes) != Some(image.format)
            {
                failure = "Commons image did not match its description".into();
                continue;
            }
            match crate::image::validate(&bytes, image.format) {
                Ok(()) => return Ok(Self { attribution, bytes }),
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }

    /// Publish the source image and attribution together without replacing another import.
    pub fn publish(&self, data_dir: &Path, mbid: &str) -> Result<bool, String> {
        let path = path(data_dir, mbid).ok_or("portrait destination is unavailable")?;
        let mut bytes =
            serde_json::to_vec(&self.attribution).map_err(|failure| failure.to_string())?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_HEADER {
            return Err("portrait attribution is too large".into());
        }
        bytes.extend_from_slice(&self.bytes);
        fs::create_dir_all(
            path.parent()
                .ok_or("portrait destination has no directory")?,
        )
        .map_err(|failure| failure.to_string())?;
        let written = coverart::write_new_image_file(&path, &bytes)?;
        if !written && image(data_dir, mbid, None).is_none() {
            return Err(format!(
                "{} already exists but the portrait bundle is unreadable",
                path.display()
            ));
        }
        Ok(written)
    }
}

struct Media<'a> {
    url: &'a str,
    format: &'static str,
    size: Option<u64>,
}

fn media_details(response: &Json, svg: bool) -> Option<(Attribution, Vec<Media<'_>>)> {
    let page = response.get("query")?.get("pages")?.as_arr()?.first()?;
    let title = page.get("title")?.as_str()?.strip_prefix("File:")?;
    if !valid_media_filename(title, svg) {
        return None;
    }
    let image = page.get("imageinfo")?.as_arr()?.first()?;
    let mime = image.get("mime")?.as_str()?;
    let original_format = raster_format(mime);
    let thumbnail_format = match (mime, image.get("thumbmime")) {
        ("image/svg+xml", Some(value)) if svg && value.as_str() == Some("image/png") => Some("png"),
        (_, Some(value)) if original_format.is_some() && !matches!(value, Json::Null) => {
            value.as_str().and_then(raster_format)
        }
        _ => original_format,
    };
    let thumbnail = image
        .get("thumburl")
        .and_then(Json::as_str)
        .and_then(|url| media_url(url, THUMBNAILS).or_else(|| media_url(url, UPLOADS)));
    let mut media = Vec::new();
    if let Some((url, format)) = thumbnail.zip(thumbnail_format) {
        media.push(Media {
            url,
            format,
            size: None,
        });
    }
    if let Some(format) = original_format
        && let Some(size) = image
            .field_u64("size")
            .filter(|size| (1..=MAX_IMAGE).contains(size))
        && let Some(url) = image
            .get("url")
            .and_then(Json::as_str)
            .and_then(|url| media_url(url, UPLOADS))
        && media.first().is_none_or(|thumbnail| thumbnail.url != url)
    {
        media.push(Media {
            url,
            format,
            size: Some(size),
        });
    }
    if media.is_empty() {
        return None;
    }
    let metadata = image.get("extmetadata")?;
    let value = |key| metadata.get(key)?.get("value")?.as_str();
    let license = value("LicenseShortName")?;
    if license.is_empty() || license.len() > 64 {
        return None;
    }
    let source = format!("{COMMONS}/wiki/File:{}", encode_component(title));
    let license_url = match value("LicenseUrl").filter(|url| !url.is_empty()) {
        Some(url) => format!("https://creativecommons.org/{}/", cc_path(url)?),
        // Keep the file's own terms when the Commons template has no generic
        // license URL, including any jurisdiction qualifiers.
        None if value("License") == Some("pd") && value("Copyrighted") == Some("False") => {
            format!("{source}#Licensing")
        }
        None => return None,
    };
    let author = value("Attribution")
        .map(plain_credit)
        .filter(|author| !author.is_empty())
        .or_else(|| value("Artist").map(plain_credit))?;
    if author.is_empty() || author.len() > 1024 {
        return None;
    }
    Some((
        Attribution {
            title: title.to_owned(),
            author,
            source,
            license: license.to_owned(),
            license_url,
        },
        media,
    ))
}

fn raster_format(mime: &str) -> Option<&'static str> {
    match mime {
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        _ => None,
    }
}

fn cc_path(url: &str) -> Option<&str> {
    let (scheme, authority) = url.trim_end_matches('/').split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let path = authority.strip_prefix("creativecommons.org/")?;
    matches!(
        path.split('/').collect::<Vec<_>>().as_slice(),
        [
            "licenses",
            "by" | "by-sa",
            "1.0" | "2.0" | "2.5" | "3.0" | "4.0",
        ] | ["publicdomain", "zero" | "mark", "1.0"]
    )
    .then_some(path)
}

fn media_url<'a>(url: &'a str, origin: &str) -> Option<&'a str> {
    // Commons attaches analytics query parameters to both media URLs.
    let url = url.split('?').next()?;
    let path = url.strip_prefix(origin)?;
    (!path.is_empty()
        && path.is_ascii()
        && !path
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
        && !path.contains(['#', '\\']))
    .then_some(url)
}

fn plain_credit(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    text.replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "contributor_portrait_tests.rs"]
mod tests;
