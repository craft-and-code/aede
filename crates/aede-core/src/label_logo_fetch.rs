use super::*;
use crate::{
    contributor_portrait::{Download, filename_from_logo_link, valid_logo_filename},
    fanarttv, http,
    json::Json,
    text, wikipedia,
};

impl Identity {
    /// Try Fanart.tv, Commons and finally an exact Discogs label page.
    /// A provider failure remains distinct from a successful search with no logo.
    pub fn fetch_logo(&self, fanart_key: Option<&str>) -> Result<SearchResult, String> {
        let mut client = client();
        let edition_label;
        let mbid = if let Some(mbid) = self.mbid.as_deref() {
            mbid
        } else {
            edition_label = self.label_from_editions(&mut client)?;
            let Some(id) = edition_label.as_deref() else {
                return Ok(SearchResult::Missing);
            };
            id
        };
        let kind = self.kind.as_str();
        let fanart = fanart_key.map_or(Ok(None), |key| fanart_logo(&mut client, kind, mbid, key));
        if let Ok(Some(logo)) = fanart {
            return Ok(SearchResult::Logo(logo));
        }
        let (logo, discogs) = commons_logo(&mut client, kind, mbid, self.wikidata.as_deref())?;
        if let Some(logo) = logo {
            return Ok(SearchResult::Logo(logo));
        }
        fanart?;
        Ok(discogs.map_or(SearchResult::Missing, SearchResult::DiscogsPage))
    }

    /// Download one exact-identity artist candidate without saving files or source records.
    pub fn fetch_artwork(
        &self,
        family: &str,
        fanart_key: Option<&str>,
    ) -> Result<SearchResult, String> {
        if family == "logo" {
            return self.fetch_logo(fanart_key);
        }
        if self.kind != EntityKind::Artist
            || !matches!(family, "portrait" | "banner" | "background")
        {
            return Err("unsupported artist artwork family".into());
        }
        let Some(mbid) = self.mbid.as_deref() else {
            return Ok(SearchResult::Missing);
        };
        let mut client = client();
        if family == "portrait"
            && let Some(filename) = crate::contributor_portrait::discover_filename(
                &mut client,
                mbid,
                self.wikidata.as_deref(),
            )?
        {
            let image = Download::fetch(&filename)?;
            return Logo::validated(
                Origin::Commons {
                    attribution: image.attribution,
                },
                &image.bytes,
            )
            .map(SearchResult::Logo);
        }
        let Some(key) = fanart_key else {
            return Ok(SearchResult::Missing);
        };
        fanart_image(&mut client, "artist", mbid, key, family)
            .map(|image| image.map_or(SearchResult::Missing, SearchResult::Logo))
    }

