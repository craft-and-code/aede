use super::*;
use crate::test_support::{
    encoded, json_response, request, sample_state, start_server as start, test_runtime as runtime,
};
use aede_core::model::{
    Artist, AudioFile, Genre, GenreLink, Label, Recording, Release, ReleaseGroup, Track, Work,
};
use aede_core::sources::{ArtistFacts, ReviewDecision, SourceRecord, SourceReview};

#[test]
fn m2_boundaries_audit_album_filters_retain_empty_editions_without_inventing_tracks() {
    use crate::accounts_test_support::{Fixture, http, login};
    use aede_core::{model::ScannedFile, store_lock::StoreLock, tags::RawTags};
    use serde_json::json;

    runtime().block_on(async {
        let fixture = Fixture::new();
        let state = &fixture.0;
        let mut tags = RawTags::default();
        for (key, value) in [
            ("title", "Opening"),
            ("album", "B Full Edition"),
            ("artist", "Main Artist"),
            ("albumartist", "Main Artist"),
            ("label", "Archive Records"),
            ("genre", "Ambient Rock"),
            ("date", "2000"),
        ] {
            tags.insert(key, value);
        }
        let mut catalog = aede_core::model::build(
            vec![ScannedFile {
                path: "/music/full/Opening.flac".into(),
                size: 100,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }],
            vec!["/music".into()],
            42,
            &[],
        );
        let mut empty = catalog.releases[0].clone();
        empty.id = 1;
        empty.title = "A Empty Edition".into();
        empty.key = text::normalize(&empty.title);
        empty.folder = "/music/empty".into();
        empty.track_ids.clear();
        empty.year = Some(2001);
        empty.date = Some("2001".into());
        empty.label_ids = vec![1];
        catalog.releases.push(empty);
        catalog.labels.push(Label {
            id: 1,
            key: "archive".into(),
            name: "Archive".into(),
            ..Default::default()
        });
        catalog.genres.push(Genre {
            id: 1,
            key: "ambient".into(),
            name: "Ambient".into(),
        });
        catalog.genre_links.push(GenreLink {
            entity_kind: EntityKind::Release,
            entity_id: 1,
            genre_id: 1,
        });
        aede_core::model::rebuild_relations(&mut catalog);
        let path = store::catalog_path(&state.data_dir);
        store::save_catalog_only(&catalog, &path).unwrap();
        let loaded = store::load_catalog_only(&path).unwrap().unwrap();
        assert_eq!(store::to_json(&loaded), store::to_json(&catalog));
        assert!(loaded.releases[1].track_ids.is_empty());
        assert!(loaded.tracks_of_genre(1).is_empty());
        let artist = reference(&loaded, EntityKind::Artist, 0).unwrap();
        let label = reference(&loaded, EntityKind::Label, 1).unwrap();
        let other_label = reference(&loaded, EntityKind::Label, 0).unwrap();
        let genre = reference(&loaded, EntityKind::Genre, 1).unwrap();
        let editions: Vec<_> = (0..2)
            .map(|id| reference(&loaded, EntityKind::Release, id).unwrap())
            .collect();
        *state.catalog.write().await = Some(loaded);
        let mut publication = crate::runtime::storage_stamp(&path);
        let (address, server) = start(state.clone()).await;
        let token = login(address, "alice");
        let cases = [
            (
                "unfiltered title",
                "sort=title&order=asc".into(),
                vec![1, 0],
            ),
            ("unfiltered year", "sort=year&order=asc".into(), vec![0, 1]),
            (
                "artist reference",
                format!("artist={}&sort=title&order=asc", encoded(&artist)),
                vec![1, 0],
            ),
            (
                "artist name",
                "artist=Main&sort=title&order=desc".into(),
                vec![0, 1],
            ),
            (
                "label reference",
                format!("label={}", encoded(&label)),
                vec![1],
            ),
            ("label partial", "label=Arch".into(), vec![0, 1]),
            (
                "label exact is also substring",
                "label=Archive".into(),
                vec![0, 1],
            ),
            ("year", "year=2001".into(), vec![1]),
            (
                "genre reference",
                format!("genre={}", encoded(&genre)),
                vec![1],
            ),
            ("genre partial", "genre=Amb".into(), vec![0, 1]),
            (
                "genre exact is also substring",
                "genre=Ambient".into(),
                vec![0, 1],
            ),
            (
                "AND references",
                format!(
                    "artist={}&label={}&genre={}&year=2001",
                    encoded(&artist),
                    encoded(&label),
                    encoded(&genre)
                ),
                vec![1],
            ),
            (
                "AND names",
                "artist=Main&label=Arch&genre=Amb&year=2001".into(),
                vec![1],
            ),
            (
                "AND disjoint year",
                format!("label={}&year=2000", encoded(&label)),
                vec![],
            ),
            (
                "AND disjoint identities",
                format!("genre={}&label={}", encoded(&genre), encoded(&other_label)),
                vec![],
            ),
        ];
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for sqlite in [false, true] {
            if sqlite {
                {
                    let _lock = StoreLock::acquire(&state.data_dir).unwrap();
                    assert!(store::sqlite::migrate(&state.data_dir).unwrap());
                }
                crate::runtime::refresh_catalog(&path, state, &mut publication, &mut None).await;
                assert!(state.catalog.read().await.is_none());
            }
            let catalog_path = store::catalog_path(&state.data_dir);
            let before = std::fs::read(&catalog_path).unwrap();
            for (route, field, value) in [
                (
                    format!("/api/v1/releases?artist={}&year=2001", encoded(&artist)),
                    "total",
                    json!(1),
                ),
                (
                    format!("/api/v1/album?ref={}", encoded(&editions[1])),
                    "tracks",
                    json!([]),
                ),
                (
                    format!("/api/v1/tracks?release={}", encoded(&editions[1])),
                    "total",
                    json!(0),
                ),
            ] {
                let (status, page, _) = http(address, "GET", &route, Some(&token), "");
                assert_eq!(status, 200, "{route}: {page}");
                assert_eq!(page[field], value, "{route}");
            }
            for (name, query, ids) in &cases {
                for offset in 0..=ids.len() {
                    let route = format!("/api/v1/albums?{query}&offset={offset}&limit=1");
                    let (status, page, _) = http(address, "GET", &route, Some(&token), "");
                    let (head_status, head, _) = http(address, "HEAD", &route, Some(&token), "");
                    assert!(head.is_null());
                    let items = page["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|row| row["reference"].as_str().unwrap().to_owned())
                        .collect::<Vec<_>>();
                    actual.push((
                        sqlite,
                        *name,
                        offset,
                        status,
                        head_status,
                        page["total"].as_u64(),
                        items,
                    ));
                    expected.push((
                        sqlite,
                        *name,
                        offset,
                        200,
                        200,
                        Some(ids.len() as u64),
                        ids.iter()
                            .skip(offset)
                            .take(1)
                            .map(|&id| editions[id].clone())
                            .collect::<Vec<_>>(),
                    ));
                }
            }
            for (query, expected_status) in [
                ("artist=Unknown".to_owned(), 404),
                ("label=Unknown".into(), 404),
                ("genre=Unknown".into(), 404),
                (format!("artist={}", encoded(&label)), 400),
                ("year=-1".into(), 400),
            ] {
                for method in ["GET", "HEAD"] {
                    let (status, body, _) = http(
                        address,
                        method,
                        &format!("/api/v1/albums?{query}"),
                        Some(&token),
                        "",
                    );
                    assert_eq!(status, expected_status, "{method} {query}: {body}");
                }
            }
            assert_eq!(std::fs::read(catalog_path).unwrap(), before);
            assert!(!aede_core::sources::sources_path(&state.data_dir).exists());
            assert!(!aede_core::user::user_path(&state.data_dir).exists());
        }
        server.abort();
        assert_eq!(actual, expected);
    });
}

#[tokio::test]
async fn m2_transfer_audit_genre_navigation_retains_direct_empty_editions_in_both_stores() {
    use crate::accounts_test_support::{Fixture, http, login};
    use aede_core::store_lock::StoreLock;

    let fixture = Fixture::new();
    let state = &fixture.0;
    let catalog = Catalog {
        roots: vec!["/library".into()],
        scanned_at: 42,
        artists: vec![Artist {
            id: 0,
            name: "Example Player".into(),
            sort_name: "Example Player".into(),
            key: "example player".into(),
            ..Default::default()
        }],
        releases: vec![Release {
            id: 0,
            title: "Empty Edition".into(),
            key: "empty edition".into(),
            folder: "/library/Empty Edition".into(),
            album_artist_id: Some(0),
            ..Default::default()
        }],
        genres: vec![Genre {
            id: 0,
            name: "Ambient".into(),
            key: "ambient".into(),
        }],
        genre_links: vec![GenreLink {
            entity_kind: EntityKind::Release,
            entity_id: 0,
            genre_id: 0,
        }],
        ..Default::default()
    };
    let path = store::catalog_path(&state.data_dir);
    let mut known = crate::runtime::storage_stamp(&path);
    store::save_catalog_only(&catalog, &path).unwrap();
    let restored = store::load_catalog_only(&path).unwrap().unwrap();
    assert_eq!(restored.releases.len(), 1);
    assert_eq!(restored.genres_of(EntityKind::Release, 0).len(), 1);
    let release = reference(&restored, EntityKind::Release, 0).unwrap();
    let genre = reference(&restored, EntityKind::Genre, 0).unwrap();
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    for sqlite in [false, true] {
        if sqlite {
            let _lock = StoreLock::acquire(&state.data_dir).unwrap();
            assert!(store::sqlite::migrate(&state.data_dir).unwrap());
            drop(_lock);
            crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
        }
        let (address, server) = start(state.clone()).await;
        let release = release.clone();
        let genre = genre.clone();
        tokio::task::spawn_blocking(move || {
            let token = login(address, "alice");
            let read = |method: &str, path: &str| {
                let (status, value, _) = http(address, method, path, Some(&token), "");
                assert_eq!(status, 200, "sqlite={sqlite}, {method} {path}: {value}");
                value
            };
            let albums = read("GET", "/api/v1/albums");
            assert_eq!(albums["total"], 1);
            assert_eq!(albums["items"][0]["reference"], release);
            assert_eq!(albums["items"][0]["track_count"], 0);
            let url = format!("/api/v1/genre?ref={}", encoded(&genre));
            let listed = read("GET", "/api/v1/genres");
            let detail = read("GET", &url);
            assert_eq!(listed["total"], 1);
            assert_eq!(listed["items"][0]["track_count"], 0);
            assert_eq!(detail["tracks"], serde_json::json!([]));
            assert_eq!(
                serde_json::json!({"release_count":listed["items"][0]["release_count"],"releases":detail["releases"]}),
                serde_json::json!({"release_count":1,"releases":[release]}),
                "sqlite={sqlite}: a direct edition genre must not depend on playable tracks"
            );
            assert!(read("HEAD", "/api/v1/genres").is_null());
            assert!(read("HEAD", &url).is_null());
        }).await.unwrap();
        server.abort();
    }
}

#[tokio::test]
async fn playback_clock_preparation_rejects_ambiguous_headers_and_non_track_selectors() {
    use tower::ServiceExt;
    let app = routes().with_state(sample_state());
    for (path, values) in [
        ("/api/v1/track?ref=track:fixture", vec!["0"]),
        ("/api/v1/track?ref=track:fixture", vec!["1", "1"]),
        ("/api/v1/track?name=Example", vec!["1"]),
        ("/api/v1/artist?name=Example", vec!["1"]),
    ] {
        let mut request = Request::builder().uri(path);
        for value in values {
            request = request.header("x-aede-playback-preparation", value);
        }
        let response = app
            .clone()
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let error: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(error["error"]["code"], "invalid_query");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("playback preparation")
        );
    }
}

