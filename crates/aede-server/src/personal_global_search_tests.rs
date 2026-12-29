use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
use crate::{EntityKind, EntityRef, StoreLock};

#[test]
fn global_search_offers_spelling_only_for_empty_opted_in_text_searches() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let get = |params: &str| {
        let (status, page, _) = http(
            address,
            "GET",
            &format!("/api/me/v1/global-search?{params}"),
            Some(&alice),
            "",
        );
        assert_eq!(status, 200, "{page}");
        page
    };
    let literal = get("q=Balck&kind=albums");
    assert_eq!(literal["groups"]["albums"]["total"], 0);
    assert!(literal.get("approximate").is_none());
    let close = get("q=Balck&music=true&approximate=true");
    assert_eq!(close["approximate"], true);
    assert_eq!(close["q"], "Balck");
    assert_eq!(
        close["groups"]["albums"]["items"][0]["title"],
        "Back in Black"
    );
    assert_eq!(close["groups"]["tracks"]["total"], 0);
    assert_eq!(close["groups"]["release_groups"]["total"], 0);
    assert_eq!(close["collection_expressions"], serde_json::json!({}));
    let later = get("q=Bells&kind=tracks&approximate=true&limit=1&offset=1");
    assert_eq!(later["groups"]["tracks"]["total"], 1);
    assert!(later.get("approximate").is_none());
    assert!(later["collection_expressions"]["tracks"].is_string());
    let track = get("q=Hells%20Blels&kind=tracks&approximate=true");
    assert_eq!(track["approximate"], true);
    assert_eq!(
        track["groups"]["tracks"]["items"][0]["title"],
        "Hells Bells"
    );
    let rule = literal["collection_expressions"]["albums"]
        .as_str()
        .unwrap();
    let saved = get(&format!("q={}&kind=albums&approximate=true", encoded(rule)));
    assert_eq!(saved["groups"]["albums"]["total"], 0);
    assert!(saved.get("approximate").is_none());
    assert_eq!(saved["collection_expressions"]["albums"], rule);
    server.abort();
}

