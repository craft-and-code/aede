use super::*;
use crate::{contributor_portrait::Download, fanarttv, http, wikipedia};

impl Identity {
    /// Try Fanart.tv with the configured key, then the label's Wikidata/Commons logo.
    /// A provider failure remains distinct from a successful search with no logo.
    pub fn fetch_logo(&self, fanart_key: Option<&str>) -> Result<Option<Logo>, String> {
        let Some(mbid) = self.mbid.as_deref() else {
            return Ok(None);
        };
        let fanart = fanart_key.map_or(Ok(None), |key| fanart_logo(mbid, key));
        if let Ok(Some(logo)) = fanart {
            return Ok(Some(logo));
        }
        match commons_logo(mbid, self.wikidata.as_deref()) {
            Ok(None) => fanart,
            result => result,
        }
    }
}

fn client() -> http::Client {
    http::Client::fixed_provider(
        http::Client::identify(
            "Aede",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_REPOSITORY"),
        ),
        std::time::Duration::from_secs(2),
    )
}

fn fanart_logo(mbid: &str, key: &str) -> Result<Option<Logo>, String> {
    let mut client = client();
    let response = match client.get_json(&fanarttv::label_lookup_url(mbid, key)) {
        Ok(response) => response,
        Err(http::Error::Status(404)) => return Ok(None),
        // Transport errors can contain the request URL, including the key.
        Err(_) => return Err("Fanart.tv could not be reached or refused the request".into()),
    };
    let Some(url) = fanarttv::checked_label_logo_url(&response, mbid)? else {
        return Ok(None);
    };
    let Some(path) = url
        .strip_prefix("https://assets.fanart.tv/")
        .or_else(|| url.strip_prefix("http://assets.fanart.tv/"))
    else {
        return Err("Fanart.tv did not return a supported artwork address".into());
    };
    if !path.starts_with("fanart/")
        || path.contains(['\\', '?', '#'])
        || path
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("Fanart.tv did not return a supported artwork address".into());
    }
    let url = format!("https://assets.fanart.tv/{path}");
    let bytes = client
        .get_bytes_limited(&url, MAX_IMAGE)
        .map_err(|_| "Fanart.tv could not return the logo")?;
    Logo::validated(Origin::Fanart { source: url }, &bytes).map(Some)
}

fn commons_logo(mbid: &str, wikidata: Option<&str>) -> Result<Option<Logo>, String> {
    let mut client = client();
    let id = if let Some(id) = wikidata.and_then(wikipedia::entity_id) {
        Some(id)
    } else {
        let url = format!(
            "{}/label/{mbid}?inc=url-rels&fmt=json",
            musicbrainz::WEB_SERVICE
        );
        let response = match client.get_json(&url) {
            Ok(response) => response,
            Err(http::Error::Status(404)) => return Ok(None),
            Err(failure) => return Err(failure.to_string()),
        };
        let label = musicbrainz::label(&response)
            .filter(|label| label.mbid.eq_ignore_ascii_case(mbid))
            .ok_or("MusicBrainz returned a different label identity")?;
        label
            .facts
            .wikidata
            .as_deref()
            .and_then(wikipedia::entity_id)
    };
    let Some(id) = id else {
        return Ok(None);
    };
    let response = client
        .get_json(&wikipedia::entity_data_url(&id))
        .map_err(|failure| failure.to_string())?;
    wikipedia::validate_logo(&response, &id)?;
    let Some(filename) = wikipedia::logo_file(&response, &id) else {
        return Ok(None);
    };
    let download = Download::fetch_logo(&filename)?;
    Ok(Some(Logo {
        origin: Origin::Commons {
            attribution: download.attribution,
        },
        bytes: download.bytes,
    }))
}