#[tokio::test]
async fn playback_clock_metadata_reserves_bounded_capacity_without_changing_detail() {
    use tower::ServiceExt;
    let state = sample_state();
    let wanted = {
        let catalog = state.catalog.read().await;
        EntityRef::of(catalog.as_ref().unwrap(), EntityKind::Track, 0)
            .unwrap()
            .to_token()
    };
    let uri = format!("/api/v1/track?ref={}", encoded(&wanted));
    let app = routes().with_state(state.clone());
    let request = |prepare: bool| {
        let mut request = Request::builder().uri(&uri);
        if prepare {
            request = request.header("x-aede-playback-preparation", "1");
        }
        request.body(axum::body::Body::empty()).unwrap()
    };
    let capacity = state.inspection_slots.available_permits();
    let held = state
        .inspection_slots
        .clone()
        .acquire_many_owned(capacity.try_into().unwrap())
        .await
        .unwrap();
    assert_eq!(
        app.clone().oneshot(request(false)).await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    let preparation_capacity = state.playback_preparation_slots.available_permits();
    let preparations = state
        .playback_preparation_slots
        .clone()
        .acquire_many_owned(preparation_capacity.try_into().unwrap())
        .await
        .unwrap();
    let mut pending = Box::pin(app.clone().oneshot(request(true)));
    std::future::poll_fn(|cx| {
        assert!(
            pending.as_mut().poll(cx).is_pending(),
            "explicit playback clock preparation must wait for admission"
        );
        std::task::Poll::Ready(())
    })
    .await;
    drop(preparations);
    let response = pending.await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let prepared: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(state.inspection_slots.available_permits(), 0);
    assert_eq!(
        state.playback_preparation_slots.available_permits(),
        preparation_capacity
    );
    drop(held);
    let response = app.oneshot(request(false)).await.unwrap();
    let mut ordinary: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        ordinary.as_object_mut().unwrap().remove("external_credits"),
        Some(serde_json::json!([]))
    );
    let coverage = ordinary
        .as_object_mut()
        .unwrap()
        .remove("credit_status")
        .unwrap();
    assert!(matches!(
        coverage.as_str(),
        Some("waiting" | "unidentified")
    ));
    assert!(prepared.get("credit_status").is_none());
    assert!(
        prepared.get("external_credits").is_none(),
        "clock preparation does not load source evidence"
    );
    assert!(prepared.get("track_versions").is_none());
    assert_eq!(
        ordinary.as_object_mut().unwrap().remove("track_versions"),
        Some(
            serde_json::json!({"same_recording":{"items":[],"total":0},"same_work":{"items":[],"total":0}})
        ),
    );
    assert_eq!(prepared, ordinary);
    assert_eq!(prepared["reference"], wanted);
    assert_eq!(state.inspection_slots.available_permits(), capacity);
}

