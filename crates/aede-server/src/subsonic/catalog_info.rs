//! Cached rich information with the same source trust and inseparable prose credits.
use super::*;
use aede_core::sources::{Facts, Prose, Sources};

pub(in crate::subsonic) fn parameters(
    method: &str,
    params: &Parameters,
) -> Result<(), ProtocolError> {
    match method {
        "getArtistInfo" | "getArtistInfo2" => {
            params.allowed(&["id", "count", "includeNotPresent"])?;
            params.number("count", 20, PAGE_LIMIT)?;
            if !matches!(
                params.get("includeNotPresent"),
                None | Some("true" | "false")
            ) {
                return Err(ProtocolError::new(
                    10,
                    "includeNotPresent must be true or false",
                ));
            }
        }
        "getAlbumInfo" | "getAlbumInfo2" => params.allowed(&["id"])?,
        _ => return Err(ProtocolError::new(0, "information method is not supported")),
    }
    params.required("id")?;
    Ok(())
}

// Only public attribution addresses leave the cached source store. No artwork,
// file location, credentials or automatic provider lookup is introduced here.
fn public_credit(prose: &Prose) -> bool {
    let Ok(uri) = prose.url.parse::<axum::http::Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host().trim_end_matches('.').to_ascii_lowercase();
    matches!(uri.scheme_str(), Some("https" | "http"))
        && !authority.as_str().contains('@')
        && !host.starts_with('[')
        && host.contains('.')
        && host.parse::<std::net::IpAddr>().is_err()
        && !host.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        && ![".local", ".localhost", ".internal"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
        && !prose.text.trim().is_empty()
        && !prose.lang.trim().is_empty()
        && !prose.licence.trim().is_empty()
}

fn artist_id(index: &Index<'_>, wanted: &str) -> Result<Id, ProtocolError> {
    let found = index.ids.get(wanted).copied();
    match found {
        Some((EntityKind::Artist, id)) => Ok(id),
        Some((EntityKind::Release, id)) => index
            .albums
            .get(id as usize)
            .and_then(|row| row.entity.album_artist_id)
            .ok_or_else(|| ProtocolError::new(70, "requested artist was not found")),
        Some((EntityKind::Track, id)) => index
            .songs
            .get(id as usize)
            .and_then(|row| row.artists.first())
            .copied()
            .ok_or_else(|| ProtocolError::new(70, "requested artist was not found")),
        _ => Err(ProtocolError::new(70, "requested artist was not found")),
    }
}

fn album_id(index: &Index<'_>, wanted: &str) -> Result<Id, ProtocolError> {
    match index.ids.get(wanted).copied() {
        Some((EntityKind::Release, id)) => Ok(id),
        Some((EntityKind::Track, id)) => index
            .songs
            .get(id as usize)
            .and_then(|row| row.entity.release_id)
            .ok_or_else(|| ProtocolError::new(70, "requested album was not found")),
        _ => Err(ProtocolError::new(70, "requested album was not found")),
    }
}

pub(in crate::subsonic) fn dispatch(
    method: &str,
    params: &Parameters,
    index: &Index<'_>,
    sources: &Sources,
    policy: &aede_core::user::AlbumSelection,
    state: &crate::ApiState,
) -> Result<Value, ProtocolError> {
    parameters(method, params)?;
    let wanted = params.required("id")?;
    let artist = matches!(method, "getArtistInfo" | "getArtistInfo2");
    let kind = if artist {
        EntityKind::Artist
    } else {
        EntityKind::Release
    };
    let id = if artist {
        artist_id(index, wanted)?
    } else {
        album_id(index, wanted)?
    };
    let entity = EntityRef::of(index.catalog, kind, id)
        .ok_or_else(|| ProtocolError::new(70, "requested entity was not found"))?;
    let mut value = if artist {
        let count = params.number("count", 20, PAGE_LIMIT)?;
        let empty = Sources::default();
        let evidence = if crate::parental::filters_catalogue(state) {
            &empty
        } else {
            sources
        };
        let result = aede_core::artist_discovery::discover(
            index.catalog,
            evidence,
            policy,
            id,
            &state.data_dir,
            count,
        );
        let rows = result
            .similar
            .iter()
            .chain(&result.linked)
            .take(count)
            .map(|item| {
                let row = &index.artists[item.id as usize];
                if method == "getArtistInfo" {
                    json!({"id":row.id,"name":row.entity.name})
                } else {
                    let mut artist = index.artist(row, ArtistScope::for_client(params));
                    artist["albumCount"] = json!(item.album_count);
                    artist
                }
            })
            .collect::<Vec<_>>();
        json!({"similarArtist":rows})
    } else {
        json!({})
    };
    let valid_id = |id: &&str| aede_core::musicbrainz::valid_id(id);
    let local = if artist {
        index.artists[id as usize]
            .entity
            .mbid
            .as_deref()
            .filter(valid_id)
    } else {
        let row = index.albums[id as usize].entity;
        row.mbid
            .as_deref()
            .filter(valid_id)
            .or_else(|| row.release_group_mbid.as_deref().filter(valid_id))
            .or_else(|| {
                row.release_group_id
                    .and_then(|id| index.catalog.release_group(id))
                    .map(|group| group.mbid.as_str())
                    .filter(valid_id)
            })
    };
    let mbid = local.or_else(|| {
        sources
            .about(&entity)
            .filter(|record| sources.is_trusted(index.catalog, record))
            .find_map(|record| {
                if record.source != aede_core::sources::MUSICBRAINZ {
                    return None;
                }
                if artist {
                    record.source_id.as_deref()
                } else {
                    record
                        .musicbrainz_release_identity()
                        .map(|identity| match identity {
                            aede_core::sources::MusicBrainzReleaseIdentity::Edition(id)
                            | aede_core::sources::MusicBrainzReleaseIdentity::ReleaseGroup(id) => {
                                id
                            }
                        })
                }
                .filter(|id| aede_core::musicbrainz::valid_id(id))
            })
    });
    if let Some(mbid) = mbid {
        value["musicBrainzId"] = json!(mbid);
    }
    if artist
        && let Some(prose) = sources
            .about(&entity)
            .filter(|record| sources.is_trusted(index.catalog, record))
            .find_map(|record| match &record.facts {
                Facts::Artist(facts) => facts.summary.as_ref().filter(|prose| public_credit(prose)),
                _ => None,
            })
    {
        value["biography"] = json!(format!("{}\n\n{}", prose.text, prose.credit()));
    }
    // ReleaseFacts has no attributed prose field. Absence is preferable to
    // borrowing an artist biography or inventing album notes and image URLs.
    let name = match method {
        "getArtistInfo" => "artistInfo",
        "getArtistInfo2" => "artistInfo2",
        _ => "albumInfo",
    };
    Ok(json!({name:value}))
}

#[cfg(test)]
#[path = "catalog_info_tests.rs"]
mod tests;
