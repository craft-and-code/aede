use super::*;
use crate::accounts_test_support::Fixture;
use crate::subsonic::test_support::{json_request, key};
use aede_core::sources::{ArtistFacts, Confidence, SourceRecord};

#[test]
fn m25_expansion_cached_artist_information_keeps_prose_credit_and_validates_selectors() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let artist_mbid = "01234567-89ab-4cde-8f01-23456789abcd";
    let album_mbid = "fedcba98-7654-4abc-8def-fedcba987654";
    let (artist, album, song, entity) = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.artists[0].mbid = Some(artist_mbid.into());
        catalog.releases[0].mbid = Some(album_mbid.into());
        aede_core::store::save_catalog_only(
            catalog,
            &aede_core::store::catalog_path(&fixture.0.data_dir),
        )
        .unwrap();
        (
            opaque_id(catalog, EntityKind::Artist, 0).unwrap(),
            opaque_id(catalog, EntityKind::Release, 0).unwrap(),
            opaque_id(catalog, EntityKind::Track, 0).unwrap(),
            EntityRef::of(catalog, EntityKind::Artist, 0).unwrap(),
        )
    };
    let mut sources = Sources::default();
    sources.records.push(SourceRecord {
        key: entity.key.clone(),
        source: aede_core::sources::MUSICBRAINZ.into(),
        source_id: Some(artist_mbid.into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            wikidata: Some("https://www.wikidata.org/wiki/Q1".into()),
            ..Default::default()
        }),
    });
    sources.records.push(SourceRecord {
        key: entity.key,
        source: aede_core::wikipedia::SOURCE.into(),
        source_id: Some("Q1".into()),
        fetched_at: 2,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            summary: Some(Prose {
                text: "Cached fictional biography.".into(),
                url: "https://en.wikipedia.org/wiki/Fictional_artist".into(),
                lang: "en".into(),
                licence: "CC BY-SA 4.0".into(),
            }),
            ..Default::default()
        }),
    });
    let source_path = aede_core::sources::sources_path(&fixture.0.data_dir);
    aede_core::sources::save(&sources, &source_path).unwrap();
    let before = std::fs::read(&source_path).unwrap();
    let token = key(&fixture, "alice");
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    for (method, node) in [
        ("getArtistInfo", "artistInfo"),
        ("getArtistInfo2", "artistInfo2"),
    ] {
        for id in [&artist, &album, &song] {
            let body = json_request(
                address,
                &format!(
                    "/rest/{method}?apiKey={token}&v=1.16.1&c=test&f=json&id={id}&count=0&includeNotPresent=true"
                ),
            );
            let result = &body["subsonic-response"];
            assert_eq!(result["status"], "ok", "{body}");
            assert_eq!(result[node]["musicBrainzId"], artist_mbid);
            let prose = result[node]["biography"].as_str().unwrap();
            for expected in [
                "Cached fictional biography.",
                "https://en.wikipedia.org/wiki/Fictional_artist",
                "en",
                "CC BY-SA 4.0",
            ] {
                assert!(prose.contains(expected), "{prose}");
            }
            assert_eq!(result[node]["similarArtist"], json!([]));
        }
    }
    for method in ["getAlbumInfo", "getAlbumInfo2"] {
        for id in [&album, &song] {
            let body = json_request(
                address,
                &format!("/rest/{method}?apiKey={token}&v=1.16.1&c=test&f=json&id={id}"),
            );
            assert_eq!(body["subsonic-response"]["status"], "ok", "{body}");
            assert_eq!(
                body["subsonic-response"]["albumInfo"]["musicBrainzId"],
                album_mbid
            );
            assert!(
                body["subsonic-response"]["albumInfo"]
                    .get("notes")
                    .is_none()
            );
        }
    }
    for suffix in ["count=-1", "count=501", "includeNotPresent=1", "owner=bob"] {
        let body = json_request(
            address,
            &format!(
                "/rest/getArtistInfo2?apiKey={token}&v=1.16.1&c=test&f=json&id={artist}&{suffix}"
            ),
        );
        assert_eq!(body["subsonic-response"]["error"]["code"], 10, "{body}");
    }
    assert_eq!(std::fs::read(source_path).unwrap(), before);
    server.abort();
}

#[test]
fn public_prose_credits_refuse_bracketed_ip_literals_including_mapped_ipv4() {
    let mut prose = Prose {
        text: "Attributed fictional biography".into(),
        url: "https://en.wikipedia.org/wiki/Fictional_artist".into(),
        lang: "en".into(),
        licence: "CC BY-SA 4.0".into(),
    };
    assert!(public_credit(&prose));
    for url in [
        "https://[::1]/private",
        "https://[::ffff:127.0.0.1]/private",
        "http://[::ffff:192.168.1.1]:8080/private",
    ] {
        prose.url = url.into();
        assert!(!public_credit(&prose), "{url}");
    }
}