pub(super) async fn fixture() -> ApiState {
    let state = sample_state();
    {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.artists[0].key = text::normalize(&catalog.artists[0].name);
        catalog.artists[0].mbid = Some("artist-1".into());
        catalog.artists[0].aliases = vec!["accadacca".into()];
        catalog.artists.push(Artist {
            id: 1,
            name: "AC/DC Tribute".into(),
            sort_name: "AC/DC Tribute".into(),
            key: text::normalize("AC/DC Tribute"),
            ..Default::default()
        });
        catalog.releases[0].key = "back in black".into();
        catalog.releases[0].year = Some(1980);
        catalog.releases[0].folder = "/music/album".into();
        catalog.labels[0].key = "atlantic".into();
        catalog.genres[0].key = "rock".into();
        catalog.works[0].key = "hells bells".into();
        catalog.recordings[0].key = "hells bells".into();
        catalog.release_groups[0].key = "back in black".into();
        catalog.labels.push(Label {
            id: 1,
            name: "Roadrunner".into(),
            key: "roadrunner".into(),
            ..Default::default()
        });
        catalog.genres.push(Genre {
            id: 1,
            name: "Hard Rock".into(),
            key: "hard rock".into(),
        });
        catalog.works.push(Work {
            id: 1,
            title: "Hells Bells Live".into(),
            key: "hells bells live".into(),
            mbid: "work-2".into(),
            recording_ids: vec![2],
        });
        catalog.release_groups.push(ReleaseGroup {
            id: 1,
            title: "Black Album".into(),
            key: "black album".into(),
            mbid: "group-2".into(),
            release_ids: vec![1],
        });
        for (id, title, track_title, year, artist, label) in [
            (1, "Black Album", "Other Song", 1991, 1, 1),
            (2, "Back in Black Live", "Hells Bells Live", 1990, 0, 0),
        ] {
            catalog.files.push(AudioFile {
                id,
                path: format!("/music/album-{id}/01.flac"),
                size: 100,
                ..Default::default()
            });
            catalog.tracks.push(Track {
                id,
                file_id: id,
                release_id: Some(id),
                recording_id: id,
                title: track_title.into(),
                ..Default::default()
            });
            catalog.recordings.push(Recording {
                id,
                title: track_title.into(),
                key: text::normalize(track_title),
                mbid: Some(format!("recording-{id}")),
                track_ids: vec![id],
                work_ids: if id == 2 { vec![1] } else { vec![] },
                ..Default::default()
            });
            catalog.releases.push(Release {
                id,
                title: title.into(),
                key: text::normalize(title),
                album_artist_id: Some(artist),
                year: Some(year),
                label_ids: vec![label],
                track_ids: vec![id],
                release_group_id: Some(if id == 1 { 1 } else { 0 }),
                folder: format!("/music/album-{id}"),
                ..Default::default()
            });
            catalog.genre_links.push(GenreLink {
                genre_id: 1,
                entity_kind: EntityKind::Track,
                entity_id: id,
            });
        }
    }
    state
}

