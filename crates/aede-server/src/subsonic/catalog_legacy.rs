//! Logical legacy directories over the same opaque artist/edition/track identities.
use super::*;

pub(in crate::subsonic) fn parameters(
    method: &str,
    params: &Parameters,
) -> Result<(), ProtocolError> {
    match method {
        "getIndexes" => {
            params.allowed(&["musicFolderId", "ifModifiedSince"])?;
            if params.number("ifModifiedSince", 0, usize::MAX)? != 0 {
                return Err(ProtocolError::new(
                    0,
                    "conditional indexes are unavailable; request a complete index",
                ));
            }
        }
        "getMusicDirectory" => params.allowed(&["id"])?,
        "getAlbumList" => return catalog_parameters("getAlbumList2", params),
        _ => return Err(ProtocolError::new(0, "legacy method is not supported")),
    }
    folder(params)
}

fn album_parent<'a>(index: &'a Index<'_>, row: &AlbumRow<'_>) -> &'a str {
    row.entity
        .album_artist_id
        .and_then(|id| index.artists.get(id as usize))
        .map_or(MUSIC_FOLDER_ID, |artist| artist.id.as_str())
}

pub(in crate::subsonic) fn album_child(index: &Index<'_>, id: Id) -> Result<Value, ProtocolError> {
    let row = index
        .albums
        .get(id as usize)
        .ok_or_else(|| ProtocolError::new(70, "requested album was not found"))?;
    let mut value = index.album(row);
    if let Some(object) = value.as_object_mut() {
        object.remove("name");
    }
    value["title"] = json!(row.entity.title);
    value["isDir"] = json!(true);
    value["parent"] = json!(album_parent(index, row));
    Ok(value)
}

fn song_child(index: &Index<'_>, row: &SongRow<'_>) -> Value {
    let mut value = index.song(row);
    if value.get("parent").is_none() {
        value["parent"] = json!(MUSIC_FOLDER_ID);
    }
    value
}

fn artist_child(row: &ArtistRow<'_>) -> Value {
    json!({"id":row.id,"parent":MUSIC_FOLDER_ID,"isDir":true,"title":row.entity.name,"artist":row.entity.name})
}

fn artists<'a, 'catalog>(index: &'a Index<'catalog>) -> Vec<&'a ArtistRow<'catalog>> {
    let mut rows: Vec<_> = index
        .artists
        .iter()
        .filter(|artist| {
            index
                .albums
                .iter()
                .any(|album| album.entity.album_artist_id == Some(artist.entity.id))
        })
        .collect();
    rows.sort_by(|a, b| (&a.sort, &a.id).cmp(&(&b.sort, &b.id)));
    rows
}

fn loose(index: &Index<'_>) -> Result<Vec<Value>, ProtocolError> {
    let mut rows = index
        .sorted_albums()
        .into_iter()
        .filter(|row| album_parent(index, row) == MUSIC_FOLDER_ID)
        .map(|row| album_child(index, row.entity.id))
        .collect::<Result<Vec<_>, _>>()?;
    let mut songs: Vec<_> = index
        .songs
        .iter()
        .filter(|row| row.entity.release_id.is_none())
        .collect();
    songs.sort_by(|a, b| (&a.sort, &a.id).cmp(&(&b.sort, &b.id)));
    rows.extend(songs.into_iter().map(|row| song_child(index, row)));
    Ok(rows)
}

pub(in crate::subsonic) fn dispatch(
    method: &str,
    params: &Parameters,
    index: &Index<'_>,
) -> Result<Value, ProtocolError> {
    parameters(method, params)?;
    match method {
        "getIndexes" => {
            let mut groups = BTreeMap::<String, Vec<Value>>::new();
            for artist in artists(index) {
                let letter = artist
                    .sort
                    .chars()
                    .next()
                    .filter(|letter| letter.is_alphabetic())
                    .map(|letter| letter.to_uppercase().collect::<String>())
                    .unwrap_or_else(|| "#".into());
                groups
                    .entry(letter)
                    .or_default()
                    .push(json!({"id":artist.id,"name":artist.entity.name}));
            }
            // This non-cacheable projection is generated now, including the
            // current policy. A scan date cannot validate conditional requests.
            let generated = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|duration| u64::try_from(duration.as_millis()).ok())
                .ok_or_else(|| ProtocolError::new(0, "index generation time is unavailable"))?;
            Ok(
                json!({"indexes":{"lastModified":generated,"ignoredArticles":"","index":groups.into_iter().map(|(name,artist)|json!({"name":name,"artist":artist})).collect::<Vec<_>>(),"child":loose(index)?}}),
            )
        }
        "getMusicDirectory" => {
            let wanted = params.required("id")?;
            let (name, parent, children) = if wanted == MUSIC_FOLDER_ID {
                let mut children = artists(index)
                    .into_iter()
                    .map(artist_child)
                    .collect::<Vec<_>>();
                children.extend(loose(index)?);
                ("Aède", None, children)
            } else {
                match index.ids.get(wanted).copied() {
                    Some((EntityKind::Artist, id)) => {
                        let artist = &index.artists[id as usize];
                        let children = index
                            .sorted_albums()
                            .into_iter()
                            .filter(|row| row.entity.album_artist_id == Some(id))
                            .map(|row| album_child(index, row.entity.id))
                            .collect::<Result<Vec<_>, _>>()?;
                        (artist.entity.name.as_str(), Some(MUSIC_FOLDER_ID), children)
                    }
                    Some((EntityKind::Release, id)) => {
                        let album = &index.albums[id as usize];
                        let children = album
                            .entity
                            .track_ids
                            .iter()
                            .filter_map(|id| index.songs.get(*id as usize))
                            .map(|row| song_child(index, row))
                            .collect();
                        (
                            album.entity.title.as_str(),
                            Some(album_parent(index, album)),
                            children,
                        )
                    }
                    _ => return Err(ProtocolError::new(70, "requested directory was not found")),
                }
            };
            let mut value = json!({"id":wanted,"name":name,"child":children});
            if let Some(parent) = parent {
                value["parent"] = json!(parent);
            }
            Ok(json!({"directory":value}))
        }
        "getAlbumList" => album_list(params, index, None),
        _ => Err(ProtocolError::new(0, "legacy method is not supported")),
    }
}

pub(in crate::subsonic) fn album_list(
    params: &Parameters,
    index: &Index<'_>,
    scores: Option<&BTreeMap<Id, u64>>,
) -> Result<Value, ProtocolError> {
    parameters("getAlbumList", params)?;
    let value = super::album_list(params, index, scores)?;
    let rows = value["albumList2"]["album"]
        .as_array()
        .ok_or_else(|| ProtocolError::new(0, "album list could not be projected"))?;
    let children = rows
        .iter()
        .map(|row| {
            let wanted = row["id"]
                .as_str()
                .ok_or_else(|| ProtocolError::new(0, "album identity is unavailable"))?;
            album_child(index, index.resolve(wanted, EntityKind::Release)?)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"albumList":{"album":children}}))
}

#[cfg(test)]
#[path = "catalog_legacy_tests.rs"]
mod tests;