#[test]
fn m2_collections_audit_global_artist_pages_keep_local_names_and_complete_rules() {
    use aede_core::{
        model::{self, ScannedFile},
        sources::{self, ArtistFacts, Confidence, Facts, SourceRecord, Sources},
        store,
        tags::RawTags,
        text,
    };

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let mut catalog = model::build(
        [
            ("Blue Album", "The Blue Players"),
            ("Alias Album", "Blue Ensemble"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (album, artist))| {
            let mut tags = RawTags::default();
            tags.insert("title", "Opening");
            tags.insert("album", album);
            tags.insert("artist", artist);
            ScannedFile {
                path: format!("/music/{index}/opening.flac"),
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
        vec!["/music".into()],
        42,
        &[model::identity::Chosen {
            spelling: text::normalize("Blue Ensemble"),
            filed_as: text::normalize("The Blue Players"),
        }],
    );
    assert_eq!(catalog.artists.len(), 1);
    assert_eq!(catalog.releases.len(), 2);
    catalog.artists[0].sort_name = "Catalogue Filing".into();
    assert_eq!(catalog.artists[0].aliases, ["blue ensemble"]);
    assert!(
        catalog
            .releases
            .iter()
            .all(|release| release.album_artist_id == Some(0))
    );
    let expected_artist = EntityRef::of(&catalog, EntityKind::Artist, 0)
        .unwrap()
        .to_token();
    let expected_tracks: Vec<_> = catalog
        .tracks
        .iter()
        .map(|track| {
            EntityRef::of(&catalog, EntityKind::Track, track.id)
                .unwrap()
                .to_token()
        })
        .collect();
    let path = store::catalog_path(&fixture.0.data_dir);
    store::save_catalog_only(&catalog, &path).unwrap();
    let loaded = store::load_catalog_only(&path).unwrap().unwrap();
    assert_eq!(loaded.artists[0].sort_name, "Catalogue Filing");
    assert_eq!(loaded.artists[0].aliases, ["blue ensemble"]);
    *fixture.0.catalog.blocking_write() = Some(catalog.clone());
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: catalog.artists[0].key.clone(),
        source: sources::ARTIST_DISPLAY.into(),
        source_id: None,
        confidence: Confidence::Identified,
        fetched_at: 1,
        facts: Facts::Artist(ArtistFacts {
            sort_name: Some("Zed Players".into()),
            aliases: vec!["Quiet Stage".into()],
            ..Default::default()
        }),
    });
    let sources_path = sources::sources_path(&fixture.0.data_dir);
    sources::save(&sources, &sources_path).unwrap();
    let before_catalog = std::fs::read(&path).unwrap();
    let before_sources = std::fs::read(&sources_path).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for value in [
        "The Blue Players",
        "Catalogue Filing",
        "Blue Ensemble",
        "Zed Players",
        "Quiet Stage",
        "Unrelated",
    ] {
        for offset in [0, 1] {
            let (status, page, _) = http(
                address,
                "GET",
                &format!(
                    "/api/me/v1/global-search?q={}&kind=artists&offset={offset}&limit=1",
                    encoded(value)
                ),
                Some(&alice),
                "",
            );
            assert_eq!(status, 200, "{page}");
            let expression = page["collection_expressions"]["artists"].as_str().unwrap();
            let (status, complete, _) = http(
                address,
                "GET",
                &format!(
                    "/api/me/v1/global-search?q={}&kind=tracks&limit=50",
                    encoded(expression)
                ),
                Some(&alice),
                "",
            );
            assert_eq!(status, 200, "{complete}");
            let references = |page: &serde_json::Value, group: &str| {
                page["groups"][group]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["reference"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            };
            actual.push((
                value,
                offset,
                page["groups"]["artists"]["total"].as_u64().unwrap(),
                references(&page, "artists"),
                complete["groups"]["tracks"]["total"].as_u64().unwrap(),
                references(&complete, "tracks"),
            ));
            let found = value != "Unrelated";
            expected.push((
                value,
                offset,
                u64::from(found),
                if found && offset == 0 {
                    vec![expected_artist.clone()]
                } else {
                    Vec::new()
                },
                if found { 2 } else { 0 },
                if found {
                    expected_tracks.clone()
                } else {
                    Vec::new()
                },
            ));
        }
    }
    server.abort();
    assert_eq!(std::fs::read(path).unwrap(), before_catalog);
    assert_eq!(std::fs::read(sources_path).unwrap(), before_sources);
    assert_eq!(actual, expected);
}

#[test]
fn global_search_is_literal_owner_scoped_paged_and_read_only() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let title = catalog.tracks[0].title.clone();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let route = format!("/api/me/v1/global-search?q={}&limit=1", encoded(&title));
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    let (status, page, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["groups"]["tracks"]["items"][0]["title"], title);
    assert!(
        page["groups"]["recordings"].is_null(),
        "legacy all is stable"
    );
    let (_, musical, _) = http(
        address,
        "GET",
        &format!("{route}&music=true"),
        Some(&alice),
        "",
    );
    let result = &musical["groups"]["recordings"]["items"][0];
    let reference = result["reference"].as_str().unwrap();
    assert!(reference.starts_with("recording:"));
    assert_eq!(
        result["release"],
        EntityRef::of(&catalog, EntityKind::Release, 0)
            .unwrap()
            .to_token()
    );
    for group in ["works", "recordings", "release_groups"] {
        assert!(musical["groups"][group].is_object());
    }
    let (_, focus, _) = http(
        address,
        "GET",
        &format!("/api/v1/relations?ref={}", encoded(reference)),
        Some(&alice),
        "",
    );
    assert_eq!(focus["reference"], reference);
    assert_eq!(focus["items"][0]["reason"], "tracks");
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/global-search?q=artist%3A%22&kind=tracks",
            Some(&alice),
            ""
        )
        .0,
        200
    );
    for query in [
        "q=",
        "q=test&kind=unknown",
        "q=test&limit=51",
        "q=test&limit=0",
        "q=test&unexpected=1",
        "q=test&kind=albums&music=true",
        "q=test&kind=tracks&music=false",
    ] {
        assert_eq!(
            http(
                address,
                "GET",
                &format!("/api/me/v1/global-search?{query}"),
                Some(&alice),
                ""
            )
            .0,
            400
        );
    }
    let body = r#"{"expression":"title:example"}"#;
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/collection?name=Private%20needle",
            Some(&alice),
            body
        )
        .0,
        200
    );
    let private = "/api/me/v1/global-search?q=needle&kind=collections";
    assert_eq!(
        http(address, "GET", private, Some(&alice), "").1["groups"]["collections"]["total"],
        1
    );
    assert_eq!(
        http(address, "GET", private, Some(&bob), "").1["groups"]["collections"]["total"],
        0
    );
    let next = http(
        address,
        "GET",
        &format!("{route}&offset=1&kind=tracks"),
        Some(&alice),
        "",
    )
    .1;
    assert_eq!(next["groups"]["tracks"]["offset"], 1);
    server.abort();
}