#[test]
fn malformed_local_edition_ids_do_not_hide_a_valid_owned_release_group() {
    let fixture = Fixture::new();
    let mut catalog = fixture.0.catalog.blocking_read().as_ref().unwrap().clone();
    let group = "fedcba98-7654-4abc-8def-fedcba987654";
    catalog.releases[0].mbid = Some("unreadable edition tag".into());
    catalog.releases[0].release_group_mbid = Some(group.into());
    let query = |catalog: &Catalog| {
        let wanted = opaque_id(catalog, EntityKind::Release, 0).unwrap();
        let params = Parameters::from_pairs(&[("id", &wanted)]);
        dispatch(
            "getAlbumInfo2",
            &params,
            &Index::new(catalog).unwrap(),
            &Sources::default(),
            &aede_core::user::AlbumSelection::new(&Default::default(), "alice"),
            &fixture.0,
        )
        .unwrap()
    };
    assert_eq!(query(&catalog)["albumInfo"]["musicBrainzId"], group);
    catalog.release_groups = vec![aede_core::model::ReleaseGroup {
        id: 0,
        mbid: group.into(),
        release_ids: vec![0],
        ..Default::default()
    }];
    catalog.releases[0].release_group_mbid = Some("unreadable group tag".into());
    catalog.releases[0].release_group_id = Some(0);
    assert_eq!(query(&catalog)["albumInfo"]["musicBrainzId"], group);

    let edition = "01234567-89ab-4cde-8f01-23456789abcd";
    catalog.releases[0].mbid = Some(edition.into());
    assert_eq!(query(&catalog)["albumInfo"]["musicBrainzId"], edition);
}

#[test]
fn cached_information_is_sparse_without_trusted_prose_and_never_uses_private_credit_urls() {
    let fixture = Fixture::new();
    let guard = fixture.0.catalog.blocking_read();
    let catalog = guard.as_ref().unwrap();
    let index = Index::new(catalog).unwrap();
    let wanted = opaque_id(catalog, EntityKind::Artist, 0).unwrap();
    let params = Parameters::from_pairs(&[("id", &wanted)]);
    let selection = aede_core::user::AlbumSelection::new(&Default::default(), "alice");
    let empty = dispatch(
        "getArtistInfo2",
        &params,
        &index,
        &Sources::default(),
        &selection,
        &fixture.0,
    )
    .unwrap();
    assert!(empty["artistInfo2"].get("biography").is_none());
    assert_eq!(empty["artistInfo2"]["similarArtist"], json!([]));
    let entity = EntityRef::of(catalog, EntityKind::Artist, 0).unwrap();
    for url in [
        "file:///private/notes",
        "http://127.0.0.1/private",
        "https://user:secret@example.org/article",
    ] {
        let mut sources = Sources::default();
        sources.records.push(SourceRecord {
            key: entity.key.clone(),
            source: aede_core::wikipedia::SOURCE.into(),
            source_id: None,
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                summary: Some(Prose {
                    text: "Do not detach these words from their credit".into(),
                    url: url.into(),
                    lang: "en".into(),
                    licence: "CC BY-SA 4.0".into(),
                }),
                ..Default::default()
            }),
        });
        assert!(
            dispatch(
                "getArtistInfo2",
                &params,
                &index,
                &sources,
                &selection,
                &fixture.0
            )
            .unwrap()["artistInfo2"]
                .get("biography")
                .is_none()
        );
    }
}

#[test]
fn artist_discovery_exposes_one_visible_neighbour_through_both_protocols() {
    use crate::accounts_test_support::{http, login};
    use crate::test_support::{encoded, start_server, test_runtime};
    use aede_core::{
        model::{self, ScannedFile},
        tags::RawTags,
    };
    let fixture = Fixture::new();
    let runtime = test_runtime();
    let files = ["North", "West", "East"]
        .into_iter()
        .map(|name| {
            let mut tags = RawTags::default();
            for (k, v) in [
                ("artist", name),
                ("title", name),
                ("album", name),
                ("genre", "Space Rock"),
            ] {
                tags.insert(k, v)
            }
            ScannedFile {
                path: format!("/library/{name}/song.flac"),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalog = model::build(files, vec!["/library".into()], 1, &[]);
    let seed = EntityRef::of(&catalog, EntityKind::Artist, 0)
        .unwrap()
        .to_token();
    let opaque = opaque_id(&catalog, EntityKind::Artist, 0).unwrap();
    aede_core::store::save_catalog_only(
        &catalog,
        &aede_core::store::catalog_path(&fixture.0.data_dir),
    )
    .unwrap();
    *fixture.0.catalog.blocking_write() = Some(catalog);
    let api_key = key(&fixture, "alice");
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let route = format!(
        "/api/me/v1/presentation/artist-discovery?ref={}",
        encoded(&seed)
    );
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    let session = login(address, "alice");
    let (status, result, _) = http(address, "GET", &route, Some(&session), "");
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["reference"], seed);
    assert_eq!(result["similar"].as_array().unwrap().len(), 2);
    assert_eq!(result["similar"][0]["cover_available"], false);
    assert_eq!(result["linked"], json!([]));
    let invalid = "/api/me/v1/presentation/artist-discovery?ref=track:wrong";
    assert_eq!(http(address, "GET", invalid, Some(&session), "").0, 400);
    for (method, node) in [
        ("getArtistInfo", "artistInfo"),
        ("getArtistInfo2", "artistInfo2"),
    ] {
        let body = json_request(
            address,
            &format!("/rest/{method}?apiKey={api_key}&v=1.16.1&c=test&f=json&id={opaque}&count=1"),
        );
        let rows = &body["subsonic-response"][node]["similarArtist"];
        assert_eq!(rows.as_array().unwrap().len(), 1, "{body}");
        assert_eq!(rows[0]["name"], result["similar"][0]["name"]);
        assert_ne!(rows[0]["id"], opaque);
        assert!(rows[0]["id"].is_string());
        assert!(!rows[0].to_string().contains("/library/"));
    }
    server.abort();
}