fn response_json(response: &str) -> serde_json::Value {
    serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
fn track_detail_preserves_credit_instruments_and_attribution() {
    runtime().block_on(async {
        let state = fixture().await;
        {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.releases[0].year = Some(2004);
            catalog.credits.push(aede_core::model::Credit {
                artist_id: catalog.artists[0].id,
                entity_kind: EntityKind::Track,
                entity_id: catalog.tracks[0].id,
                role: "instrument".into(),
                credited_as: Some("Guest musician".into()),
                attributes: vec![aede_core::model::CreditAttribute {
                    id: Some("keyboard-id".into()),
                    name: "keyboard".into(),
                    value: None,
                    credited_as: Some("electric piano".into()),
                }],
                began: Some("1991".into()),
                ended: None,
                order: Some(2),
                source: "tags".into(),
                source_id: None,
            });
        }
        let (address, server) = start(state).await;
        let detail = json_response(address, "/api/v1/track?name=Hells%20Bells");
        assert_eq!(detail["album_year"], 2004);
        let credit = detail["credits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|credit| credit["role"] == "instrument")
            .unwrap();
        assert_eq!(credit["attributes"][0]["name"], "keyboard");
        assert_eq!(credit["attributes"][0]["credited_as"], "electric piano");
        assert_eq!(credit["attributes"][0]["id"], "keyboard-id");
        assert!(credit["attributes"][0]["value"].is_null());
        assert_eq!(credit["credited_as"], "Guest musician");
        assert_eq!(credit["began"], "1991");
        assert_eq!(credit["order"], 2);
        assert_eq!(credit["source"], "tags");
        assert!(credit["source_id"].is_null());
        server.abort();
    });
}

#[test]
fn track_detail_exposes_complete_attributed_analysis() {
    runtime().block_on(async {
        let state = fixture().await;
        let source_data = aede_core::json::parse(
            r#"{"integrated_lufs":-14.2,"local_phase":{"bands":[{"low_hz":20,"correlation":0.82}]}}"#,
        )
        .unwrap();
        {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.files[0].properties.codec = "flac".into();
            catalog.files[0].tags.insert("mood".into(), vec!["electric".into()]);
            catalog.files[0].tags.insert("lyrics".into(), vec!["original control words".into()]);
            catalog.tracks[0].track_no = Some(1);
            let file = &catalog.files[0];
            catalog.analyses.push(aede_core::analysis::FileAnalysis {
                path: file.path.clone(),
                source: "flaccompagnon".into(),
                size_bytes: file.size,
                modified_unix: file.mtime,
                source_data: Some(source_data),
                ..Default::default()
            });
        }
        let (address, server) = start(state).await;
        let detail = json_response(address, "/api/v1/track?name=Hells%20Bells");
        assert_eq!(detail["properties"]["codec"], "flac");
        assert_eq!(detail["tags"]["mood"][0], "electric");
        assert!(detail["credits"].is_array());
        assert_eq!(detail["track_no"], 1);
        assert_eq!(detail["lyrics_available"], true);
        assert_eq!(detail["analyses"][0]["source"], "flaccompagnon");
        assert_eq!(detail["analyses"][0]["stale"], false);
        assert_eq!(detail["analyses"][0]["source_data"]["local_phase"]["bands"][0]["correlation"], 0.82);
        server.abort();
    });
}

#[test]
fn singular_navigation_prefers_exact_names_and_returns_usable_ambiguity_candidates() {
    runtime().block_on(async {
        let (address, server) = start(fixture().await).await;
        for (route, name, kind) in [
            ("album", "Back in Black", "release"),
            ("track", "Hells Bells", "track"),
            ("artist", "AC/DC", "artist"),
            ("genre", "Rock", "genre"),
            ("label", "Atlantic", "label"),
            ("work", "Hells Bells", "work"),
            ("release-group", "Back in Black", "release_group"),
            ("recording", "Hells Bells", "recording"),
        ] {
            let detail = json_response(address, &format!("/api/v1/{route}?name={}", encoded(name)));
            assert_eq!(detail["kind"], kind, "{route}");
            let by_reference = json_response(
                address,
                &format!(
                    "/api/v1/{route}?ref={}",
                    encoded(detail["reference"].as_str().unwrap())
                ),
            );
            assert_eq!(detail, by_reference, "{route}");
            let legacy = json_response(
                address,
                &format!(
                    "/api/v1/entities?ref={}",
                    encoded(detail["reference"].as_str().unwrap())
                ),
            );
            for (key, value) in legacy.as_object().unwrap() {
                assert_eq!(&detail[key], value, "{route}.{key}");
            }
        }
        let alias = json_response(address, "/api/v1/artist?name=accadacca");
        assert_eq!(alias["name"], "AC/DC");
        let ambiguous = request(address, "/api/v1/album?name=Black");
        assert!(ambiguous.starts_with("HTTP/1.1 409"), "{ambiguous}");
        let error = response_json(&ambiguous);
        assert_eq!(error["error"]["code"], "ambiguous_entity");
        let candidates = error["error"]["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 3);
        for candidate in candidates {
            let selected = json_response(
                address,
                &format!(
                    "/api/v1/album?ref={}",
                    encoded(candidate["reference"].as_str().unwrap())
                ),
            );
            assert_eq!(selected["title"], candidate["name"]);
        }
        for route in [
            "album",
            "track",
            "artist",
            "genre",
            "label",
            "work",
            "release-group",
            "recording",
            "from",
        ] {
            let missing = request(address, &format!("/api/v1/{route}?name=not-in-library"));
            assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");
        }
        server.abort();
    });
}

#[test]
fn singular_navigation_opens_symbol_only_titles_and_names() {
    runtime().block_on(async {
        let state = fixture().await;
        {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.tracks[0].title = "!!!".into();
            catalog.tracks[1].title = "???".into();
            catalog.tracks[2].title = "Other!!!".into();
            catalog.releases[0].title = "!!!".into();
            catalog.releases[1].title = "???".into();
            catalog.recordings[0].title = "!!!".into();
            catalog.labels[0].name = "!!!".into();
            catalog.labels[1].name = "???".into();
            catalog.genres[0].name = "!!!".into();
            catalog.works[0].title = "!!!".into();
            catalog.release_groups[0].title = "!!!".into();
        }
        let (address, server) = start(state.clone()).await;
        let found = json_response(address, &format!("/api/v1/search?q={}", encoded("!!!")));
        let hits = found["items"].as_array().unwrap();
        for (route, kind, field) in [
            ("track", "track", "title"),
            ("album", "release", "title"),
            ("recording", "recording", "title"),
            ("label", "label", "name"),
            ("genre", "genre", "name"),
            ("work", "work", "title"),
            ("release-group", "release_group", "title"),
        ] {
            let hit = hits
                .iter()
                .find(|hit| hit["kind"] == kind && hit["name"] == "!!!")
                .expect("the literal name is already present in search");
            let detail = json_response(
                address,
                &format!("/api/v1/{route}?name={}", encoded(" !!! ")),
            );
            assert_eq!(detail[field], "!!!", "{route}");
            assert_eq!(detail["reference"], hit["reference"], "{route}");
        }
        let missing = request(address, &format!("/api/v1/track?name={}", encoded("!")));
        assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");
        let blank = request(address, &format!("/api/v1/track?name={}", encoded("  ")));
        assert!(blank.starts_with("HTTP/1.1 400"), "{blank}");

        state.catalog.write().await.as_mut().unwrap().tracks[1].title = "!!!".into();
        let ambiguous = request(address, &format!("/api/v1/track?name={}", encoded("!!!")));
        assert!(ambiguous.starts_with("HTTP/1.1 409"), "{ambiguous}");
        assert_eq!(
            response_json(&ambiguous)["error"]["candidates"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        server.abort();
    });
}

#[test]
fn m1_audit_legacy_case_split_work_and_group_names_refuse_identity_ambiguity_explicitly() {
    runtime().block_on(async {
        let state = fixture().await;
        {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            let work = "abcdefab-cdef-4abc-8def-abcdefabcdef";
            catalog.works[0].mbid = work.to_ascii_uppercase();
            catalog.works[1].mbid = work.into();
            let group = "12345678-1234-4234-8234-123456789abc";
            catalog.release_groups[0].mbid = group.to_ascii_uppercase();
            catalog.release_groups[1].mbid = group.into();
        }
        let (address, server) = start(state.clone()).await;
        for (route, name, reference) in [
            (
                "work",
                "Hells Bells",
                "work:abcdefab-cdef-4abc-8def-abcdefabcdef",
            ),
            (
                "release-group",
                "Back in Black",
                "release_group:12345678-1234-4234-8234-123456789abc",
            ),
        ] {
            for query in [
                format!("name={}", encoded(name)),
                format!("ref={}", encoded(reference)),
            ] {
                let response = request(address, &format!("/api/v1/{route}?{query}"));
                assert!(response.starts_with("HTTP/1.1 409"), "{route}: {response}");
                let body = response_json(&response);
                assert_eq!(body["error"]["code"], "ambiguous_entity");
                assert!(
                    body["error"]["message"]
                        .as_str()
                        .unwrap()
                        .contains("aede scan")
                );
            }
        }
        let guard = state.catalog.read().await;
        assert_ne!(
            guard.as_ref().unwrap().works[0].mbid,
            guard.as_ref().unwrap().works[1].mbid,
            "the compatibility refusal cannot rewrite the retained catalogue"
        );
        server.abort();
    });
}

#[tokio::test]
async fn m2_navigation_audit_identifier_casing_cannot_select_an_exact_title_homonym() {
    use aede_core::{model::ScannedFile, tags::RawTags};
    use tower::ServiceExt;
    let recording = "abcdefab-1111-4111-8111-111111111111";
    let work = "abcdefab-2222-4222-8222-222222222222";
    let group = "abcdefab-3333-4333-8333-333333333333";
    let files = [
        (
            "a",
            "First performance",
            recording,
            "First composition",
            work,
            "First album",
            group,
        ),
        (
            "b",
            recording,
            "bbbbbbbb-1111-4111-8111-111111111111",
            work,
            "bbbbbbbb-2222-4222-8222-222222222222",
            group,
            "bbbbbbbb-3333-4333-8333-333333333333",
        ),
    ]
    .into_iter()
    .map(
        |(folder, title, recording, work_title, work, album, group)| {
            let mut tags = RawTags::default();
            for (key, value) in [
                ("artist", "Example Player"),
                ("albumartist", "Example Player"),
                ("title", title),
                ("musicbrainz_recordingid", recording),
                ("work", work_title),
                ("musicbrainz_workid", work),
                ("album", album),
                ("musicbrainz_releasegroupid", group),
            ] {
                tags.insert(key, value);
            }
            ScannedFile {
                path: format!("/music/{folder}/01.flac"),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        },
    )
    .collect();
    let catalog = aede_core::model::build(files, vec!["/music".into()], 1, &[]);
    let selections: Vec<_> = [
        ("recording", EntityKind::Recording, recording),
        ("work", EntityKind::Work, work),
        ("release-group", EntityKind::ReleaseGroup, group),
    ]
    .into_iter()
    .map(|(route, kind, mbid)| {
        assert_eq!(entity_mbid(&catalog, kind, 0), Some(mbid));
        assert_eq!(entity_name(&catalog, kind, 1), Some(mbid));
        let references = [0, 1].map(|id| EntityRef::of(&catalog, kind, id).unwrap().to_token());
        (route, mbid, references)
    })
    .collect();
    let state = sample_state();
    *state.catalog.write().await = Some(catalog);
    let app = routes().with_state(state);
    let mut selected_homonyms = Vec::new();
    for (route, mbid, references) in &selections {
        for method in ["GET", "HEAD"] {
            for name in [mbid.to_string(), mbid.to_ascii_uppercase()] {
                let path = format!("/api/v1/{route}?name={}", encoded(&name));
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(path)
                            .body(axum::body::Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = response.status();
                let body = axum::body::to_bytes(response.into_body(), 100_000)
                    .await
                    .unwrap();
                if method == "HEAD" {
                    assert!(body.is_empty());
                }
                if status != StatusCode::CONFLICT {
                    selected_homonyms.push((
                        route,
                        method,
                        name,
                        status,
                        String::from_utf8_lossy(&body).into_owned(),
                    ));
                } else if method == "GET" {
                    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(value["error"]["code"], "ambiguous_entity");
                    let candidates: BTreeSet<_> = value["error"]["candidates"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|candidate| candidate["reference"].as_str().unwrap())
                        .collect();
                    assert_eq!(candidates, references.iter().map(String::as_str).collect());
                }
            }
            for reference in references {
                let path = format!("/api/v1/{route}?ref={}", encoded(reference));
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(path)
                            .body(axum::body::Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let body = axum::body::to_bytes(response.into_body(), 100_000)
                    .await
                    .unwrap();
                if method == "HEAD" {
                    assert!(body.is_empty());
                } else {
                    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(value["reference"], *reference);
                }
            }
        }
    }
    for (route, mbid) in [("works", work), ("release-groups", group)] {
        for (selector, total) in [(mbid.to_string(), 1), (mbid.to_ascii_uppercase(), 0)] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/{route}?mbid={selector}"))
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let value: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 100_000)
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                value["total"], total,
                "exact mbid list filters retain their case-sensitive contract"
            );
        }
    }
    assert!(
        selected_homonyms.is_empty(),
        "identifier spelling selected a different exact-title identity (route, method, name, status, body): {selected_homonyms:?}"
    );
}

#[test]
fn album_reference_filters_do_not_expand_to_homonymous_artists_or_labels() {
    runtime().block_on(async {
        let state = fixture().await;
        {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.artists[1].name = catalog.artists[0].name.clone();
            catalog.artists[1].key = "mbid:other-artist".into();
            catalog.labels[1].name = catalog.labels[0].name.clone();
            catalog.labels[1].key = "mbid:other-label".into();
        }
        let (address, server) = start(state).await;
        for (field, selected, other) in [
            ("artist", "artist:ac dc", "artist:mbid:other-artist"),
            ("label", "label:atlantic", "label:mbid:other-label"),
        ] {
            let page = json_response(
                address,
                &format!("/api/v1/albums?{field}={}", encoded(selected)),
            );
            assert_eq!(page["total"], 2, "{field} must preserve identity");
            let other = json_response(
                address,
                &format!("/api/v1/albums?{field}={}", encoded(other)),
            );
            assert_eq!(other["total"], 1);
            assert_eq!(other["items"][0]["title"], "Black Album");
        }
        let composed = json_response(
            address,
            "/api/v1/albums?artist=artist%3Aac%20dc&genre=hard&label=Atlantic&year=1990",
        );
        assert_eq!(composed["total"], 1);
        assert_eq!(composed["items"][0]["title"], "Back in Black Live");
        assert_eq!(
            json_response(address, "/api/v1/albums?artist=AC%2FDC")["total"],
            3
        );
        server.abort();
    });
}

#[test]
fn catalog_lists_compose_cli_filters_before_sorting_and_pagination() {
    runtime().block_on(async {
        let (address, server) = start(fixture().await).await;
        let albums = json_response(address, "/api/v1/albums?artist=AC%2FDC&genre=rock&label=Atlantic&sort=year&order=desc&limit=1&offset=1");
        assert_eq!(albums["total"], 2);
        assert_eq!(albums["offset"], 1);
        assert_eq!(albums["limit"], 1);
        assert_eq!(albums["items"][0]["title"], "Back in Black");
        let exact_artist = json_response(address, "/api/v1/albums?artist=artist%3Aac%20dc&sort=year");
        assert_eq!(exact_artist["total"], 2);
        let year = json_response(address, "/api/v1/albums?year=1991&name=Black");
        assert_eq!(year["total"], 1);
        assert_eq!(year["items"][0]["title"], "Black Album");
        assert_eq!(json_response(address, "/api/v1/albums?offset=99")["items"], serde_json::json!([]));
        assert_eq!(json_response(address, "/api/v1/albums")["items"], json_response(address, "/api/v1/releases")["items"]);
        for route in ["genres", "labels", "works", "release-groups"] {
            let page = json_response(address, &format!("/api/v1/{route}?sort=name&order=desc&limit=1"));
            assert_eq!(page["total"], 2, "{route}");
            assert_eq!(page["items"].as_array().unwrap().len(), 1);
            assert_eq!(page["scanned_at"], 1_700_000_000);
        }
        let genre = json_response(address, "/api/v1/genres?q=hard");
        assert_eq!(genre["items"][0]["track_count"], 2);
        assert_eq!(genre["total"], 1);
        let work = json_response(address, "/api/v1/works?mbid=work-2");
        assert_eq!(work["items"][0]["title"], "Hells Bells Live");
        assert_eq!(work["total"], 1);
        server.abort();
    });
}

#[test]
fn navigation_rejects_unsupported_duplicate_and_incompatible_options() {
    runtime().block_on(async {
        let state = fixture().await;
        let track = {
            let guard = state.catalog.read().await;
            EntityRef::of(guard.as_ref().unwrap(), EntityKind::Track, 0)
                .unwrap()
                .to_token()
        };
        let relations = format!("/api/v1/relations?ref={}", encoded(&track));
        let (address, server) = start(state).await;
        for path in [
            "/api/v1/album",
            "/api/v1/album?name=",
            "/api/v1/album?name=Black&ref=release%3Ax",
            "/api/v1/album?name=Black&name=Black",
            "/api/v1/album?ref=artist%3Aac%2Fdc",
            "/api/v1/artist?name=AC%2FDC&fetch=true",
            "/api/v1/albums?name=Black&q=Black",
            "/api/v1/albums?sort=size",
            "/api/v1/albums?year=-1",
            "/api/v1/albums?year=4294967296",
            "/api/v1/albums?limit=0",
            "/api/v1/albums?offset=%2B1",
            "/api/v1/albums?genre=",
            "/api/v1/genres?artist=AC%2FDC",
            "/api/v1/genres?mbid=x",
            "/api/v1/labels?sort=year",
            "/api/v1/works?limit=201",
            "/api/v1/release-groups?unknown=true",
        ] {
            let response = request(address, path);
            assert!(response.starts_with("HTTP/1.1 400"), "{path}: {response}");
        }
        for method in ["GET", "HEAD"] {
            let valid = crate::test_support::request_method(address, method, &relations);
            assert!(valid.starts_with("HTTP/1.1 200"), "{method}: {valid}");
            if method == "HEAD" {
                assert_eq!(valid.split_once("\r\n\r\n").unwrap().1, "");
            }
            for flag in ["metadata_only", "full_relations"] {
                for value in ["true", "false"] {
                    let path = format!("{relations}&{flag}={value}");
                    let response = crate::test_support::request_method(address, method, &path);
                    assert!(
                        response.starts_with("HTTP/1.1 400"),
                        "{method} {path}: {response}"
                    );
                    if method == "GET" {
                        assert_eq!(response_json(&response)["error"]["code"], "invalid_query");
                    } else {
                        assert_eq!(response.split_once("\r\n\r\n").unwrap().1, "");
                    }
                }
            }
        }
        let missing = request(address, "/api/v1/albums?genre=not-a-genre");
        assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");
        server.abort();
    });
}

#[test]
fn artist_mbid_reference_aliases_retain_canonical_origin_attribution() {
    runtime().block_on(async {
        let state = fixture().await;
        let dir = state.data_dir.clone();
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: text::normalize("AC/DC"),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("artist-1".into()),
            fetched_at: 123,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                country_code: Some("AU".into()),
                active: Some(false),
                kind: Some("Group".into()),
                began: Some("1987".into()),
                ended: Some("2018-06".into()),
                homepage: Some("https://example.org/".into()),
                ..Default::default()
            }),
        });
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        let before = std::fs::read(sources::sources_path(&dir)).unwrap();
        let (address, server) = start(state).await;
        for route in ["artist", "from"] {
            let named = json_response(address, &format!("/api/v1/{route}?name=AC%2FDC"));
            let alias = json_response(
                address,
                &format!("/api/v1/{route}?ref=artist%3Ambid%3Aartist-1"),
            );
            assert_eq!(alias["origin"], named["origin"], "{route}");
            assert_eq!(alias["reference"], named["reference"]);
            assert_eq!(alias["origin"]["country_code"], "AU");
            if route == "artist" {
                assert_eq!(alias["activity"], named["activity"]);
                assert_eq!(alias["activity"]["active"], false);
                assert_eq!(alias["activity"]["kind"], "Group");
                assert_eq!(alias["activity"]["began"], "1987");
                assert_eq!(alias["activity"]["ended"], "2018-06");
                assert_eq!(alias["activity"]["homepage"], "https://example.org/");
                assert_eq!(alias["activity"]["source_id"], "artist-1");
            }
        }
        assert_eq!(std::fs::read(sources::sources_path(&dir)).unwrap(), before);
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn artist_detail_and_from_reuse_an_identity_compatible_legacy_claim() {
    runtime().block_on(async {
        let state = fixture().await;
        let dir = state.data_dir.clone();
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: "mbid:artist-1".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("artist-1".into()),
            fetched_at: 123,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                country_code: Some("AU".into()),
                active: Some(true),
                ..Default::default()
            }),
        });
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        let (address, server) = start(state).await;
        let artist = json_response(address, "/api/v1/artist?name=AC%2FDC");
        let origin = json_response(address, "/api/v1/from?name=AC%2FDC");
        assert_eq!(artist["origin"], origin["origin"]);
        assert_eq!(artist["origin"]["country_code"], "AU");
        assert_eq!(artist["origin"]["attribution"]["fetched_at"], 123);
        assert_eq!(artist["activity"]["active"], true);
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn artist_origin_is_explicit_attributed_local_and_never_guessed() {
    runtime().block_on(async {
        let state = fixture().await;
        let dir = state.data_dir.clone();
        let (address, server) = start(state).await;
        let absent = json_response(address, "/api/v1/from?name=AC%2FDC");
        assert_eq!(absent["origin"]["status"], "unknown");
        assert!(absent["origin"]["country_code"].is_null());
        assert!(
            absent["origin"]["message"]
                .as_str()
                .unwrap()
                .contains("No MusicBrainz")
        );
        assert!(
            !dir.exists(),
            "a GET with missing information must not fetch or persist anything"
        );
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: text::normalize("AC/DC"),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("artist-1".into()),
            fetched_at: 123,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts::default()),
        });
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        let unknown = json_response(address, "/api/v1/artist?name=AC%2FDC");
        assert_eq!(unknown["origin"]["status"], "unknown");
        assert_eq!(unknown["origin"]["attribution"]["source"], "musicbrainz");
        assert!(
            unknown["origin"]["message"]
                .as_str()
                .unwrap()
                .contains("supplied no country")
        );
        held.records[0].facts = Facts::Artist(ArtistFacts {
            area: Some(" Australia ".into()),
            country_code: Some(" au ".into()),
            ..Default::default()
        });
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        std::fs::write(
            dir.join("user.json"),
            "private annotations must not be read or exposed",
        )
        .unwrap();
        let before = std::fs::read(sources::sources_path(&dir)).unwrap();
        let known = json_response(address, "/api/v1/artist?name=AC%2FDC");
        assert_eq!(known["origin"]["status"], "known");
        assert_eq!(known["origin"]["country_code"], "AU");
        assert_eq!(known["origin"]["area"], "Australia");
        assert_eq!(known["origin"]["attribution"]["fetched_at"], 123);
        assert_eq!(known["origin"]["attribution"]["source_id"], "artist-1");
        assert_eq!(std::fs::read(sources::sources_path(&dir)).unwrap(), before);
        assert!(!known.to_string().contains("private annotations"));
        held.records[0].confidence = Confidence::Matched(95);
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        let untrusted = json_response(address, "/api/v1/from?name=AC%2FDC");
        assert_eq!(untrusted["origin"]["status"], "unknown");
        assert!(untrusted["origin"]["country_code"].is_null());
        assert_eq!(untrusted["origin"]["attribution"]["trusted"], false);
        held.set_review(SourceReview {
            entity: held.records[0].entity(),
            source: sources::MUSICBRAINZ.into(),
            source_id: held.records[0].source_id.clone(),
            decision: ReviewDecision::Accepted,
            reviewed_at: 124,
        });
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        let accepted = json_response(address, "/api/v1/from?name=AC%2FDC");
        assert_eq!(accepted["origin"]["status"], "known");
        assert_eq!(accepted["origin"]["attribution"]["confidence"], "matched");
        assert_eq!(accepted["origin"]["attribution"]["match_score"], 95);
        assert_eq!(accepted["origin"]["attribution"]["trusted"], true);
        held.reviews.clear();
        held.records[0].source_id = Some("a-different-artist".into());
        held.records[0].confidence = Confidence::Identified;
        sources::save(&held, &sources::sources_path(&dir)).unwrap();
        let conflicting = json_response(address, "/api/v1/from?name=AC%2FDC");
        assert_eq!(conflicting["origin"]["status"], "unknown");
        assert!(conflicting["origin"]["area"].is_null());
        assert_eq!(conflicting["origin"]["attribution"]["trusted"], false);
        std::fs::write(sources::sources_path(&dir), "corrupt").unwrap();
        let unreadable = request(address, "/api/v1/from?name=AC%2FDC");
        assert!(unreadable.starts_with("HTTP/1.1 500"), "{unreadable}");
        assert_eq!(
            response_json(&unreadable)["error"]["code"],
            "sources_unavailable"
        );
        server.abort();
        std::fs::remove_file(sources::sources_path(&dir)).unwrap();
        std::fs::remove_file(dir.join("user.json")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    });
}

#[test]
fn navigation_shares_the_inspection_budget_and_keeps_status_available() {
    runtime().block_on(async {
        let state = fixture().await;
        let slots = state.inspection_slots.clone();
        let permits = slots.try_acquire_many(2).unwrap();
        let (address, server) = start(state).await;
        for path in [
            "/api/v1/albums",
            "/api/v1/artist?name=AC%2FDC",
            "/api/v1/from?name=AC%2FDC",
            "/api/v1/genres",
            "/api/v1/artists",
            "/api/v1/releases",
            "/api/v1/tracks",
            "/api/v1/recordings",
            "/api/v1/entities?ref=artist%3Aac%2Fdc",
        ] {
            let response = request(address, path);
            assert!(response.starts_with("HTTP/1.1 429"), "{response}");
            assert_eq!(response_json(&response)["error"]["code"], "inspection_busy");
        }
        assert_eq!(json_response(address, "/api/v1/status")["status"], "ok");
        drop(permits);
        assert_eq!(json_response(address, "/api/v1/albums")["total"], 3);
        server.abort();
    });
}

#[test]
fn catalog_navigation_bounds_search_text_before_lookup() {
    runtime().block_on(async {
        let (address, server) = start(fixture().await).await;
        let oversized = "x".repeat(2049);
        for selector in [
            "/api/v1/artists?q=",
            "/api/v1/releases?q=",
            "/api/v1/tracks?q=",
            "/api/v1/recordings?q=",
            "/api/v1/albums?name=",
            "/api/v1/albums?artist=",
            "/api/v1/artist?name=",
            "/api/v1/from?name=",
            "/api/v1/genres?q=",
        ] {
            let response = request(address, &format!("{selector}{oversized}"));
            assert!(
                response.starts_with("HTTP/1.1 400"),
                "{selector}: {response}"
            );
            assert_eq!(response_json(&response)["error"]["code"], "invalid_query");
        }
        assert_eq!(
            json_response(address, "/api/v1/albums?name=Black")["total"],
            3
        );
        server.abort();
    });
}

#[test]
fn label_prose_keeps_source_language_and_licence_without_fetching() {
    use aede_core::sources::{LabelFacts, Prose};
    let state = sample_state();
    let catalog = state.catalog.blocking_read();
    let catalog = catalog.as_ref().unwrap();
    let reference = EntityRef::of(catalog, EntityKind::Label, 0).unwrap();
    let mut sources = Sources::default();
    assert!(label_biography(catalog, &reference, &sources).is_none());
    sources.set(SourceRecord {
        key: reference.key.clone(),
        source: "discogs".into(),
        source_id: Some("42".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts {
            summary: Some(Prose {
                text: "Independent label.".into(),
                url: "https://example.org/label".into(),
                lang: "en".into(),
                licence: "Attributed terms".into(),
            }),
            ..Default::default()
        }),
    });
    let prose = label_biography(catalog, &reference, &sources).unwrap();
    assert_eq!(prose["text"], "Independent label.");
    assert_eq!(prose["source"], "discogs");
    assert_eq!(prose["lang"], "en");
    assert_eq!(prose["licence"], "Attributed terms");
    runtime().block_on(async {
        let state = fixture().await;
        let directory = state.data_dir.clone();
        sources.records[0].key = "atlantic".into();
        sources.records[0].fetched_at = aede_core::clock::now_seconds();
        std::fs::create_dir_all(&directory).unwrap();
        aede_core::sources::save(&sources, &aede_core::sources::sources_path(&directory)).unwrap();
        let (address, server) = start(state).await;
        let detail = json_response(address, "/api/v1/label?name=Atlantic");
        assert_eq!(detail["biography"], prose);
        assert_eq!(detail["releases"].as_array().unwrap().len(), 2);
        sources.records[0].fetched_at = 1;
        aede_core::sources::save(&sources, &aede_core::sources::sources_path(&directory)).unwrap();
        assert!(json_response(address, "/api/v1/label?name=Atlantic")["biography"].is_null());
        server.abort();
        std::fs::remove_dir_all(directory).unwrap();
    });
}

#[test]
fn label_album_count_order_is_applied_before_pagination_and_refuses_other_kinds() {
    runtime().block_on(async {
        let state = fixture().await;
        let (address, server) = start(state).await;
        for (order, expected) in [("asc", "Roadrunner"), ("desc", "Atlantic")] {
            let page = json_response(
                address,
                &format!("/api/v1/labels?sort=albums&order={order}&limit=1"),
            );
            assert_eq!(page["items"][0]["name"], expected);
            assert_eq!(page["total"], 2);
        }
        assert!(request(address, "/api/v1/genres?sort=albums").starts_with("HTTP/1.1 400"));
        server.abort();
    });
}

#[test]
fn label_biographies_prefer_localized_wikipedia_over_discogs_and_keep_the_original_fallback() {
    use aede_core::sources::{LabelFacts, Prose};
    let state = sample_state();
    let catalog = state.catalog.blocking_read();
    let catalog = catalog.as_ref().unwrap();
    let reference = EntityRef::of(catalog, EntityKind::Label, 0).unwrap();
    let mut sources = Sources::default();
    for (provider, language, text, id) in [
        ("discogs", "en", "Original label profile.", "42"),
        ("wikipedia", "fr", "Biographie du label.", "Q111"),
    ] {
        sources.set(SourceRecord {
            key: reference.key.clone(),
            source: provider.into(),
            source_id: Some(id.into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Label(LabelFacts {
                summary: Some(Prose {
                    text: text.into(),
                    url: "https://example.org/attributed-fixture".into(),
                    lang: language.into(),
                    licence: "Fixture attribution".into(),
                }),
                ..Default::default()
            }),
        });
    }
    let selected = label_biography(catalog, &reference, &sources).unwrap();
    assert_eq!(selected["source"], "wikipedia");
    assert_eq!(selected["lang"], "fr");
    assert_eq!(selected["licence"], "Fixture attribution");
    let mut invalid = sources.clone();
    let wikipedia = invalid
        .records
        .iter_mut()
        .find(|record| record.source == "wikipedia")
        .unwrap();
    let Facts::Label(facts) = &mut wikipedia.facts else {
        panic!("label facts");
    };
    facts.summary.as_mut().unwrap().text = " ".into();
    let fallback = label_biography(catalog, &reference, &invalid).unwrap();
    assert_eq!(fallback["source"], "discogs");

    sources.set_review(SourceReview {
        entity: reference.clone(),
        source: "wikipedia".into(),
        source_id: Some("Q111".into()),
        decision: ReviewDecision::Rejected,
        reviewed_at: 2,
    });
    let fallback = label_biography(catalog, &reference, &sources).unwrap();
    assert_eq!(fallback["source"], "discogs");
    assert_eq!(fallback["lang"], "en");
    assert_eq!(
        sources.records.len(),
        2,
        "neither source is deleted or translated"
    );
}

#[test]
fn dsd_track_detail_distinguishes_original_source_and_native_pcm_capabilities() {
    runtime().block_on(async {
        for (rate, channels, native, label, reason) in [
            (Some(2_822_400), Some(2), Some(true), "DSD64", None),
            (Some(5_644_800), Some(1), Some(true), "DSD128", None),
            (Some(11_289_600), Some(2), Some(true), "DSD256", None),
            (Some(22_579_200), Some(2), Some(true), "DSD512", None),
            (
                Some(45_158_400),
                Some(2),
                Some(false),
                "DSD1024",
                Some("unsupported_clock"),
            ),
            (Some(2_822_400), Some(6), Some(true), "DSD64", None),
            (
                Some(2_822_400),
                Some(8),
                Some(false),
                "DSD64",
                Some("unsupported_channels"),
            ),
            (
                None,
                Some(2),
                None,
                "DSD",
                Some("source_properties_unavailable"),
            ),
        ] {
            let state = fixture().await;
            {
                let mut held = state.catalog.write().await;
                let file = &mut held.as_mut().unwrap().files[0];
                file.properties.codec = "dsd".into();
                file.properties.container = "dsf".into();
                file.properties.sample_rate = rate;
                file.properties.channels = channels;
                file.properties.bit_depth = Some(1);
            }
            let (address, server) = start(state).await;
            let detail = json_response(address, "/api/v1/track?name=Hells%20Bells");
            assert_eq!(detail["properties"]["sample_rate"], serde_json::json!(rate));
            assert_eq!(detail["properties"]["bit_depth"], 1);
            let dsd = &detail["properties"]["dsd"];
            assert_eq!(dsd["label"], label);
            assert_eq!(dsd["native_pcm"], serde_json::json!(native));
            assert_eq!(dsd["reason"], serde_json::json!(reason));
            assert_eq!(
                dsd["listening_rate"],
                serde_json::json!(if native == Some(true) {
                    Some(88_200)
                } else {
                    None
                })
            );
            assert_eq!(
                dsd["measurement_rate"],
                serde_json::json!(if native == Some(true) {
                    rate.map(|r| r / 8)
                } else {
                    None
                })
            );
            server.abort();
        }
    });
}