#[test]
fn browse_search_accepts_a_saved_rule_and_returns_literal_collection_choices() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let title = &catalog.tracks[0].title;
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let search = |query: &str, kind: &str| {
        http(
            address,
            "GET",
            &format!("/api/me/v1/global-search?q={}&kind={kind}", encoded(query)),
            Some(&alice),
            "",
        )
    };
    let rule = r#"browse-v1:{"mode":"alphabet","years":[1969,2026],"alphabet":[20,20],"includeUnknownYear":true,"query":"","view":"albums"}"#;
    let (status, page, _) = search(rule, "albums");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["collection_expressions"]["albums"], rule);
    assert!(page["groups"]["albums"].is_object());
    assert_eq!(search("browse-v1:{broken", "albums").0, 400);
    let (_, literal, _) = search(title, "all");
    for kind in ["all", "albums", "artists", "tracks"] {
        let expression = literal["collection_expressions"][kind].as_str().unwrap();
        let parsed = aede_core::query::parse(expression).unwrap();
        let mut data = aede_core::user::UserData::default();
        data.save_collection("alice", kind, expression, 1).unwrap();
        let evaluated = aede_core::query::run(
            &parsed,
            &aede_core::query::Context::new(&catalog, &data, "alice"),
        );
        if kind == "tracks" {
            assert_eq!(
                evaluated.len(),
                literal["groups"]["tracks"]["total"].as_u64().unwrap() as usize
            );
        }
        let (status, projected, _) = search(expression, "tracks");
        assert_eq!(status, 200, "{projected}");
        assert_eq!(projected["groups"]["tracks"]["total"], evaluated.len());
    }
    server.abort();
}

#[test]
fn musical_search_collections_include_linked_tracks_beyond_the_displayed_page() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    for (kind, query) in [
        ("works", catalog.works[0].title.as_str()),
        ("recordings", catalog.recordings[0].title.as_str()),
        ("release_groups", catalog.release_groups[0].title.as_str()),
    ] {
        let (status, page, _) = http(
            address,
            "GET",
            &format!(
                "/api/me/v1/global-search?q={}&kind={kind}&offset=1&limit=1",
                encoded(query)
            ),
            Some(&alice),
            "",
        );
        assert_eq!(status, 200, "{page}");
        let expression = page["collection_expressions"]["tracks"]
            .as_str()
            .expect(kind);
        let rule = aede_core::query::parse(expression).unwrap();
        let data = aede_core::user::UserData::default();
        let tracks = aede_core::query::run(
            &rule,
            &aede_core::query::Context::new(&catalog, &data, "alice"),
        );
        assert!(!tracks.is_empty(), "{kind}");
        assert!(page["groups"][kind]["items"].as_array().unwrap().is_empty());
        aede_core::collections::validate_smart_rule(expression).unwrap();
    }
    server.abort();
}

#[test]
fn all_music_collection_keeps_canonical_only_hits_without_changing_legacy_all() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    for (kind, entity) in [
        ("recordings", EntityKind::Recording),
        ("release_groups", EntityKind::ReleaseGroup),
    ] {
        let query = EntityRef::of(&catalog, entity, 0).unwrap().key;
        for extended in [false, true] {
            let (status, reply, _) = http(
                address,
                "GET",
                &format!(
                    "/api/me/v1/global-search?q={}&music={extended}",
                    encoded(&query)
                ),
                Some(&alice),
                "",
            );
            assert_eq!(status, 200, "{reply}");
            assert_eq!(reply["groups"]["tracks"]["total"], 0);
            if extended {
                assert_eq!(reply["groups"][kind]["total"], 1);
            }
            let expression = reply["collection_expressions"]["all"].as_str().unwrap();
            let data = aede_core::user::UserData::default();
            let tracks = aede_core::query::run(
                &aede_core::query::parse(expression).unwrap(),
                &aede_core::query::Context::new(&catalog, &data, "alice"),
            );
            assert_eq!(!tracks.is_empty(), extended, "{kind}: {expression}");
            let body = serde_json::json!({"expression":expression, "create_only":true}).to_string();
            assert_eq!(
                http(
                    address,
                    "PUT",
                    &format!("/api/me/v1/collection?name={kind}-{extended}"),
                    Some(&alice),
                    &body
                )
                .0,
                200
            );
        }
    }
    server.abort();
}

#[test]
fn collection_name_results_do_not_offer_unrelated_literal_music_rules() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/collection?name=Private%20selection",
            Some(&alice),
            r#"{"expression":"title:example"}"#
        )
        .0,
        200
    );
    let (status, reply, _) = http(
        address,
        "GET",
        "/api/me/v1/global-search?q=Private&kind=collections",
        Some(&alice),
        "",
    );
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["groups"]["collections"]["total"], 1);
    assert!(
        reply["collection_expressions"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    let sources = aede_core::sources::sources_path(&fixture.0.data_dir);
    let damaged = b"unreadable source claims";
    {
        let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
        std::fs::write(&sources, damaged).unwrap();
    }
    let (status, collections, _) = http(
        address,
        "GET",
        "/api/me/v1/global-search?q=Private&kind=collections",
        Some(&alice),
        "",
    );
    assert_eq!(status, 200, "{collections}");
    assert_eq!(collections, reply);
    let (status, all, _) = http(
        address,
        "GET",
        "/api/me/v1/global-search?q=Private",
        Some(&alice),
        "",
    );
    assert_eq!(status, 500, "{all}");
    assert_eq!(all["error"]["code"], "sources_unavailable");
    assert_eq!(std::fs::read(&sources).unwrap(), damaged);
    server.abort();
}