    fn label_from_editions(&self, client: &mut http::Client) -> Result<Option<String>, String> {
        let mut identity = None;
        for (index, edition) in self.editions.iter().flatten().enumerate() {
            if index != 0 {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            let url = format!(
                "{}/release/{edition}?inc=labels&fmt=json",
                musicbrainz::WEB_SERVICE
            );
            let Some(response) = lookup(client, "release", &url, edition)? else {
                continue;
            };
            for id in edition_labels(&response, &self.key) {
                if identity.as_ref().is_some_and(|previous| previous != &id) {
                    return Ok(None);
                }
                identity = Some(id);
            }
        }
        if identity.as_deref().is_some_and(|id| {
            self.rejected_ids
                .iter()
                .any(|rejected| musicbrainz::same_id(rejected, id))
        }) {
            return Ok(None);
        }
        if identity.is_some() {
            // The exact label URL lookup may be the next request.
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        Ok(identity)
    }
}

fn edition_labels<'a>(response: &'a Json, key: &'a str) -> impl Iterator<Item = String> + 'a {
    musicbrainz::labels_of_release(response)
        .filter(move |row| {
            text::SearchText::new(&row.name).is_some_and(|name| name.needle() == key)
        })
        .filter_map(|row| row.mbid)
        .filter(|id| musicbrainz::valid_id(id))
        .map(|id| id.to_ascii_lowercase())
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

fn fanart_logo(
    client: &mut http::Client,
    kind: &str,
    mbid: &str,
    key: &str,
) -> Result<Option<Logo>, String> {
    fanart_image(client, kind, mbid, key, "logo")
}

fn fanart_image(
    client: &mut http::Client,
    kind: &str,
    mbid: &str,
    key: &str,
    family: &str,
) -> Result<Option<Logo>, String> {
    let url = if kind == "label" {
        fanarttv::label_lookup_url(mbid, key)
    } else {
        fanarttv::lookup_url(mbid, key)
    };
    let response = match client.get_json(&url) {
        Ok(response) => response,
        Err(http::Error::Status(404)) => return Ok(None),
        // Transport errors can contain the request URL, including the key.
        Err(_) => return Err("Fanart.tv could not be reached or refused the request".into()),
    };
    let url = if kind == "label" {
        fanarttv::checked_label_logo_url(&response, mbid)?
    } else {
        fanarttv::artist_response(&response, mbid)?;
        match family {
            "portrait" => fanarttv::portrait_url(&response),
            "banner" => fanarttv::banner_url(&response),
            "background" => fanarttv::background_url(&response),
            _ => fanarttv::logo_url(&response),
        }
    };
    let Some(url) = url else {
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

fn lookup(
    client: &mut http::Client,
    kind: &str,
    url: &str,
    mbid: &str,
) -> Result<Option<Json>, String> {
    lookup_with(kind, mbid, || client.get_json(url))
}

fn lookup_with(
    kind: &str,
    mbid: &str,
    get: impl FnOnce() -> Result<Json, http::Error>,
) -> Result<Option<Json>, String> {
    if !musicbrainz::valid_id(mbid) {
        return Err("invalid MusicBrainz lookup ID".into());
    }
    // Exact lookups may return a canonical UUID after a MusicBrainz merge.
    match get() {
        Ok(response) if musicbrainz::lookup_id(&response, mbid).is_some() => {
            let readable = match kind {
                "release" => musicbrainz::readable_label_info(&response),
                "artist" | "label" => {
                    musicbrainz::url_relationship_rows(&response, &["logo"]).is_some_and(|rows| {
                        let direct = direct_logo(&response).is_some();
                        let valid_ended = rows.iter().all(|row| {
                            let consumed = row.field_str("type").as_deref() == Some("logo")
                                || (!direct
                                    && kind == "label"
                                    && row.field_str("type").as_deref() == Some("discogs"));
                            !consumed || musicbrainz::readable_bool(row, "ended")
                        });
                        // A usable direct logo does not consume the fallback's artist or label facts.
                        valid_ended
                            && (direct
                                || if kind == "artist" {
                                    musicbrainz::artist(&response).is_some()
                                } else {
                                    musicbrainz::label(&response).is_some()
                                })
                    })
                }
                _ => false,
            };
            if !readable {
                return Err("MusicBrainz returned unreadable artwork metadata".into());
            }
            Ok(Some(response))
        }
        Ok(_) => Err("MusicBrainz returned no valid identity".into()),
        Err(http::Error::Status(404)) => Ok(None),
        Err(failure) => Err(failure.to_string()),
    }
}

fn commons_logo(
    client: &mut http::Client,
    kind: &str,
    mbid: &str,
    wikidata: Option<&str>,
) -> Result<(Option<Logo>, Option<u64>), String> {
    let known = wikidata.and_then(wikipedia::entity_id);
    if let Some(id) = &known
        && let Some(logo) = wikidata_logo(client, id)?
    {
        return Ok((Some(logo), None));
    }
    let url = format!(
        "{}/{kind}/{mbid}?inc=url-rels&fmt=json",
        musicbrainz::WEB_SERVICE
    );
    let Some(response) = lookup(client, kind, &url, mbid)? else {
        return Ok((None, None));
    };
    if let Some(filename) = direct_logo(&response) {
        return download_logo(&filename).map(|logo| (Some(logo), None));
    }
    let (link, discogs) = if kind == "label" {
        label_links(&response)
    } else {
        (
            musicbrainz::artist(&response).and_then(|artist| artist.facts.wikidata),
            None,
        )
    };
    let id = link.as_deref().and_then(wikipedia::entity_id);
    match id {
        Some(id) if Some(&id) != known.as_ref() => Ok((wikidata_logo(client, &id)?, discogs)),
        _ => Ok((None, discogs)),
    }
}

fn label_links(response: &Json) -> (Option<String>, Option<u64>) {
    let Some(label) = musicbrainz::label(response) else {
        return (None, None);
    };
    let mut discogs = None;
    for relation in response
        .get("relations")
        .and_then(Json::as_arr)
        .unwrap_or_default()
    {
        if relation.field_str("type").as_deref() != Some("discogs")
            || relation.get("ended").and_then(Json::as_bool) == Some(true)
        {
            continue;
        }
        let Some(id) = relation
            .get("url")
            .and_then(|url| url.field_str("resource"))
            .and_then(|url| crate::discogs::label_id(&url))
        else {
            continue;
        };
        if discogs.is_some_and(|previous| previous != id) {
            return (label.facts.wikidata, None);
        }
        discogs = Some(id);
    }
    (label.facts.wikidata, discogs)
}

fn direct_logo(response: &Json) -> Option<String> {
    response.get("relations")?.as_arr()?.iter().find_map(|row| {
        if row.field_str("type").as_deref() != Some("logo")
            || row
                .get("ended")
                .is_some_and(|value| value.as_bool() == Some(true))
        {
            return None;
        }
        filename_from_logo_link(&row.get("url")?.field_str("resource")?)
    })
}

fn wikidata_logo(client: &mut http::Client, id: &str) -> Result<Option<Logo>, String> {
    let response = client
        .get_json(&wikipedia::entity_data_url(id))
        .map_err(|failure| failure.to_string())?;
    wikidata_logo_filename(&response, id)?
        .map(|filename| download_logo(&filename))
        .transpose()
}

fn wikidata_logo_filename(response: &Json, id: &str) -> Result<Option<String>, String> {
    wikipedia::validate_logo(response, id)?;
    Ok(wikipedia::logo_file_matching(
        response,
        id,
        valid_logo_filename,
    ))
}

fn download_logo(filename: &str) -> Result<Logo, String> {
    let download = Download::fetch_logo(filename)?;
    Ok(Logo {
        origin: Origin::Commons {
            attribution: download.attribution,
        },
        bytes: download.bytes,
    })
}

#[cfg(test)]
#[path = "label_logo_fetch_tests.rs"]
mod tests;
