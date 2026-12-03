use super::*;
use crate::accounts_test_support::Fixture;
use crate::subsonic::test_support::{json_request, key};

fn library() -> Catalog {
    aede_core::model::build(
        [
            (
                "owned",
                "Owned song",
                Some("Owned edition"),
                Some("Legacy artist"),
            ),
            ("loose", "Loose song", Some("Loose edition"), None),
            ("orphan", "Orphan song", None, Some("Legacy artist")),
        ]
        .into_iter()
        .map(|(path, title, album, artist)| {
            let mut tags = aede_core::tags::RawTags::default();
            tags.insert("title", title);
            if let Some(album) = album {
                tags.insert("album", album);
            }
            if let Some(artist) = artist {
                tags.insert("artist", artist);
            }
            tags.properties.codec = "flac".into();
            tags.properties.container = "flac".into();
            tags.properties.duration_ms = Some(1000);
            aede_core::model::ScannedFile {
                path: format!("/private/library/{path}.flac"),
                size: 100,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect(),
        vec!["/private/library".into()],
        1,
        &[],
    )
}

#[test]
fn m25_expansion_legacy_directories_keep_canonical_parents_and_loose_media() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let catalog = library();
    let index = Index::new(&catalog).unwrap();
    let artist = index
        .artists
        .iter()
        .find(|row| row.entity.name == "Legacy artist")
        .unwrap()
        .id
        .clone();
    let owned = index
        .albums
        .iter()
        .find(|row| row.entity.title == "Owned edition")
        .unwrap()
        .id
        .clone();
    let loose = index
        .albums
        .iter()
        .find(|row| row.entity.title == "Loose edition")
        .unwrap()
        .id
        .clone();
    let orphan = index
        .songs
        .iter()
        .find(|row| row.entity.title == "Orphan song")
        .unwrap()
        .id
        .clone();
    aede_core::store::save_catalog_only(
        &catalog,
        &aede_core::store::catalog_path(&fixture.0.data_dir),
    )
    .unwrap();
    *fixture.0.catalog.blocking_write() = Some(catalog);
    let token = key(&fixture, "alice");
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let call = |method: &str, query: &str| {
        json_request(
            address,
            &format!("/rest/{method}?apiKey={token}&v=1.16.1&c=test&f=json{query}"),
        )
    };
    let indexes = call("getIndexes", "&ifModifiedSince=0");
    assert_eq!(indexes["subsonic-response"]["status"], "ok", "{indexes}");
    assert_eq!(
        indexes["subsonic-response"]["indexes"]["index"][0]["artist"][0]["id"],
        artist
    );
    let modified = indexes["subsonic-response"]["indexes"]["lastModified"]
        .as_u64()
        .unwrap();
    assert!(
        modified > 1_000,
        "the generation timestamp must not pretend to be the scan date"
    );
    assert_eq!(
        call("getIndexes", "&ifModifiedSince=1")["subsonic-response"]["error"]["code"],
        0
    );
    let root = call("getMusicDirectory", "&id=1");
    let rows = root["subsonic-response"]["directory"]["child"]
        .as_array()
        .unwrap();
    assert_eq!(
        rows.len(),
        3,
        "artist, loose edition and orphan remain navigable: {root}"
    );
    for id in [&artist, &loose, &orphan] {
        assert_eq!(
            rows.iter().find(|row| row["id"] == id.as_str()).unwrap()["parent"],
            "1"
        );
    }
    let albums = call("getMusicDirectory", &format!("&id={artist}"));
    assert_eq!(albums["subsonic-response"]["directory"]["parent"], "1");
    assert_eq!(
        albums["subsonic-response"]["directory"]["child"][0]["id"],
        owned
    );
    assert_eq!(
        albums["subsonic-response"]["directory"]["child"][0]["parent"],
        artist
    );
    let songs = call("getMusicDirectory", &format!("&id={owned}"));
    assert_eq!(songs["subsonic-response"]["directory"]["parent"], artist);
    assert_eq!(
        songs["subsonic-response"]["directory"]["child"][0]["parent"],
        owned
    );
    assert_eq!(
        songs["subsonic-response"]["directory"]["child"][0]["isDir"],
        false
    );
    let legacy = call("getAlbumList", "&type=alphabeticalByName&size=1");
    let modern = call("getAlbumList2", "&type=alphabeticalByName&size=1");
    assert_eq!(legacy["subsonic-response"]["status"], "ok", "{legacy}");
    assert_eq!(
        legacy["subsonic-response"]["albumList"]["album"][0]["id"],
        modern["subsonic-response"]["albumList2"]["album"][0]["id"]
    );
    assert_eq!(
        legacy["subsonic-response"]["albumList"]["album"][0]["isDir"],
        true
    );
    for query in ["&id=/private/library", "&id=unknown"] {
        assert_eq!(
            call("getMusicDirectory", query)["subsonic-response"]["error"]["code"],
            70
        );
    }
    let text = format!("{indexes}{root}{albums}{songs}{legacy}");
    assert!(!text.contains("/private/"));
    assert!(!text.contains("\"path\""));
    server.abort();
}

#[test]
fn legacy_album_lists_reuse_the_same_personal_scores_and_pagination() {
    let catalog = library();
    let index = Index::new(&catalog).unwrap();
    let scores = index
        .albums
        .iter()
        .enumerate()
        .map(|(position, row)| (row.entity.id, (position + 1) as u64))
        .collect();
    for kind in ["highest", "frequent", "recent", "starred"] {
        let params = Parameters::from_pairs(&[("type", kind), ("size", "1"), ("offset", "1")]);
        let modern = super::super::album_list(&params, &index, Some(&scores)).unwrap();
        let legacy = album_list(&params, &index, Some(&scores)).unwrap();
        assert_eq!(
            legacy["albumList"]["album"][0]["id"],
            modern["albumList2"]["album"][0]["id"]
        );
        assert_eq!(legacy["albumList"]["album"][0]["isDir"], true);
    }
}
