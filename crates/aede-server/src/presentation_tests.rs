use super::*;
use crate::test_support::sample_state;

#[test]
fn image_member_tags_formats_and_release_groups_match_json_and_sqlite_pages() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server, test_runtime};
    use aede_core::{
        json::Json as CoreJson,
        model::{self, ScannedFile},
        tags::RawTags,
    };

    let groups = [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
        "33333333-3333-4333-8333-333333333333",
    ];
    let audio_formats = [
        ("flac", "flac", 44_100, 16),
        ("wav", "pcm", 96_000, 24),
        ("flac", "flac", 48_000, 24),
    ];
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let state = fixture.0.clone();
        let catalog = model::build(
            (0..3)
                .map(|index| {
                    let mut tags = RawTags::default();
                    tags.insert("title", format!("Tune {index}"));
                    tags.insert("album", "Album");
                    tags.insert("artist", "Player");
                    tags.insert("musicbrainz_releasegroupid", groups[index]);
                    let (container, codec, rate, depth) = audio_formats[index];
                    tags.properties.container = container.into();
                    tags.properties.codec = codec.into();
                    tags.properties.sample_rate = Some(rate);
                    tags.properties.bit_depth = Some(depth);
                    if index < 2 {
                        tags.insert("comment", format!("MemberNeedle{index}"));
                        tags.insert(&format!("memberfield{index}"), "Custom value");
                        if index == 0 {
                            tags.insert("key", "+++");
                        }
                    } else {
                        tags.insert("ordinaryfield", "OrdinaryNeedle");
                    }
                    ScannedFile {
                        path: format!("/music/{index}/track.flac"),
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
            &[],
        );
        // Build only retained metadata: no physical image or decoder is needed.
        let mut raw = store::to_json(&catalog);
        let files = raw.get("file").unwrap().as_arr().unwrap().to_vec();
        let entries = files
            .iter()
            .take(2)
            .enumerate()
            .map(|(index, file)| {
                let mut member = file.clone();
                member.set(
                    "path",
                    format!("Album/0{index}.{}", audio_formats[index].0).into(),
                );
                member
            })
            .collect();
        let mut image = files[0].clone();
        image.set("path", "/music/disc.iso".into());
        image.set("container", "iso".into());
        image.set("codec", "".into());
        image.set("size", 4096u64.into());
        let mut container_tags = CoreJson::obj();
        container_tags.set(
            "containerfield",
            CoreJson::Arr(vec!["ContainerNeedle".into()]),
        );
        image.set("tags", container_tags);
        let mut metadata = CoreJson::obj();
        metadata.set("filesystem", "iso9660".into());
        metadata.set("entries", CoreJson::Arr(entries));
        image.set("data_image", metadata);
        let mut ordinary = files[2].clone();
        ordinary.set("id", 1u32.into());
        raw.set("file", CoreJson::Arr(vec![image, ordinary]));
        let CoreJson::Obj(root) = &mut raw else {
            unreachable!()
        };
        let Some(CoreJson::Arr(tracks)) = root.get_mut("track") else {
            unreachable!()
        };
        for (index, track) in tracks.iter_mut().enumerate() {
            track.set("file_id", (if index < 2 { 0u32 } else { 1u32 }).into());
            if index < 2 {
                track.set(
                    "image_member",
                    format!("Album/0{index}.{}", audio_formats[index].0).into(),
                );
            }
        }
        let catalog = store::from_json(&raw).unwrap();
        let canonical = store::to_json(&catalog);
        assert_eq!(catalog.files.len(), 2);
        assert_eq!(catalog.tracks.len(), 3);
        let references: Vec<_> = catalog
            .tracks
            .iter()
            .map(|track| {
                EntityRef::of(&catalog, EntityKind::Track, track.id)
                    .unwrap()
                    .to_token()
            })
            .collect();
        let album_refs: Vec<_> = catalog
            .releases
            .iter()
            .map(|release| {
                assert_eq!(
                    release.release_group_id,
                    Some(release.id),
                    "each album has its own catalogue group"
                );
                EntityRef::of(&catalog, EntityKind::Release, release.id)
                    .unwrap()
                    .to_token()
            })
            .collect();
        let path = store::catalog_path(&state.data_dir);
        store::save_catalog_only(&catalog, &path).unwrap();
        let loaded = store::load_catalog_only(&path).unwrap().unwrap();
        assert_eq!(store::to_json(&loaded), canonical);
        *state.catalog.write().await = Some(loaded);
        let mut publication = crate::runtime::storage_stamp(&path);
        let (address, server) = start_server(state.clone()).await;
        let token = login(address, "alice");
        let player = EntityRef::of(&catalog, EntityKind::Artist, catalog.artists[0].id)
            .unwrap()
            .to_token();
        let read = |path: &str| {
            let (status, value, _) = http(address, "GET", path, Some(&token), "");
            assert_eq!(status, 200, "{path}: {value}");
            value
        };
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for sqlite in [false, true] {
            if sqlite {
                {
                    let _lock = aede_core::store_lock::StoreLock::acquire(&state.data_dir).unwrap();
                    assert!(store::sqlite::migrate(&state.data_dir).unwrap());
                }
                crate::runtime::refresh_catalog(&path, &state, &mut publication, &mut None).await;
                assert!(state.catalog.read().await.is_none());
            }
            for (index, reference) in album_refs.iter().enumerate() {
                let page = read(&format!(
                    "/api/v1/presentation/albums?refs={}",
                    encoded(&json!([reference]).to_string())
                ));
                assert_eq!(page["total"], 1, "sqlite={sqlite}: {page}");
                let row = &page["items"][0];
                assert_eq!(
                    row["edition_group"], groups[index],
                    "sqlite={sqlite}: {row}"
                );
                let (container, codec, rate, depth) = audio_formats[index];
                assert_eq!(
                    row["audio_formats"],
                    json!([{"container":container,"codec":codec,"sample_rate":rate,"bit_depth":depth}]),
                    "sqlite={sqlite}: {row}"
                );
                let fields = row["search_fields"].as_array().unwrap();
                let tag = if index < 2 {
                    format!("MemberNeedle{index}")
                } else {
                    "OrdinaryNeedle".into()
                };
                assert!(fields.contains(&json!(tag)), "sqlite={sqlite}: {row}");
                assert!(
                    !fields.contains(&json!("ContainerNeedle")),
                    "sqlite={sqlite}: {row}"
                );
            }
            for (query, ids) in [
                ("MemberNeedle0", vec![0]),
                ("memberfield0", vec![0]),
                ("MemberNeedle1", vec![1]),
                ("memberfield1", vec![1]),
                ("MemberNeedle", vec![0, 1]),
                ("ContainerNeedle", vec![]),
                ("containerfield", vec![]),
                ("ordinaryfield", vec![2]),
                ("OrdinaryNeedle", vec![2]),
                ("+++", vec![0]),
                ("????", vec![]),
            ] {
                for offset in 0..=ids.len() {
                    let page = read(&format!(
                        "/api/v1/presentation/tracks?q={}&offset={offset}&limit=1",
                        encoded(query)
                    ));
                    let items = page["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|row| row["reference"].as_str().unwrap().to_owned())
                        .collect::<Vec<_>>();
                    actual.push((
                        sqlite,
                        query,
                        offset,
                        page["total"].as_u64().unwrap(),
                        items,
                    ));
                    expected.push((
                        sqlite,
                        query,
                        offset,
                        ids.len() as u64,
                        ids.iter()
                            .skip(offset)
                            .take(1)
                            .map(|&id| references[id].clone())
                            .collect::<Vec<_>>(),
                    ));
                }
            }
            for album in [None, Some(album_refs[0].as_str()), Some(album_refs[1].as_str())] {
                let mut url = format!(
                    "/api/v1/presentation/tracks?artist={}&q={}",
                    encoded(&player),
                    encoded("+++")
                );
                if let Some(album) = album {
                    url.push_str(&format!("&ref={}", encoded(album)));
                }
                let page = read(&url);
                let expected = usize::from(album != Some(album_refs[1].as_str()));
                assert_eq!(page["total"], expected, "sqlite={sqlite}: {url}: {page}");
                if expected > 0 {
                    assert_eq!(page["items"][0]["reference"], references[0]);
                }
            }
            let browse = json!({
                "view":"tracks", "mode":"none", "query":"MemberNeedle0",
                "years":[0,9999], "alphabet":[0,26], "includeUnknownYear":true
            });
            let page = read(&format!(
                "/api/v1/presentation/tracks?browse={}&histogram=true",
                encoded(&browse.to_string())
            ));
            assert_eq!(
                page["total"], 1,
                "sqlite={sqlite}: browse reads member tags"
            );
            assert_eq!(page["items"][0]["reference"], references[0]);
            let detail = read(&format!("/api/v1/track?ref={}", encoded(&references[0])));
            assert_eq!(detail["tags"]["comment"], json!(["MemberNeedle0"]));
            assert!(detail["tags"].get("containerfield").is_none());
            for (reference, (_, codec, _, _)) in album_refs.iter().zip(audio_formats) {
                let choices = read(&format!(
                    "/api/me/v1/preferred-edition?ref={}",
                    encoded(reference)
                ));
                assert_eq!(
                    choices["items"][0]["format"],
                    json!(codec.to_ascii_uppercase()),
                    "sqlite={sqlite}: {choices}"
                );
            }
        }
        server.abort();
        assert_eq!(actual, expected);
    });
}

#[tokio::test]
async fn m2_contracts_audit_album_artist_filters_resolve_the_same_identity_as_artist_pages() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server};
    use aede_core::{model::ScannedFile, store_lock::StoreLock, tags::RawTags};

    const AMBIGUOUS: &str = "11111111-2222-4333-8444-55555555555a";
    const PRIORITY: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const UNIQUE: &str = "12345678-9abc-4def-8123-456789abcdef";
    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let files = (0..6)
        .map(|index| {
            let mut tags = RawTags::default();
            tags.insert("title", "Opening");
            tags.insert("album", format!("Album {index}"));
            tags.insert("artist", format!("Player {index}"));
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
        .collect();
    let mut catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    assert_eq!(catalog.artists.len(), 6);
    assert_eq!(catalog.releases.len(), 6);
    // Retained catalogues can contain conflicting tags or a legacy exact key.
    catalog.artists[0].mbid = Some(AMBIGUOUS.into());
    catalog.artists[1].mbid = Some(AMBIGUOUS.to_ascii_uppercase());
    catalog.artists[2].key = format!("mbid:{PRIORITY}");
    catalog.artists[3].mbid = Some(PRIORITY.into());
    catalog.artists[4].mbid = Some(UNIQUE.into());
    catalog.artists[5].mbid = Some("Legacy-Artist".into());
    let composers: Vec<_> = catalog
        .credits
        .iter()
        .filter(|credit| credit.entity_kind == EntityKind::Track)
        .cloned()
        .map(|mut credit| {
            credit.role = "composer".into();
            credit
        })
        .collect();
    assert_eq!(composers.len(), 6);
    catalog.credits.extend(composers);
    let artist_refs: Vec<_> = catalog
        .artists
        .iter()
        .map(|row| reference_of(&catalog, EntityKind::Artist, row.id).unwrap())
        .collect();
    let album_refs: Vec<_> = catalog
        .artists
        .iter()
        .map(|artist| {
            let release = catalog
                .releases
                .iter()
                .find(|release| release.album_artist_id == Some(artist.id))
                .unwrap();
            reference_of(&catalog, EntityKind::Release, release.id).unwrap()
        })
        .collect();
    let mut cases: Vec<_> = artist_refs
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, token)| (token, Some(index)))
        .collect();
    cases.extend([
        (format!("artist:mbid:{UNIQUE}"), Some(4)),
        (
            format!("artist:mbid:{}", UNIQUE.to_ascii_uppercase()),
            Some(4),
        ),
        (format!("artist:mbid:{PRIORITY}"), Some(2)),
        (
            format!("artist:mbid:{}", PRIORITY.to_ascii_uppercase()),
            Some(3),
        ),
        (format!("artist:mbid:{AMBIGUOUS}"), None),
        (
            format!("artist:mbid:{}", AMBIGUOUS.to_ascii_uppercase()),
            None,
        ),
        ("artist:mbid:Legacy-Artist".into(), Some(5)),
        ("artist:mbid:legacy-artist".into(), None),
        ("artist:unknown".into(), None),
    ]);
    let data = aede_core::user::UserData::default();
    let context = aede_core::query::Context::new(&catalog, &data, "alice");
    for (token, expected) in &cases {
        assert_eq!(
            EntityRef::parse_token(token).unwrap().resolve(&catalog),
            expected.map(|id| id as Id),
            "Core identity baseline for {token}"
        );
        let rule = json!({
            "view":"composers", "composers":[token], "mode":"none",
            "years":[0,9999], "alphabet":[0,26], "includeUnknownYear":true, "query":""
        });
        let query = aede_core::query::parse(&format!("browse-v1:{rule}")).unwrap();
        let expected_tracks = expected
            .map(|artist| {
                catalog
                    .releases
                    .iter()
                    .find(|release| release.album_artist_id == Some(artist as Id))
                    .unwrap()
                    .track_ids
                    .clone()
            })
            .unwrap_or_default();
        assert_eq!(
            aede_core::query::run(&query, &context),
            expected_tracks,
            "Core composer collection for {token}"
        );
    }
    store::save_catalog_only(&catalog, &path).unwrap();
    let mut known = crate::runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    assert!(state.catalog.read().await.is_none());
    let stored_path = store::catalog_path(&state.data_dir);
    let before = std::fs::read(&stored_path).unwrap();
    let (address, server) = start_server(state.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let (_, all, _) = http(
            address,
            "GET",
            "/api/v1/presentation/albums",
            Some(&token),
            "",
        );
        assert_eq!(all["total"], 6);
        for spelling in [UNIQUE.to_owned(), UNIQUE.to_ascii_uppercase()] {
            let url = format!("/api/v1/presentation/artists?q={}", encoded(&spelling));
            let (status, page, _) = http(address, "GET", &url, Some(&token), "");
            assert_eq!(status, 200, "{url}: {page}");
            assert_eq!(page["total"], 1, "{url}: {page}");
            assert_eq!(page["items"][0]["reference"], artist_refs[4]);
        }
        let (_, all_composers, _) = http(
            address, "GET", "/api/v1/presentation/albums?view=composers&composers=%5B%5D&limit=1",
            Some(&token), "",
        );
        assert_eq!(all_composers["total"], 6);
        for (reference, expected) in cases {
            for offset in [0, 1] {
                for (route, selector, references) in [
                    ("artists", "ref", &artist_refs),
                    ("albums", "artist", &album_refs),
                    ("albums", "composers", &album_refs),
                ] {
                    let selector = if selector == "composers" {
                        format!("view=composers&composers={}", encoded(&json!([reference]).to_string()))
                    } else {
                        format!("{selector}={}", encoded(&reference))
                    };
                    let url = format!(
                        "/api/v1/presentation/{route}?{selector}&offset={offset}&limit=1"
                    );
                    for method in ["GET", "HEAD"] {
                        let (status, page, _) = http(address, method, &url, Some(&token), "");
                        assert_eq!(status, 200, "{method} {url}: {page}");
                        if method == "HEAD" {
                            assert!(page.is_null());
                            continue;
                        }
                        assert_eq!(
                            page["total"],
                            usize::from(expected.is_some()),
                            "{url}: {page}"
                        );
                        assert_eq!(page["offset"], offset);
                        let actual: Vec<_> = page["items"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|row| row["reference"].as_str().unwrap())
                            .collect();
                        let expected: Vec<_> = expected
                            .into_iter()
                            .skip(offset)
                            .map(|index| references[index].as_str())
                            .collect();
                        assert_eq!(actual, expected, "{url}");
                    }
                }
            }
        }
        for reference in [
            "artist:unknown".to_owned(),
            format!("artist:mbid:{AMBIGUOUS}"),
            "artist:mbid:legacy-artist".to_owned(),
        ] {
            let url = format!(
                "/api/v1/presentation/albums?artist={}&sort=name&histogram=true&alphabet=true&limit=1",
                encoded(&reference)
            );
            let (status, page, _) = http(address, "GET", &url, Some(&token), "");
            assert_eq!(status, 200, "{url}: {page}");
            assert_eq!(page["total"], 0);
            assert_eq!(page["items"], json!([]));
            assert_eq!(page["alphabet"], json!([]));
            assert_eq!(page["histogram"], json!({"years":[],"alphabet":[]}));
        }
    })
    .await
    .unwrap();
    assert!(state.catalog.read().await.is_none());
    assert!(
        std::fs::read(stored_path).unwrap() == before,
        "reference reads rewrote the catalogue"
    );
    server.abort();
}

#[tokio::test]
async fn m2_sqlite_audit_indexed_name_ties_keep_catalogue_order_through_pagination() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::start_server;
    use aede_core::{model::ScannedFile, store_lock::StoreLock, tags::RawTags};

    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let mut known = crate::runtime::storage_stamp(&path);
    let files = ["Same Album", "Same Album", "Zebra Album"]
        .into_iter()
        .enumerate()
        .map(|(index, album)| {
            let mut tags = RawTags::default();
            tags.insert("title", "Opening");
            tags.insert("album", album);
            tags.insert("artist", format!("Artist {index}"));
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
        .collect();
    let mut catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    assert_eq!(catalog.artists.len(), 3);
    assert_eq!(catalog.releases.len(), 3);
    for (index, artist) in catalog.artists.iter_mut().enumerate() {
        artist.sort_name = if index < 2 {
            "Same Artist"
        } else {
            "Zebra Artist"
        }
        .into();
    }
    let artist_refs: Vec<_> = catalog
        .artists
        .iter()
        .map(|row| reference_of(&catalog, EntityKind::Artist, row.id).unwrap())
        .collect();
    let album_refs: Vec<_> = catalog
        .releases
        .iter()
        .map(|row| reference_of(&catalog, EntityKind::Release, row.id).unwrap())
        .collect();
    store::save_catalog_only(&catalog, &path).unwrap();
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    let (address, server) = start_server(state.clone()).await;
    let expected_artists = artist_refs.clone();
    let expected_albums = album_refs.clone();
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        for (route, sort, references) in [
            ("artists", "name", expected_artists),
            ("albums", "title", expected_albums),
        ] {
            for order in ["asc", "desc"] {
                let expected = if order == "asc" { [0, 1, 2] } else { [2, 0, 1] };
                let (status, page, _) = http(
                    address,
                    "GET",
                    &format!("/api/v1/{route}?sort={sort}&order={order}"),
                    Some(&token),
                    "",
                );
                assert_eq!(status, 200, "{page}");
                let actual: Vec<_> = page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["reference"].as_str().unwrap())
                    .collect();
                assert_eq!(
                    actual,
                    expected
                        .iter()
                        .map(|index| references[*index].as_str())
                        .collect::<Vec<_>>()
                );
            }
        }
    })
    .await
    .unwrap();
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    assert!(state.catalog.read().await.is_none());
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        for (route, references) in [("artists", artist_refs), ("albums", album_refs)] {
            for order in ["asc", "desc"] {
                let expected = if order == "asc" { [0, 1, 2] } else { [2, 0, 1] };
                for offset in 0..=3 {
                    let url = format!("/api/v1/presentation/{route}?sort=name&order={order}&limit=1&offset={offset}");
                    let (status, page, _) = http(address, "GET", &url, Some(&token), "");
                    assert_eq!(status, 200, "{url}: {page}");
                    assert_eq!(page["total"], 3);
                    assert_eq!(page["offset"], offset);
                    assert_eq!(page["limit"], 1);
                    let actual: Vec<_> = page["items"].as_array().unwrap().iter().map(|row| row["reference"].as_str().unwrap()).collect();
                    assert_eq!(actual, expected.iter().skip(offset).take(1).map(|index| references[*index].as_str()).collect::<Vec<_>>(), "{url}");
                }
            }
            let (status, page, _) = http(address, "GET", &format!("/api/v1/presentation/{route}?sort=catalog&order=desc"), Some(&token), "");
            assert_eq!(status, 200, "{page}");
            let actual: Vec<_> = page["items"].as_array().unwrap().iter().map(|row| row["reference"].as_str().unwrap()).collect();
            assert_eq!(actual, [2, 1, 0].iter().map(|index| references[*index].as_str()).collect::<Vec<_>>());
        }
    }).await.unwrap();
    assert!(state.catalog.read().await.is_none());
    server.abort();
}

#[tokio::test]
async fn queued_public_play_waits_for_preparation_capacity_without_changing_rows() {
    let state = sample_state();
    let reference = {
        let catalog = state.catalog.read().await;
        reference_of(catalog.as_ref().unwrap(), EntityKind::Release, 0).unwrap()
    };
    let capacity = state.playback_preparation_slots.available_permits();
    let held = state
        .playback_preparation_slots
        .clone()
        .acquire_many_owned(capacity.try_into().unwrap())
        .await
        .unwrap();
    let mut pending = Box::pin(playback_selection(
        State(state.clone()),
        Ok(Query(PlaybackQuery { reference })),
    ));
    std::future::poll_fn(|cx| {
        assert!(pending.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(held);
    assert!(
        !pending.await.unwrap().0["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        state.playback_preparation_slots.available_permits(),
        capacity
    );
}

#[test]
fn analysis_coverage_partitions_retained_results_and_pages_albums_without_running_jobs() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    for id in 1..4 {
        let mut f = c.files[0].clone();
        f.id = id;
        f.path = format!("/music/album/{id}.flac");
        c.files.push(f);
        let mut t = c.tracks[0].clone();
        t.id = id;
        t.file_id = id;
        c.tracks.push(t);
        c.releases[0].track_ids.push(id);
    }
    for id in 0..3 {
        let f = &c.files[id];
        c.analyses.push(aede_core::analysis::FileAnalysis {
            path: f.path.clone(),
            source: "flaccompagnon".into(),
            size_bytes: if id == 1 { f.size + 1 } else { f.size },
            modified_unix: f.mtime,
            error: (id == 2).then(|| "decoding failed".into()),
            ..Default::default()
        });
    }
    let rows = track_pages::render_rows(&c, &c.releases[0].track_ids, 0, 50, None).unwrap();
    assert_eq!(
        rows["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["analysis_current"].clone())
            .collect::<Vec<_>>(),
        vec![json!(true), json!(false), json!(false), json!(false)]
    );
    let result = analysis_coverage::page(&c, 0, 50, None).unwrap();
    for key in ["current", "stale", "failed", "missing"] {
        assert_eq!(result["items"][0][key], 1);
        assert_eq!(result["summary"][key], 1);
    }
    assert_eq!(result["items"][0]["tracks"], 4);
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, Some("not present")).unwrap()["total"],
        0
    );
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, Some("/")).unwrap()["total"],
        1
    );
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, Some("???")).unwrap()["total"],
        0
    );
    assert_eq!(
        analysis_coverage::page(&c, 1, 50, None).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn analysis_coverage_does_not_count_container_evidence_for_an_image_member() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.tracks[0].image_member = Some("AUDIO/track.flac".into());
    let file = &mut catalog.files[0];
    file.properties.codec = "flac".into();
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        size_bytes: file.size,
        modified_unix: file.mtime,
        md5_state: Some("Match".into()),
        ..Default::default()
    });
    let rows = analysis_coverage::page(&catalog, 0, 50, None).unwrap();
    assert_eq!(rows["summary"]["current"], 1);
    assert_eq!(rows["items"][0]["current"], 0);
    assert_eq!(rows["items"][0]["missing"], 1);
    assert_eq!(rows["items"][0]["integrity"]["unsupported"], 1);
    assert_eq!(rows["items"][0]["integrity"]["ok"], 0);
}
#[test]
fn presentation_preserves_compilations_and_contributor_only_artists() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.credits.push(aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "performer".into(),
        attributes: Vec::new(),
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    });
    catalog.releases[0].album_artist_id = None;
    catalog.releases[0].is_compilation = true;
    let album = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert!(album["artist"].is_null());
    assert!(album["artist_name"].is_null());
    assert_eq!(album["compilation"], true);
    assert!(
        album["contributors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r == &reference_of(&catalog, EntityKind::Artist, 0).unwrap())
    );
    let artist = artist_row(
        &catalog,
        &Sources::default(),
        &state.data_dir,
        &catalog.artists[0],
    )
    .unwrap();
    assert_eq!(artist["release_refs"].as_array().unwrap().len(), 1);
    assert_eq!(artist["principal_release_count"], 0);
    assert!(artist["country"].is_null());
    assert!(artist["biography_credit"].is_null());

    catalog.releases[0].album_artist_id = Some(0);
    let artist = artist_row(
        &catalog,
        &Sources::default(),
        &state.data_dir,
        &catalog.artists[0],
    )
    .unwrap();
    assert_eq!(artist["principal_release_count"], 1);
}
#[test]
fn presentation_indexes_every_local_tag_without_path_based_identity() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.files[0]
        .tags
        .insert("custom-field".into(), vec!["A rare description".into()]);
    let album = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(album["artist_name"], catalog.artists[0].name.as_str());
    assert!(
        album["search_fields"]
            .as_array()
            .unwrap()
            .contains(&Value::String("A rare description".into()))
    );
    assert!(!album["reference"].as_str().unwrap().starts_with('/'));
}
#[test]
fn presentation_pagination_is_bounded_and_rejects_unknown_parameters() {
    assert!(
        bounds(Ok(Query(Paging {
            offset: Some(0),
            limit: Some(201)
        })))
        .is_err()
    );
    assert!(serde_json::from_str::<Paging>(r#"{"path":"/private"}"#).is_err());
    assert_eq!(
        bounds(Ok(Query(Paging::default()))).unwrap(),
        (0, DEFAULT_LIMIT)
    );
    for key in [" ", "\t", "nul\0key"] {
        let reference = format!("artist:{key}");
        assert!(
            CataloguePaging {
                reference: Some(reference.clone()),
                ..Default::default()
            }
            .selection(false)
            .is_err()
        );
        assert!(
            CataloguePaging {
                view: Some("composers".into()),
                composers: Some(json!([reference]).to_string()),
                ..Default::default()
            }
            .facet_filters(true)
            .is_err()
        );
        assert!(
            parse_references(Some(&json!([reference]).to_string()), EntityKind::Artist).is_err()
        );
    }
}

#[tokio::test]
async fn personal_catalogue_pages_resolve_requested_references_without_listing_the_catalogue() {
    let state = sample_state();
    let (release, artist) = {
        let mut held = state.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        catalog.releases[0].folder = "/library/Edition | Archive".into();
        (
            reference_of(catalog, EntityKind::Release, catalog.releases[0].id).unwrap(),
            reference_of(catalog, EntityKind::Artist, catalog.artists[0].id).unwrap(),
        )
    };
    let query = |refs: Value| {
        Ok(Query(CataloguePaging {
            refs: Some(refs.to_string()),
            limit: Some(1),
            ..Default::default()
        }))
    };
    let AlbumPageResponse::Catalogue(page) = albums(
        State(state.clone()),
        query(json!(["release:missing", release, release])),
        Request::new(axum::body::Body::empty()),
    )
    .await
    .unwrap()
    .0
    else {
        panic!("expected an album catalogue page");
    };
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0]["reference"], release);
    let page = artists(State(state.clone()), query(json!([artist])))
        .await
        .unwrap()
        .0;
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0]["reference"], artist);
    assert!(
        albums(
            State(state),
            query(json!([artist])),
            Request::new(axum::body::Body::empty())
        )
        .await
        .is_err()
    );

    use aede_core::{model::ScannedFile, tags::RawTags};
    use tower::ServiceExt;
    let fixture = crate::accounts_test_support::Fixture::new();
    let state = &fixture.0;
    let files = [
        ("Edition A", "11111111-1111-4111-8111-111111111111"),
        ("Edition B", "22222222-2222-4222-8222-222222222222"),
    ]
    .into_iter()
    .map(|(edition, mbid)| {
        let mut tags = RawTags::default();
        for (key, value) in [
            ("artist", "Example Artist"),
            ("albumartist", "Example Artist"),
            ("album", edition),
            ("title", "Example Song"),
            ("musicbrainz_albumid", mbid),
            (
                "musicbrainz_releasegroupid",
                "33333333-3333-4333-8333-333333333333",
            ),
        ] {
            tags.insert(key, value);
        }
        ScannedFile {
            path: format!("/music/{edition}/01.flac"),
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
    let catalog = aede_core::model::build(files, vec!["/music".into()], 1, &[]);
    let representatives = aede_core::user::preferred_editions::representatives(&catalog, &[]);
    assert_eq!(representatives.len(), 1);
    let second = catalog
        .releases
        .iter()
        .find(|release| !representatives.contains(&release.id))
        .unwrap();
    assert_eq!(second.title, "Edition B");
    let second = reference_of(&catalog, EntityKind::Release, second.id).unwrap();
    let batch_artist = reference_of(&catalog, EntityKind::Artist, catalog.artists[0].id).unwrap();
    let representative = reference_of(&catalog, EntityKind::Release, representatives[0]).unwrap();
    let path = store::catalog_path(&state.data_dir);
    store::save_catalog_only(&catalog, &path).unwrap();
    *state.catalog.write().await = Some(catalog);
    let mut known = crate::runtime::storage_stamp(&path);
    let batch = format!(
        "/api/v1/presentation/albums?refs={}",
        crate::test_support::encoded(&json!([second]).to_string())
    );
    let artist_batch = format!(
        "/api/v1/presentation/artists?refs={}",
        crate::test_support::encoded(&json!([batch_artist]).to_string())
    );
    let grouped_exact = format!(
        "/api/v1/presentation/albums?ref={}&separate_editions=false",
        crate::test_support::encoded(&second)
    );
    let mut accepted = Vec::new();
    for sqlite in [false, true] {
        if sqlite {
            let lock = StoreLock::acquire(&state.data_dir).unwrap();
            assert!(store::sqlite::migrate(&state.data_dir).unwrap());
            drop(lock);
            crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
        }
        let app = routes().with_state(state.clone());
        let cases = [
            (batch.as_str(), second.as_str()),
            (artist_batch.as_str(), batch_artist.as_str()),
            (
                "/api/v1/presentation/albums?separate_editions=false",
                representative.as_str(),
            ),
        ];
        for (uri, expected) in cases
            .into_iter()
            .chain(sqlite.then_some((grouped_exact.as_str(), second.as_str())))
        {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "sqlite={sqlite}, {uri}");
            let value: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 100_000)
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(value["total"], 1, "sqlite={sqlite}: {value}");
            assert_eq!(
                value["items"][0]["reference"], expected,
                "sqlite={sqlite}: {value}"
            );
        }
        for (kind, selector, options) in [
            (
                "album",
                &batch,
                &["separate_editions", "alphabet", "histogram"][..],
            ),
            ("artist", &artist_batch, &["alphabet", "histogram"][..]),
        ] {
            for method in ["GET", "HEAD"] {
                for &option in options {
                    for enabled in [false, true] {
                        let uri = format!("{selector}&{option}={enabled}");
                        let response = app
                            .clone()
                            .oneshot(
                                Request::builder()
                                    .method(method)
                                    .uri(&uri)
                                    .body(axum::body::Body::empty())
                                    .unwrap(),
                            )
                            .await
                            .unwrap();
                        let status = response.status();
                        let bytes = axum::body::to_bytes(response.into_body(), 100_000)
                            .await
                            .unwrap();
                        if method == "HEAD" {
                            assert!(bytes.is_empty(), "HEAD must not return a catalogue body");
                        }
                        if status != StatusCode::BAD_REQUEST {
                            accepted.push((sqlite, kind, method, option, enabled, status));
                        } else if method == "GET" {
                            let value: Value = serde_json::from_slice(&bytes).unwrap();
                            assert_eq!(value["error"]["code"], "invalid_query");
                        }
                    }
                }
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "reference batches accepted an incompatible option (sqlite, kind, method, option, enabled, status): {accepted:?}"
    );
}

#[test]
fn stale_cover_metadata_does_not_advertise_an_available_image() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.releases[0].folder = "/definitely-missing-phemios-library/album".into();
    catalog.releases[0].cover_path =
        Some("/definitely-missing-phemios-library/album/cover.jpg".into());
    let album = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(album["cover"], false);
}

#[test]
fn playback_selection_keeps_album_track_positions_and_rejects_wrong_reference_kinds() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.tracks[0].duration_ms = Some(178_321);
    let c = &catalog;
    let token = reference_of(c, EntityKind::Release, 0).unwrap();
    let rows = playback_rows(c, &token).unwrap();
    assert_eq!(rows.len(), c.releases[0].track_ids.len());
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row["number"], index + 1);
        assert_eq!(row["album_total"], rows.len());
        assert_eq!(row["release"], token);
        assert_eq!(
            row.get("duration_ms"),
            Some(&json!(
                c.track(c.releases[0].track_ids[index]).unwrap().duration_ms
            ))
        );
    }
    let single = playback_rows(c, &reference_of(c, EntityKind::Track, 0).unwrap()).unwrap();
    assert_eq!(single.len(), 1);
    assert_eq!(single[0]["number"], 1);
    assert_eq!(single[0]["release"], token);
    assert_eq!(
        single[0].get("duration_ms"),
        Some(&json!(c.tracks[0].duration_ms))
    );
    let mut detached = c.clone();
    detached.tracks[0].release_id = None;
    detached.tracks[0].duration_ms = None;
    let single = playback_rows(
        &detached,
        &reference_of(&detached, EntityKind::Track, 0).unwrap(),
    )
    .unwrap();
    assert!(single[0]["release"].is_null());
    assert_eq!(single[0].get("duration_ms"), Some(&Value::Null));
    assert_eq!(single[0]["album_total"], 1);
    assert!(playback_rows(c, &reference_of(c, EntityKind::Recording, 0).unwrap()).is_err());
}

#[test]
fn album_track_pages_preserve_four_discs_without_loading_analysis_payloads() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.tracks.clear();
    catalog.files.clear();
    catalog.releases[0].track_ids.clear();
    for id in 0..85 {
        let disc = id / 22 + 1;
        let mut track = aede_core::model::Track {
            id,
            file_id: id,
            release_id: Some(0),
            title: format!("Theme {}", id % 22 + 1),
            disc_no: Some(disc),
            track_no: Some(id % 22 + 1),
            ..Default::default()
        };
        if id == 84 {
            track.disc_no = None;
            track.track_no = None;
        }
        catalog.tracks.push(track);
        catalog.files.push(aede_core::model::AudioFile {
            id,
            path: format!("/music/edition/disc-{disc}/{id}.flac"),
            size: 1000,
            ..Default::default()
        });
        catalog.releases[0].track_ids.push(id);
    }
    let reference = reference_of(&catalog, EntityKind::Release, 0).unwrap();
    let first = track_pages::page(&catalog, &reference, 0, 40).unwrap();
    let second = track_pages::page(&catalog, &reference, 40, 200).unwrap();
    assert_eq!(first["total"], 85);
    assert_eq!(first["storage"]["total_bytes"], 85_000);
    assert_eq!(first["storage"], second["storage"]);
    assert!(
        first["storage"]["discs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["disc"] == 2 && row["bytes"] == 22_000)
    );
    assert_eq!(first["items"].as_array().unwrap().len(), 40);
    assert_eq!(second["items"].as_array().unwrap().len(), 45);
    assert_eq!(
        first["items"][0]["source_file"],
        json!({"id":0,"bytes":1000})
    );
    assert_eq!(
        second["items"][0]["source_file"],
        json!({"id":40,"bytes":1000})
    );
    assert_eq!(first["items"][22]["disc_no"], 2);
    assert_eq!(first["items"][22]["track_no"], 1);
    assert_eq!(first["items"][22]["album_position"], 23);
    assert_ne!(
        first["items"][0]["reference"],
        first["items"][22]["reference"]
    );
    assert!(first["items"][0].get("analyses").is_none());
    assert_eq!(first["items"][0]["analysis_available"], false);
    assert!(second["items"][44]["disc_no"].is_null());
    assert!(track_pages::page(&catalog, "artist:fictional", 0, 40).is_err());
    assert!(
        track_pages::page(&catalog, &reference, 85, 200).unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    catalog.tracks[1].file_id = 0;
    let shared = track_pages::page(&catalog, &reference, 0, 40).unwrap();
    assert_eq!(
        shared["items"][0]["source_file"],
        shared["items"][1]["source_file"]
    );
    assert_eq!(shared["storage"]["total_bytes"], 84_000);
}

#[test]
fn status_advertises_dynamic_collection_and_album_page_contracts() {
    crate::test_support::test_runtime().block_on(async {
        let response = crate::catalog::status(State(sample_state())).await;
        let value = serde_json::to_value(response.0).unwrap();
        assert_eq!(value["api_version"], 1);
        assert_eq!(value["catalog_storage"], "json");
        assert!(
            value["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "dynamic_browse_collections")
        );
        assert!(
            value["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "album_track_pages")
        );
        let state = sample_state();
        *state.sqlite_scan.write().await = Some(42);
        *state.catalog.write().await = None;
        let value =
            serde_json::to_value(crate::catalog::status(State(state.clone())).await.0).unwrap();
        assert_eq!(value["catalog_storage"], "sqlite");
        assert_eq!(value["catalog_loaded"], true);
        *state.sqlite_scan.write().await = None;
        let value = serde_json::to_value(crate::catalog::status(State(state)).await.0).unwrap();
        assert_eq!(value["catalog_storage"], "none");
        assert_eq!(value["catalog_loaded"], false);
    });
}

#[test]
fn complete_track_pages_search_tags_and_preserve_albumless_rows() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    c.files[0]
        .tags
        .insert("mood".into(), vec!["Électricité".into()]);
    c.tracks[0].release_id = None;
    let page = track_pages::listing(&c, None, 0, 50, Some("electricite"), None, None).unwrap();
    assert_eq!(page["total"], 1);
    assert!(page["items"][0]["release"].is_null());
    assert!(page["items"][0]["album_position"].is_null());
    assert!(page["items"][0].get("analyses").is_none());
    c.credits.push(aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "theremin".into(),
        source: "tags".into(),
        attributes: Vec::new(),
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source_id: None,
    });
    assert_eq!(
        track_pages::listing(&c, None, 0, 50, Some("theremin"), None, None).unwrap()["total"],
        1
    );
    c.credits[0].entity_kind = EntityKind::Release;
    assert_eq!(
        track_pages::listing(&c, None, 0, 50, Some("theremin"), None, None).unwrap()["total"],
        0
    );
    let empty =
        track_pages::listing(&c, None, 0, 50, Some("missing-metadata"), None, None).unwrap();
    assert_eq!(empty["total"], 0);
}
#[test]
fn coverage_sort_precedes_paging_and_preserves_stable_title_ties() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    let base = c.releases[0].clone();
    c.releases.clear();
    for (id, title, count) in [
        (0, "Z missing", 3),
        (1, "A complete", 0),
        (2, "B missing", 3),
    ] {
        let mut release = base.clone();
        release.id = id;
        release.title = title.into();
        release.key = title.into();
        release.track_ids = vec![0; count];
        c.releases.push(release);
    }
    use analysis_coverage::{Direction, SortColumn};
    let first =
        analysis_coverage::sorted_page(&c, 0, 1, None, SortColumn::Missing, Direction::Desc)
            .unwrap();
    assert_eq!(first["items"][0]["title"], "B missing");
    let next = analysis_coverage::sorted_page(&c, 1, 1, None, SortColumn::Missing, Direction::Desc)
        .unwrap();
    assert_eq!(next["items"][0]["title"], "Z missing");
    let asc = analysis_coverage::sorted_page(&c, 0, 1, None, SortColumn::Missing, Direction::Asc)
        .unwrap();
    assert_eq!(asc["items"][0]["title"], "A complete");
    let title =
        analysis_coverage::sorted_page(&c, 0, 1, None, SortColumn::Title, Direction::Desc).unwrap();
    assert_eq!(title["items"][0]["title"], "Z missing");
    assert_eq!(first["total"], 3);
    assert_eq!(first["summary"], asc["summary"]);
}
#[test]
fn coverage_title_direction_keeps_homonymous_editions_in_catalogue_order() {
    use analysis_coverage::{Direction, SortColumn};
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    for (id, folder) in [(0, "/music/Z edition"), (1, "/music/A edition")] {
        let mut release = catalog.releases[0].clone();
        release.id = id;
        release.title = "Shared title".into();
        release.folder = folder.into();
        release.track_ids.clear();
        if id == 0 {
            catalog.releases[0] = release;
        } else {
            catalog.releases.push(release);
        }
    }
    for direction in [Direction::Asc, Direction::Desc] {
        for offset in 0..2 {
            let page = analysis_coverage::sorted_page(
                &catalog,
                offset,
                1,
                None,
                SortColumn::Title,
                direction,
            )
            .unwrap();
            assert_eq!(page["total"], 2);
            assert_eq!(
                page["items"][0]["reference"],
                reference_of(&catalog, EntityKind::Release, catalog.releases[offset].id).unwrap()
            );
        }
    }
}

#[test]
fn coverage_sort_rejects_unknown_columns_and_directions() {
    assert!(
        serde_json::from_value::<analysis_coverage::Parameters>(json!({"sort":"unknown"})).is_err()
    );
    assert!(
        serde_json::from_value::<analysis_coverage::Parameters>(
            json!({"sort":"missing","direction":"sideways"})
        )
        .is_err()
    );
}

#[test]
fn label_playback_starts_with_oldest_album_and_preserves_disc_positions() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    c.labels = vec![aede_core::model::Label {
        id: 0,
        key: "test-label".into(),
        name: "Test Label".into(),
        ..Default::default()
    }];
    c.releases[0].label_ids = vec![0];
    c.releases[0].year = Some(2000);
    for id in 1..3 {
        let mut r = c.releases[0].clone();
        r.id = id;
        r.title = format!("Album {id}");
        r.folder = format!("/music/album{id}");
        r.year = Some(1990);
        r.track_ids = vec![id];
        if id == 2 {
            r.label_ids.clear();
        }
        c.releases.push(r);
        let mut t = c.tracks[0].clone();
        t.id = id;
        t.file_id = id;
        t.release_id = Some(id);
        c.tracks.push(t);
        let mut f = c.files[0].clone();
        f.id = id;
        f.path = format!("/music/album{id}/01.flac");
        c.files.push(f);
    }
    let mut second = c.tracks[1].clone();
    second.id = 3;
    second.file_id = 3;
    second.disc_no = Some(2);
    c.tracks.push(second);
    let mut file = c.files[1].clone();
    file.id = 3;
    file.path = "/music/album1/disc2/01.flac".into();
    c.files.push(file);
    c.releases[1].track_ids.push(3);
    let rows = playback_rows(&c, &reference_of(&c, EntityKind::Label, 0).unwrap()).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["album_total"], 2);
    assert_eq!(rows[1]["number"], 2);
    assert_eq!(rows[1]["album_total"], 2);
    assert_eq!(
        rows[0]["release"],
        reference_of(&c, EntityKind::Release, 1).unwrap()
    );
    assert_eq!(rows[0]["number"], 1);
    assert_eq!(
        rows[2]["release"],
        reference_of(&c, EntityKind::Release, 0).unwrap()
    );
}

#[test]
fn track_pages_expose_lyrics_presence_without_lyrics_payloads() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let page = track_pages::listing(&catalog, None, 0, 50, None, None, None).unwrap();
    assert_eq!(page["items"][0]["lyrics_available"], false);
    catalog.files[0]
        .tags
        .insert("lyrics".into(), vec!["original control words".into()]);
    let page = track_pages::listing(&catalog, None, 0, 50, None, None, None).unwrap();
    assert_eq!(page["items"][0]["lyrics_available"], true);
    assert!(page["items"][0].get("lyrics").is_none());
}

#[test]
fn coverage_integrity_distinguishes_md5_crc_absent_unverified_and_unsupported() {
    use aede_core::analysis::FileAnalysis;
    let state = crate::test_support::sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    let file = &mut c.files[0];
    file.properties.codec = "flac".into();
    let report = FileAnalysis {
        source: "flaccompagnon".into(),
        path: file.path.clone(),
        size_bytes: file.size,
        modified_unix: file.mtime,
        md5_state: Some("Match".into()),
        ..Default::default()
    };
    c.analyses = vec![report];
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["ok"],
        1
    );
    c.analyses[0].md5_state = Some("Mismatch".into());
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["ko"],
        1
    );
    c.analyses[0].md5_state = Some("NoSignature".into());
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["no_hash"],
        1
    );
    c.analyses.clear();
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["unchecked"],
        1
    );
    c.files[0].properties.codec = "mp3".into();
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["unsupported"],
        1
    );
}

#[test]
fn presentation_distinguishes_present_and_missing_artist_logos() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let root = std::env::temp_dir().join(format!("aede-logo-presence-{}", std::process::id()));
    let folder = root.join("Artist");
    std::fs::create_dir_all(folder.join("Album")).unwrap();
    catalog.roots = vec![root.to_str().unwrap().into()];
    catalog.releases[0].folder = folder.join("Album").to_str().unwrap().into();
    let sources = Sources::default();
    let absent = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
    assert_eq!(absent["media"]["logo"], false);
    let path = folder.join(aede_core::coverart::image_name(Kind::Logo, "png", 0, 1));
    std::fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
    let present = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
    assert_eq!(present["media"]["logo"], true);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn album_projection_distinguishes_composers_from_performers_and_deduplicates_credits() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    c.credits.clear();
    let credit = aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "performer".into(),
        attributes: vec![],
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    };
    c.credits.push(credit.clone());
    assert_eq!(
        album_row(&c, &c.releases[0], &c.composers_by_release()).unwrap()["composers"],
        json!([])
    );
    let mut composer = credit;
    composer.role = "composer".into();
    c.credits.extend([composer.clone(), composer]);
    let expected = json!([{
        "reference": reference_of(&c, EntityKind::Artist, 0).unwrap(),
        "name": c.artists[0].name,
    }]);
    assert!(
        album_row(&c, &c.releases[0], &c.composers_by_release()).unwrap()["search_fields"]
            .as_array()
            .unwrap()
            .contains(&json!(c.artists[0].name))
    );
    assert_eq!(
        album_row(&c, &c.releases[0], &c.composers_by_release()).unwrap()["composers"],
        expected
    );
}

#[test]
fn composer_index_follows_recording_and_work_placements_without_performer_inference() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    let recording = c.tracks[0].recording_id;
    c.works = vec![aede_core::model::Work {
        id: 0,
        mbid: "55555555-5555-5555-5555-555555555555".into(),
        title: "Composition".into(),
        recording_ids: vec![recording],
        ..Default::default()
    }];
    c.recordings[recording as usize].work_ids.push(0);
    c.credits.clear();
    let mut credit = aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Work,
        entity_id: 0,
        role: "composer".into(),
        attributes: vec![],
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    };
    for kind in [EntityKind::Work, EntityKind::Recording, EntityKind::Release] {
        credit.entity_kind = kind;
        credit.entity_id = if kind == EntityKind::Recording {
            recording
        } else {
            0
        };
        c.credits = vec![credit.clone()];
        assert_eq!(c.composers_by_release()[&0], BTreeSet::from([0]));
    }
    credit.role = "performer".into();
    c.credits = vec![credit];
    assert!(c.composers_by_release().is_empty());
}

#[test]
fn a_previous_artists_biography_is_not_shown_as_the_new_validated_identity() {
    let state = sample_state();
    let catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    let artist = &catalog.artists[0];
    let mut held = Sources::default();
    held.set(aede_core::sources::SourceRecord {
        key: artist.key.clone(),
        source: aede_core::sources::MUSICBRAINZ.into(),
        source_id: Some("11111111-1111-4111-8111-111111111111".into()),
        fetched_at: 2,
        confidence: aede_core::sources::Confidence::Identified,
        facts: Facts::Artist(aede_core::sources::ArtistFacts {
            wikidata: Some("https://www.wikidata.org/wiki/Q222".into()),
            ..Default::default()
        }),
    });
    held.set(aede_core::sources::SourceRecord {
        key: artist.key.clone(),
        source: aede_core::wikipedia::SOURCE.into(),
        source_id: Some("Q111".into()),
        fetched_at: 1,
        confidence: aede_core::sources::Confidence::Identified,
        facts: Facts::Artist(aede_core::sources::ArtistFacts {
            summary: Some(aede_core::sources::Prose {
                text: "Biography of another identity.".into(),
                url: "https://en.wikipedia.org/wiki/Previous_identity".into(),
                lang: "en".into(),
                licence: aede_core::wikipedia::LICENCE.into(),
            }),
            ..Default::default()
        }),
    });
    let before = held.clone();
    let row = artist_row(&catalog, &held, &state.data_dir, artist).unwrap();
    assert_eq!(row["biography"], "");
    assert!(row["biography_credit"].is_null());
    assert_eq!(held, before);
}

fn legacy_artist_biography(mbid: &str) -> aede_core::sources::SourceRecord {
    aede_core::sources::SourceRecord {
        key: format!("mbid:{}", mbid.to_ascii_uppercase()),
        source: aede_core::wikipedia::SOURCE.into(),
        source_id: Some("Q111".into()),
        fetched_at: 1,
        confidence: aede_core::sources::Confidence::Identified,
        facts: Facts::Artist(aede_core::sources::ArtistFacts {
            summary: Some(aede_core::sources::Prose {
                text: "Retained artist biography.".into(),
                url: "https://fr.wikipedia.org/wiki/Artiste".into(),
                lang: "fr".into(),
                licence: aede_core::wikipedia::LICENCE.into(),
            }),
            ..Default::default()
        }),
    }
}

#[test]
fn legacy_artist_biography_keeps_its_credit_and_respects_the_current_identity() {
    use aede_core::sources::{
        ArtistFacts, Confidence, MUSICBRAINZ, ReviewDecision, SourceRecord, SourceReview,
    };

    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    let mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let other_mbid = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    catalog.artists[0].mbid = Some(mbid.into());
    let artist = &catalog.artists[0];
    let biography = legacy_artist_biography(mbid);
    let mut held = Sources::default();
    held.set(biography.clone());
    let row = |held: &Sources| artist_row(&catalog, held, &state.data_dir, artist).unwrap();
    let initial = row(&held);
    assert_eq!(initial["biography"], "Retained artist biography.");
    assert_eq!(
        initial["biography_credit"],
        json!({
            "url":"https://fr.wikipedia.org/wiki/Artiste",
            "lang":"fr",
            "licence":aede_core::wikipedia::LICENCE,
        })
    );

    for (current_id, wikidata, lookup_mbid, visible) in [
        (
            mbid,
            Some("https://www.wikidata.org/wiki/Q222"),
            None,
            false,
        ),
        (other_mbid, None, None, false),
        (other_mbid, None, Some(mbid), true),
        (mbid, Some("https://www.wikidata.org/wiki/Q111"), None, true),
    ] {
        let current = SourceRecord {
            key: artist.key.clone(),
            source: MUSICBRAINZ.into(),
            source_id: Some(current_id.into()),
            fetched_at: 2,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                wikidata: wikidata.map(str::to_owned),
                lookup_mbid: lookup_mbid.map(str::to_owned),
                ..Default::default()
            }),
        };
        let mut refreshed = held.clone();
        refreshed.set(current.clone());
        if current_id != mbid && lookup_mbid.is_none() {
            refreshed.set_review(SourceReview {
                entity: current.entity(),
                source: current.source.clone(),
                source_id: current.source_id.clone(),
                decision: ReviewDecision::Accepted,
                reviewed_at: 2,
            });
        }
        assert!(refreshed.is_trusted(&catalog, &current));
        let actual = row(&refreshed);
        assert_eq!(
            actual["biography"],
            if visible {
                "Retained artist biography."
            } else {
                ""
            }
        );
        assert_eq!(actual["biography_credit"].is_object(), visible);
    }

    let current_entity = EntityRef::of(&catalog, EntityKind::Artist, artist.id).unwrap();
    for (rejected_id, visible) in [("Q111", false), ("Q222", true)] {
        let mut reviewed = held.clone();
        reviewed.set_review(SourceReview {
            entity: current_entity.clone(),
            source: biography.source.clone(),
            source_id: Some(rejected_id.into()),
            decision: ReviewDecision::Rejected,
            reviewed_at: 2,
        });
        assert_eq!(row(&reviewed)["biography_credit"].is_object(), visible);
    }

    let mut current = biography;
    current.key = artist.key.clone();
    let mut rejected = held.clone();
    rejected.set(current.clone());
    rejected.set_review(SourceReview {
        entity: current.entity(),
        source: current.source.clone(),
        source_id: current.source_id.clone(),
        decision: ReviewDecision::Rejected,
        reviewed_at: 2,
    });
    assert_eq!(row(&rejected)["biography"], "");
    assert!(row(&rejected)["biography_credit"].is_null());

    current.facts = Facts::Artist(ArtistFacts {
        summary_languages: vec!["fr".into()],
        ..Default::default()
    });
    held.set(current);
    assert_eq!(row(&held)["biography"], "");
    assert!(row(&held)["biography_credit"].is_null());
}

#[test]
fn a_former_musicbrainz_bridge_can_invalidate_the_current_wikipedia_biography() {
    use aede_core::sources::{
        ArtistFacts, Confidence, MUSICBRAINZ, ReviewDecision, SourceRecord, SourceReview,
    };
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    let mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    catalog.artists[0].mbid = Some(mbid.into());
    let artist = &catalog.artists[0];
    let mut wiki = legacy_artist_biography(mbid);
    wiki.key = artist.key.clone();
    let mut held = Sources::default();
    held.set(wiki.clone());
    let row = |held: &Sources| artist_row(&catalog, held, &state.data_dir, artist).unwrap();
    assert!(row(&held)["biography_credit"].is_object());
    held.set(SourceRecord {
        key: format!("mbid:{mbid}"),
        source: MUSICBRAINZ.into(),
        source_id: Some(mbid.into()),
        fetched_at: 2,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            wikidata: Some("https://www.wikidata.org/wiki/Q222".into()),
            ..Default::default()
        }),
    });
    assert_eq!(row(&held)["biography"], "");
    assert!(row(&held)["biography_credit"].is_null());

    held.set_review(SourceReview {
        entity: wiki.entity(),
        source: wiki.source,
        source_id: wiki.source_id,
        decision: ReviewDecision::Accepted,
        reviewed_at: 3,
    });
    assert_eq!(row(&held)["biography"], "Retained artist biography.");
    assert!(row(&held)["biography_credit"].is_object());
}

#[test]
fn indexed_legacy_artist_evidence_requires_a_unique_uuid_beyond_the_page() {
    use aede_core::sources::{ArtistFacts, Confidence, MUSICBRAINZ, SourceRecord};

    let fixture = crate::accounts_test_support::Fixture::new();
    let state = &fixture.0;
    let mut catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    let mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    catalog.artists[0].mbid = Some(mbid.into());
    let mut held = Sources::default();
    let legacy = legacy_artist_biography(mbid);
    let alias = legacy.key.clone();
    held.set(SourceRecord {
        key: alias.clone(),
        source: MUSICBRAINZ.into(),
        source_id: Some(mbid.into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            country_code: Some("AU".into()),
            active: Some(true),
            wikidata: Some("https://www.wikidata.org/wiki/Q111".into()),
            ..Default::default()
        }),
    });
    held.set(legacy);
    for ambiguous in [false, true] {
        if ambiguous {
            catalog.artists.push(aede_core::model::Artist {
                id: 1,
                key: "second artist".into(),
                name: "Second artist".into(),
                mbid: Some(mbid.into()),
                ..Default::default()
            });
        }
        {
            let _lock = StoreLock::acquire(&state.data_dir).unwrap();
            store::save_catalog_only(&catalog, &store::catalog_path(&state.data_dir)).unwrap();
            if !ambiguous {
                assert!(store::sqlite::migrate(&state.data_dir).unwrap());
            }
        }
        let reader = store::sqlite::browse::Reader::open(&store::catalog_path(&state.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(reader.artist_id(&alias).unwrap(), (!ambiguous).then_some(0));
        let page = reader.artists(0, 1).unwrap();
        let artist = page.catalog.artist(0).unwrap();
        assert!(page.catalog.artist(1).is_none());
        let claims = reader
            .artist_musicbrainz_claims(&page.catalog, &held)
            .unwrap();
        let row = artist_row_with_claim(
            &page.catalog,
            &held,
            &state.data_dir,
            artist,
            claims.get(&artist.id).copied(),
            Some(&reader),
        )
        .unwrap();
        if ambiguous {
            assert_eq!(row["biography"], "");
            assert!(row["biography_credit"].is_null());
            assert!(row["country"].is_null());
            assert!(row["activity"].is_null());
        } else {
            assert_eq!(row["biography"], "Retained artist biography.");
            assert_eq!(row["biography_credit"]["lang"], "fr");
            assert_eq!(row["country"], "AU");
            assert_eq!(row["activity"]["active"], true);
        }
    }
}

#[test]
fn a_current_artist_refusal_hides_the_same_legacy_origin_in_details_and_filters() {
    use aede_core::sources::{ArtistFacts, Confidence, MUSICBRAINZ, SourceReview};

    let fixture = crate::accounts_test_support::Fixture::new();
    let state = &fixture.0;
    let mut catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    let id = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let unrelated = "11111111-2222-4333-8444-555555555555";
    catalog.artists[0].mbid = Some(id.into());
    let requested = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        store::save_catalog_only(&catalog, &store::catalog_path(&state.data_dir)).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    let reader = store::sqlite::browse::Reader::open(&store::catalog_path(&state.data_dir))
        .unwrap()
        .unwrap();
    let indexed = reader.artists(0, 1).unwrap().catalog;
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: format!("mbid:{id}"),
        source: MUSICBRAINZ.into(),
        source_id: Some(id.into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            area: Some("Australia".into()),
            country_code: Some("AU".into()),
            active: Some(true),
            ..Default::default()
        }),
    });
    let rule = json!({
        "view":"countries", "countries":["AU"], "mode":"none", "query":"",
        "years":[0,9999], "alphabet":[0,26], "includeUnknownYear":true
    });
    let query = aede_core::query::parse(&format!("browse-v1:{rule}")).unwrap();
    let data = aede_core::user::UserData::default();
    for (rejected, known) in [(unrelated, true), (id, false)] {
        held.set_review(SourceReview {
            entity: requested.clone(),
            source: MUSICBRAINZ.into(),
            source_id: Some(rejected.to_ascii_uppercase()),
            decision: ReviewDecision::Rejected,
            reviewed_at: 2,
        });
        assert_eq!(
            aede_core::places::country_of(&catalog, &held, 0).as_deref(),
            known.then_some("Australia")
        );
        assert_eq!(
            aede_core::places::countries(&catalog, &held).len(),
            usize::from(known)
        );
        let context = aede_core::query::Context::new(&catalog, &data, "alice").with_sources(&held);
        assert_eq!(aede_core::query::run(&query, &context).is_empty(), !known);
        let claims = reader.artist_musicbrainz_claims(&indexed, &held).unwrap();
        let row = artist_row_with_claim(
            &indexed,
            &held,
            &state.data_dir,
            indexed.artist(0).unwrap(),
            claims.get(&0).copied(),
            Some(&reader),
        )
        .unwrap();
        assert_eq!(row["country"].as_str(), known.then_some("AU"));
        assert_eq!(row["origin"]["attribution"]["trusted"], known);
        assert_eq!(row["activity"]["active"].as_bool(), known.then_some(true));
        let groups = reader.origin_groups(&held).unwrap();
        assert_eq!(groups.get(&known.then(|| "AU".to_owned())), Some(&vec![0]));
    }
}

#[test]
fn album_presentation_retains_distinct_source_formats_without_filling_unknown_precision() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.files[0].properties.codec = "flac".into();
    catalog.files[0].properties.container = "flac".into();
    catalog.files[0].properties.sample_rate = Some(44_100);
    catalog.files[0].properties.bit_depth = Some(16);
    for (id, rate, depth) in [
        (1, Some(44_100), Some(16)),
        (2, Some(96_000), Some(24)),
        (3, None, None),
    ] {
        let mut file = catalog.files[0].clone();
        file.id = id;
        file.properties.sample_rate = rate;
        file.properties.bit_depth = depth;
        catalog.files.push(file);
        let mut track = catalog.tracks[0].clone();
        track.id = id;
        track.file_id = id;
        catalog.tracks.push(track);
        catalog.releases[0].track_ids.push(id);
    }
    let row = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(
        row["audio_formats"],
        json!([
            {"container":"flac","codec":"flac","sample_rate":null,"bit_depth":null},
            {"container":"flac","codec":"flac","sample_rate":44100,"bit_depth":16},
            {"container":"flac","codec":"flac","sample_rate":96000,"bit_depth":24}
        ])
    );
}

#[test]
fn album_presentation_exposes_the_shared_present_disc_count() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mut track = catalog.tracks[0].clone();
    track.id = catalog.tracks.len() as Id;
    track.disc_no = Some(3);
    catalog.releases[0].track_ids.push(track.id);
    catalog.tracks.push(track);
    let row = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(row["disc_count"], json!(2));
}

#[tokio::test]
async fn album_pages_expose_owned_local_publication_types_without_fetching_metadata() {
    let state = sample_state();
    {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.files[0]
            .tags
            .insert("releasetype".into(), vec!["EP".into()]);
        catalog.releases[0].year = Some(2004);
        catalog.releases[0].date = Some("2004-11-18".to_owned());
    }
    let AlbumPageResponse::Catalogue(page) = albums(
        State(state),
        Ok(Query(CataloguePaging::default())),
        Request::new(axum::body::Body::empty()),
    )
    .await
    .unwrap()
    .0
    else {
        panic!("expected an album catalogue page");
    };
    assert_eq!(page.items[0]["release_category"], json!("ep"));
    assert_eq!(page.items[0]["release_date"], json!("2004-11-18"));
}

#[test]
fn artist_track_pages_keep_exact_credits_and_original_album_positions() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    for id in 1..3 {
        let mut track = c.tracks[0].clone();
        track.id = id;
        c.tracks.push(track);
        c.releases[0].track_ids.push(id);
    }
    c.credits.clear();
    for (entity_kind, entity_id, role) in [
        (EntityKind::Track, 1, "performer"),
        (EntityKind::Track, 1, "composer"),
        (EntityKind::Release, 0, "main"),
    ] {
        c.credits.push(aede_core::model::Credit {
            artist_id: 0,
            entity_kind,
            entity_id,
            role: role.into(),
            source: "tags".into(),
            attributes: Vec::new(),
            credited_as: None,
            began: None,
            ended: None,
            order: None,
            source_id: None,
        });
    }
    let album = reference_of(&c, EntityKind::Release, 0).unwrap();
    let artist = reference_of(&c, EntityKind::Artist, 0).unwrap();
    let result = track_pages::listing(&c, Some(&album), 0, 50, None, Some(&artist), None).unwrap();
    assert_eq!(result["total"], 1);
    assert_eq!(
        result["items"][0]["reference"],
        reference_of(&c, EntityKind::Track, 1).unwrap()
    );
    assert_eq!(result["items"][0]["album_position"], 2);
    assert_eq!(
        track_pages::listing(&c, Some(&album), 1, 50, None, Some(&artist), None).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        track_pages::listing(
            &c,
            Some(&album),
            0,
            50,
            Some("no matching title"),
            Some(&artist),
            None,
        )
        .unwrap()["total"],
        0
    );
    assert!(track_pages::listing(&c, Some(&album), 0, 50, None, Some(&album), None).is_err());
    assert!(
        track_pages::listing(&c, Some(&album), 0, 50, None, Some("artist:absent"), None).is_err()
    );
}

#[test]
fn artist_activity_keeps_explicit_false_unknown_and_trusted_identity_distinct() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mut sources = Sources::default();
    let id = "11111111-1111-4111-8111-111111111111";
    catalog.artists[0].mbid = Some(id.into());
    for active in [Some(true), Some(false), None] {
        sources.set(aede_core::sources::SourceRecord {
            key: catalog.artists[0].key.clone(),
            source: aede_core::sources::MUSICBRAINZ.into(),
            source_id: Some(id.into()),
            fetched_at: 123,
            confidence: aede_core::sources::Confidence::Identified,
            facts: Facts::Artist(aede_core::sources::ArtistFacts {
                active,
                began: Some("1987-03".into()),
                ended: active.is_none().then(|| "1999".into()),
                homepage: Some("https://example.org/".into()),
                kind: Some("Group".into()),
                ..Default::default()
            }),
        });
        let row = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
        assert_eq!(row["activity"]["active"], json!(active));
        assert_eq!(row["activity"]["kind"], "Group");
        assert_eq!(row["activity"]["began"], "1987-03");
        assert_eq!(
            row["activity"]["ended"],
            json!(active.is_none().then_some("1999"))
        );
        assert_eq!(row["activity"]["homepage"], "https://example.org/");
        assert_eq!(row["activity"]["source"], "musicbrainz");
        assert_eq!(row["activity"]["source_id"], id);
    }
    catalog.artists[0].mbid = Some("22222222-2222-4222-8222-222222222222".into());
    let row = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
    assert!(row["activity"].is_null());
    assert!(
        artist_row(
            &catalog,
            &Sources::default(),
            &state.data_dir,
            &catalog.artists[0]
        )
        .unwrap()["activity"]
            .is_null()
    );
}

#[tokio::test]
async fn indexed_album_genres_include_associated_editions_and_count_all_pages() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server};
    use aede_core::{
        model::{EntityKind, Genre, GenreLink, ScannedFile},
        tags::RawTags,
    };

    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let files = (0..15)
        .map(|i| {
            let title = format!("Album {i:02}");
            let (artist, album_artist, genre) = match i {
                0 => ("Rock artist", "Rock artist", "Rock"),
                1..=9 => ("Rock artist", "Rock artist", ""),
                10 => ("Rock artist", "Guest host", ""),
                11 => ("Guest host", "Guest host", ""),
                12 => ("Compilation guest", "", "Jazz"),
                13 => ("Metal artist", "Metal artist", "Metal"),
                _ => ("Unclassified", "Unclassified", ""),
            };
            let mut tags = RawTags::default();
            tags.insert("title", "Track");
            tags.insert("album", &title);
            tags.insert("artist", artist);
            if !album_artist.is_empty() {
                tags.insert("albumartist", album_artist);
            } else {
                tags.insert("compilation", "1");
            }
            if !genre.is_empty() {
                tags.insert("genre", genre);
            }
            ScannedFile {
                path: format!("/music/{title}/Track.flac"),
                size: 100,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let mut catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    for (name, kind, id) in [
        ("Track only", EntityKind::Track, catalog.tracks[0].id),
        ("Artist only", EntityKind::Artist, catalog.artists[0].id),
    ] {
        let genre_id = catalog.genres.len().try_into().unwrap();
        catalog.genres.push(Genre {
            id: genre_id,
            name: name.into(),
            key: name.to_lowercase(),
        });
        catalog.genre_links.push(GenreLink {
            genre_id,
            entity_kind: kind,
            entity_id: id,
        });
    }
    store::save_catalog_only(&catalog, &path).unwrap();
    let mut known = crate::runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    let (address, server) = start_server(state.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let read = |route: &str| {
            let (status, value, _) = http(address, "GET", route, Some(&token), "");
            assert_eq!(status, 200, "{route}: {value}");
            value
        };
        let facets = read("/api/v1/presentation/facets?kind=album_genres");
        let (status, refusal, _) = http(
            address,
            "GET",
            "/api/v1/presentation/facets?kind=album_genres",
            Some(&token),
            "{}",
        );
        assert_eq!(status, 400, "{refusal}");
        assert_eq!(refusal["error"]["code"], "invalid_body");
        assert_eq!(
            facets["items"],
            json!([{"key":"Jazz"},{"key":"Metal"},{"key":"Rock"}])
        );
        let revision = &facets["catalog_revision"];
        let track_facets = read("/api/v1/presentation/facets?kind=track_genres");
        assert_eq!(
            track_facets["items"],
            json!([{"key":"Jazz"},{"key":"Metal"},{"key":"Rock"},{"key":"Track only"}])
        );
        assert_eq!(&track_facets["catalog_revision"], revision);
        let last_track_facets =
            read("/api/v1/presentation/facets?kind=track_genres&offset=2&limit=2");
        assert_eq!(last_track_facets["total"], 4);
        assert_eq!(
            last_track_facets["items"],
            json!([{"key":"Rock"},{"key":"Track only"}])
        );
        let selected = |genres: Value, extra: &str| {
            let genres = encoded(&genres.to_string());
            read(&format!(
                "/api/v1/presentation/albums?view=genres&genres={genres}{extra}"
            ))
        };
        let first = selected(json!(["Rock"]), "&sort=name&limit=8");
        assert_eq!(first["total"], 11);
        assert_eq!(first["items"].as_array().unwrap().len(), 8);
        let second = selected(json!(["Rock"]), "&sort=name&limit=8&offset=8");
        assert_eq!(second["total"], first["total"]);
        assert_eq!(&second["catalog_revision"], revision);
        assert_eq!(second["items"][2]["title"], "Album 10");
        assert_eq!(selected(json!(["Rock", "Jazz", "Metal"]), "")["total"], 13);
        assert_eq!(
            selected(json!(["Jazz"]), "")["items"][0]["title"],
            "Album 12"
        );
        assert_eq!(selected(json!(["Rock"]), "&q=album+10")["total"], 1);
        assert_eq!(selected(json!([]), "")["total"], 15);
        let status = read("/api/v1/status");
        let capabilities = status["capabilities"].as_array().unwrap();
        assert!(capabilities.contains(&json!("catalogue_album_genres_v1")));
        assert!(capabilities.contains(&json!("catalogue_track_genres_v1")));
    })
    .await
    .unwrap();
    assert!(state.catalog.read().await.is_none());
    server.abort();
}

#[tokio::test]
async fn sqlite_alphabet_jumps_use_complete_filtered_order_in_both_directions() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::start_server;
    use aede_core::{
        model::ScannedFile,
        sources::{self, ArtistFacts, Confidence, SourceRecord},
        tags::RawTags,
    };

    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let files = [
        ("1984", "1984", "Ancient", "2000"),
        ("The Echo", "The Écho", "Zoé", "2000"),
        ("Zephyr", "Zephyr", "Zoé", "2000"),
        ("Язык", "Язык", "Язык", "2000"),
        ("...Zeppelin", "Absent", "Ancient", "2010"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (album, artist, composer, date))| {
        let mut tags = RawTags::default();
        tags.insert("title", "Track");
        tags.insert("album", album);
        tags.insert("artist", artist);
        tags.insert("albumartist", artist);
        tags.insert("composer", composer);
        tags.insert("date", date);
        ScannedFile {
            path: format!("/music/{i}/Track.flac"),
            size: 100,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    })
    .collect();
    let mut catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    catalog.file_added_at.clear();
    for (i, file) in catalog.files.iter().enumerate().skip(1) {
        catalog
            .file_added_at
            .insert(file.path.clone(), 100 + i as u64);
    }
    store::save_catalog_only(&catalog, &path).unwrap();
    let mut known = crate::runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    let (address, server) = start_server(state.clone()).await;
    let data_dir = state.data_dir.clone();
    let resident = state.catalog.clone();
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let read = |route: &str| {
            let (status, value, _) = http(address, "GET", route, Some(&token), "");
            assert_eq!(status, 200, "{route}: {value}");
            value
        };
        let base = "/api/v1/presentation/albums?sort=name&limit=1&year_min=2000&year_max=2000";
        let added = "/api/v1/presentation/albums?sort=added&order=desc&limit=1";
        assert_eq!(read(added)["items"][0]["title"], "...Zeppelin");
        assert_eq!(read(&format!("{added}&offset=1"))["items"][0]["title"], "Язык");
        assert_eq!(read(&format!("{added}&offset=4"))["items"][0]["title"], "1984");
        assert_eq!(read(&format!("{added}&added_min=0&added_max=103"))["items"][0]["title"], "Язык");
        assert_eq!(read(&format!("{added}&added_min=0&added_max=103"))["total"], 3);
        assert!(read("/api/v1/status")["capabilities"].as_array().unwrap().iter().any(|value| value == "catalogue_added_order_v1"));
        let (status, _, _) = http(address, "GET", "/api/v1/presentation/artists?sort=added", Some(&token), "");
        assert_eq!(status, 400);
        let picker = "/api/v1/presentation/albums?sort=picker&limit=1";
        assert_eq!(read(picker)["items"][0]["title"], "...Zeppelin");
        assert_eq!(read(&format!("{picker}&offset=1"))["items"][0]["title"], "1984");
        let named = "/api/v1/presentation/albums?sort=name&limit=1";
        let punctuated = read(&format!("{named}&alphabet=true"));
        assert_eq!(punctuated["items"][0]["title"], "...Zeppelin");
        assert_eq!(punctuated["items"][0]["browse_initial"], "#");
        assert_eq!(punctuated["alphabet"][0], json!({"letter":"#","offset":0,"count":3}));
        assert_eq!(read(&format!("{named}&offset=1"))["items"][0]["title"], "1984");
        assert_eq!(
            read(&format!("{named}&order=desc&offset=4"))["items"][0]["title"],
            "...Zeppelin"
        );
        assert_eq!(
            read(&format!("{named}&q=Zeppelin&initial_min=0&initial_max=0"))["total"],
            1
        );
        let ancient = read(&format!("{named}&view=composers"));
        assert_eq!(ancient["items"][0]["title"], "...Zeppelin");
        assert_eq!(ancient["items"][0]["browse_initial"], "A");
        let first = read(&format!("{base}&alphabet=true"));
        // Title filters retain the article, independently of the E sort landmark.
        assert_eq!(read(&format!("{base}&initial_min=5&initial_max=5"))["total"], 0);
        let histogram = read(&format!("{base}&initial_min=20&initial_max=20&histogram=true"));
        assert_eq!(histogram["total"], 1);
        assert_eq!(histogram["histogram"]["years"], json!([{"value":2000,"count":1}]));
        assert_eq!(
            histogram["histogram"]["alphabet"],
            json!([{"value":0,"count":2},{"value":20,"count":1},{"value":26,"count":1}])
        );
        let histogram = read("/api/v1/presentation/artists?view=artists&sort=name&limit=1&year_min=2010&year_max=2010&histogram=true");
        assert_eq!(histogram["histogram"]["years"], json!([{"value":2000,"count":4},{"value":2010,"count":1}]));
        assert_eq!(histogram["histogram"]["alphabet"], json!([{"value":1,"count":1}]));
        assert_eq!(first["total"], 4);
        assert_eq!(first["items"][0]["browse_initial"], "#");
        assert_eq!(
            first["alphabet"],
            json!([
                {"letter":"#","offset":0,"count":2},
                {"letter":"E","offset":1,"count":1},
                {"letter":"Z","offset":2,"count":1},
            ])
        );
        let echo = read(&format!("{base}&offset=1"));
        assert_eq!(echo["catalog_revision"], first["catalog_revision"]);
        assert_eq!(echo["items"][0]["browse_initial"], "E");
        assert_eq!(echo["items"][0]["browse_sort_name"], "echo");
        assert!(echo.get("alphabet").is_none());
        let reverse = read(&format!("{base}&order=desc&alphabet=true"));
        assert_eq!(
            reverse["alphabet"],
            json!([
                {"letter":"#","offset":0,"count":2},
                {"letter":"E","offset":2,"count":1},
                {"letter":"Z","offset":1,"count":1},
            ])
        );
        assert_eq!(
            read(&format!("{base}&q=zen&alphabet=true"))["alphabet"],
            json!([])
        );
        let composers = read(&format!("{base}&view=composers&alphabet=true&offset=1"));
        assert_eq!(
            composers["alphabet"],
            json!([
                {"letter":"#","offset":3,"count":1},
                {"letter":"A","offset":0,"count":1},
                {"letter":"Z","offset":1,"count":2},
            ])
        );
        assert_eq!(composers["items"][0]["browse_initial"], "Z");
        assert_eq!(composers["items"][0]["browse_sort_name"], "zoe");
        assert_eq!(composers["items"][0]["browse_sort_title"], "echo");
        let artists = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&offset=1",
        );
        assert_eq!(artists["total"], 5);
        assert_eq!(
            artists["alphabet"][2],
            json!({"letter":"E","offset":2,"count":1})
        );
        assert_eq!(artists["items"][0]["browse_initial"], "A");
        let artist = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&offset=2",
        );
        let artist = &artist["items"][0];
        let key = EntityRef::parse_token(artist["reference"].as_str().unwrap())
            .unwrap()
            .key;
        let mut sources = Sources::default();
        sources.set(SourceRecord {
            key,
            source: sources::ARTIST_DISPLAY.into(),
            source_id: None,
            fetched_at: 42,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                sort_name: Some("The Zêzè".into()),
                aliases: vec!["Scène Secrète".into(), "Nom de Concert".into()],
                ..Default::default()
            }),
        });
        sources::save(&sources, &sources::sources_path(&data_dir)).unwrap();
        let updated = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&offset=3",
        );
        assert_eq!(
            updated["alphabet"][2],
            json!({"letter":"Z","offset":2,"count":2})
        );
        assert_eq!(updated["items"][0]["browse_sort_name"], "zeze");
        assert_eq!(updated["items"][0]["browse_initial"], "Z");
        assert_eq!(updated["items"][0]["reference"], artist["reference"]);
        let filtered = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&initial_min=26&initial_max=26&q=zeze",
        );
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["items"][0]["reference"], artist["reference"]);
        let alias = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&q=scene%20secrete",
        );
        assert_eq!(alias["total"], 1);
        assert_eq!(alias["items"][0]["reference"], artist["reference"]);
        assert_eq!(alias["alphabet"], json!([{"letter":"Z","offset":0,"count":1}]));
        let alias_boundary = read(
            "/api/v1/presentation/artists?view=artists&sort=name&limit=1&q=secrete%20nom",
        );
        assert_eq!(alias_boundary["total"], 0);
        assert_eq!(
            http(
                address,
                "GET",
                "/api/v1/presentation/albums?alphabet=true",
                Some(&token),
                ""
            )
            .0,
            400
        );
        assert!(
            read("/api/v1/status")["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!("catalogue_alphabet_v1"))
        );
        // The indexed browse routes above never load the full graph. Coverage may load it.
        assert!(resident.blocking_read().is_none());
        for (direction, order) in [("asc", "asc"), ("desc", "desc")] {
            for offset in 0..5 {
                let picker = read(&format!("{picker}&order={order}&offset={offset}"));
                let analysis = read(&format!(
                    "/api/v1/presentation/analysis?sort=title&direction={direction}&limit=1&offset={offset}"
                ));
                assert_eq!(analysis["items"][0]["reference"], picker["items"][0]["reference"]);
            }
        }
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn running_server_switches_to_sqlite_and_waits_for_a_matching_catalog_revision() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::start_server;
    use tower::ServiceExt;

    let fixture = Fixture::new();
    let state = &fixture.0;
    let old_path = store::catalog_path(&state.data_dir);
    let folder = state.data_dir.join("Édition & Archive");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("cover.png");
    std::fs::write(
        &cover,
        include_bytes!("../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.releases[0].folder = folder.to_string_lossy().into_owned();
        catalog.releases[0].cover_path = Some(cover.to_string_lossy().into_owned());
        catalog
            .file_added_at
            .insert(catalog.files[0].path.clone(), 55);
        store::save_catalog_only(catalog, &old_path).unwrap();
    }
    let mut known = crate::runtime::storage_stamp(&old_path);
    let mut failure = None;
    let (address, server) = start_server(state.clone()).await;
    let token = tokio::task::spawn_blocking(move || login(address, "alice"))
        .await
        .unwrap();
    let read = async |path: String| {
        let token = token.clone();
        tokio::task::spawn_blocking(move || http(address, "GET", &path, Some(&token), ""))
            .await
            .unwrap()
    };
    const TRACKS: &str = "/api/v1/presentation/tracks?limit=1";
    let (status, legacy, _) = read(TRACKS.into()).await;
    assert_eq!(status, 200);
    assert!(legacy.get("tracks_on_demand").is_none());
    let routes = [
        "/api/v1/presentation/artists?limit=1",
        "/api/v1/presentation/albums?limit=1",
        "/api/v1/labels?limit=1",
    ];
    let mut baselines = Vec::new();
    for route in routes {
        let (status, page, _) = read(route.into()).await;
        assert_eq!(status, 200, "{page}");
        baselines.push(page);
    }

    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&old_path, state, &mut known, &mut failure).await;
    let (status, indexed, _) = read(TRACKS.into()).await;
    assert_eq!(status, 200, "{indexed}");
    assert_eq!(indexed["tracks_on_demand"], true);
    assert_eq!(indexed["items"], legacy["items"]);
    assert_eq!(indexed["total"], legacy["total"]);
    for (selector, total) in [
        ("year_min=9999&year_max=9999&unknown_year=false", 0),
        ("initial_min=26&initial_max=26", 0),
        ("order=desc", baselines[0]["total"].as_u64().unwrap()),
    ] {
        let (status, page, _) =
            read(format!("/api/v1/presentation/artists?limit=1&{selector}")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], total);
        assert!(
            page.get("catalogue_on_demand").is_none(),
            "{selector}: {page}"
        );
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
    }
    let (status, summary, _) = read("/api/v1/library".into()).await;
    assert_eq!(status, 200, "{summary}");
    assert_eq!(
        summary["indexed_catalogue_revision"],
        indexed["tracks_revision"]
    );
    let release = legacy["items"][0]["release"].as_str().unwrap();
    {
        let _graph_writer = state.catalog.write().await;
        let route = format!(
            "/api/v1/artwork?kind=cover&ref={}",
            crate::test_support::encoded(release)
        );
        let request = Request::builder()
            .uri(route)
            .header(header::HOST, address.to_string())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(axum::body::Body::empty())
            .unwrap();
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            crate::router(state.clone(), address).oneshot(request),
        )
        .await
        .expect("indexed artwork must finish without waiting for the graph lock")
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    let filter = crate::test_support::encoded(
        r#"{"mode":"alphabet","years":[1900,2100],"alphabet":[0,0],"includeUnknownYear":true,"query":"","view":"tracks"}"#,
    );
    let (status, filtered, _) = read(format!("{TRACKS}&browse={filter}&histogram=true")).await;
    assert_eq!(status, 200, "{filtered}");
    assert_eq!(filtered["total"], 0);
    assert_eq!(
        filtered["histogram"]["alphabet"],
        json!([{"value":8,"count":1}])
    );
    assert_eq!(filtered["tracks_revision"], indexed["tracks_revision"]);
    let route = format!("{TRACKS}&ref={}", crate::test_support::encoded(release));
    let (status, album_tracks, _) = read(route).await;
    assert_eq!(status, 200, "{album_tracks}");
    assert_eq!(album_tracks["items"], indexed["items"]);
    assert!(album_tracks.get("storage").is_some());
    let (status, booklets, _) = read(format!(
        "/api/v1/booklets?ref={}",
        crate::test_support::encoded(release)
    ))
    .await;
    assert_eq!(status, 200, "{booklets}");
    assert!(booklets["items"].is_array());
    let track = crate::test_support::encoded(indexed["items"][0]["reference"].as_str().unwrap());
    let (status, lyrics, _) = read(format!("/api/v1/lyrics?track={track}")).await;
    assert_eq!(status, 409, "{lyrics}");
    assert_eq!(lyrics["error"]["code"], "source_changed");
    let (status, waveform, _) = read(format!("/api/v1/waveform?ref={track}")).await;
    assert_eq!(status, 409, "{waveform}");
    assert_eq!(waveform["error"]["code"], "waveform_unavailable");
    let greeting = json!({"text":"AC/DC recorded \"Hells Bells\"."}).to_string();
    let biography_token = token.clone();
    let (status, mentions, _) = tokio::task::spawn_blocking(move || {
        for (route, body) in [
            (
                "/api/v1/presentation/biography-links?ignored=true",
                greeting.as_str(),
            ),
            ("/api/v1/presentation/biography-links", r#"["AC/DC"]"#),
        ] {
            let (status, refusal, _) = http(address, "POST", route, Some(&biography_token), body);
            assert_eq!(status, 400, "{refusal}");
        }
        http(
            address,
            "POST",
            "/api/v1/presentation/biography-links",
            Some(&biography_token),
            &greeting,
        )
    })
    .await
    .unwrap();
    assert_eq!(status, 200, "{mentions}");
    assert_eq!(mentions["catalog_revision"], indexed["tracks_revision"]);
    assert_eq!(mentions["artists"][0]["name"], "AC/DC");
    assert_eq!(
        mentions["tracks"][0]["reference"],
        indexed["items"][0]["reference"]
    );
    assert!(state.catalog.read().await.is_none());

    for (low, high, expected) in [(50, 60, 1), (56, 60, 0), (40, 54, 0)] {
        let (status, page, _) = read(format!(
            "/api/v1/presentation/albums?added_min={low}&added_max={high}&limit=1"
        ))
        .await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], expected);
        assert_eq!(page["items"].as_array().unwrap().len(), expected);
    }
    for (route, baseline) in routes.into_iter().zip(&baselines) {
        let (status, mut page, _) = read(route.into()).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(
            page.as_object_mut().unwrap().remove("catalog_revision"),
            Some(indexed["tracks_revision"].clone())
        );
        if route.contains("presentation/artists") {
            let demand = page
                .as_object_mut()
                .unwrap()
                .remove("catalogue_on_demand")
                .unwrap();
            assert_eq!(demand["revision"], indexed["tracks_revision"]);
            assert_eq!(demand["artists"], baseline["total"]);
            assert_eq!(demand["tracks"], indexed["total"]);
            assert_eq!(demand["labels"], 1);
        }
        assert_eq!(&page, baseline, "{route}");
        if let Some(reference) = baseline["items"][0]["reference"].as_str() {
            if route.contains("presentation") {
                let encoded = crate::test_support::encoded(reference);
                let (status, single, _) = read(format!("{route}&ref={encoded}")).await;
                assert_eq!(status, 200, "{single}");
                assert_eq!(single["items"], baseline["items"]);
            } else {
                let encoded = crate::test_support::encoded(reference);
                let (status, label, _) =
                    read(format!("/api/v1/label?metadata_only=true&ref={encoded}")).await;
                assert_eq!(status, 200, "{label}");
                assert_eq!(label["releases"], json!([]));
                let (status, albums, _) =
                    read(format!("/api/v1/presentation/albums?label={encoded}")).await;
                assert_eq!(status, 200, "{albums}");
                assert_eq!(albums["total"], baseline["items"][0]["release_count"]);
            }
        }
    }
    for (path, expected) in [
        ("facets?kind=genres", json!([{"key":"Rock"}])),
        ("facets?kind=countries", json!([{"key":null,"count":1}])),
    ] {
        let (status, page, _) = read(format!("/api/v1/presentation/{path}&limit=1")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
        assert_eq!(page["items"], expected);
    }
    for (path, total) in [
        ("artists?view=genres&genres=%5B%22Rock%22%5D", 1),
        ("artists?view=genres&genres=%5B%22Jazz%22%5D", 0),
        ("artists?view=countries&countries=%5Bnull%5D", 1),
        ("albums?view=composers", 0),
    ] {
        let (status, page, _) = read(format!("/api/v1/presentation/{path}&limit=1")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
        assert_eq!(page["total"], total);
        if path.starts_with("artists?") && total == 1 {
            assert!(
                page["items"][0]["cover_release"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("release:"))
            );
        }
    }
    for (route, baseline) in routes[..2].iter().zip(&baselines) {
        let reference = baseline["items"][0]["reference"].as_str().unwrap();
        let (prefix, _) = reference.split_once(':').unwrap();
        let selection = json!([reference, format!("{prefix}:missing"), reference]);
        let encoded = crate::test_support::encoded(&selection.to_string());
        let (status, page, _) = read(format!("{route}&refs={encoded}")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["items"], baseline["items"]);
        if prefix == "release" {
            assert_eq!(
                page["items"][0]["search_fields"][0],
                baselines[0]["items"][0]["name"]
            );
        }
        assert_eq!(page["total"], 1);
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
        let (status, empty, _) = read(format!("{route}&refs={encoded}&offset=1")).await;
        assert_eq!(status, 200, "{empty}");
        assert_eq!(empty["items"], json!([]));
        assert_eq!(empty["total"], 1);
        assert_eq!(
            read(format!("{route}&refs={encoded}&sort=name")).await.0,
            400
        );
        assert_eq!(
            read(format!("{route}&refs=%5B%22track%3Ax%22%5D")).await.0,
            400
        );
    }
    assert!(state.catalog.read().await.is_none());
    assert_eq!(read("/api/v1/tracks?limit=1".into()).await.0, 200);
    assert!(state.catalog.read().await.is_some());

    let path = store::catalog_path(&state.data_dir);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        let mut graph = store::load(&path).unwrap().unwrap();
        graph.tracks[0].title = "Updated title in the same scan second".into();
        store::save_catalog_only(&graph, &path).unwrap();
    }
    assert_eq!(read(TRACKS.into()).await.0, 503);
    crate::runtime::refresh_catalog(&old_path, state, &mut known, &mut failure).await;
    let (status, updated, _) = read(TRACKS.into()).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["scanned_at"], indexed["scanned_at"]);
    assert_ne!(updated["tracks_revision"], indexed["tracks_revision"]);
    assert_eq!(
        updated["items"][0]["title"],
        "Updated title in the same scan second"
    );
    server.abort();
}

#[tokio::test]
async fn sqlite_migration_preserves_details_search_diagnostics_and_private_collections() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server};

    let fixture = Fixture::new();
    let state = &fixture.0;
    let catalog = state.catalog.read().await.as_ref().unwrap().clone();
    let entity = |kind| encoded(&EntityRef::of(&catalog, kind, 0).unwrap().to_token());
    let artist = entity(EntityKind::Artist);
    let album = entity(EntityKind::Release);
    let track = entity(EntityKind::Track);
    let label = entity(EntityKind::Label);
    let mut routes: Vec<String> = [
        "/api/v1/stats?limit=1",
        "/api/v1/doctor?limit=1",
        "/api/v1/credit-audit?limit=1",
        "/api/v1/roots?limit=1",
        "/api/v1/countries?limit=1",
        "/api/v1/years?limit=1",
        "/api/v1/search?q=Black&limit=1",
        "/api/v1/query?q=genre%3ARock&limit=1",
        "/api/me/v1/annotations?limit=1",
        "/api/me/v1/history?limit=1",
        "/api/me/v1/collections?limit=1",
        "/api/me/v1/collection?name=fixture",
        "/api/me/v1/collection/albums?name=fixture",
        "/api/me/v1/search?expression=rating%3A%3D4&limit=1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    routes.extend([
        format!("/api/v1/artist?ref={artist}"),
        format!("/api/v1/album?ref={album}"),
        format!("/api/v1/track?ref={track}"),
        format!("/api/v1/label?ref={label}"),
        format!("/api/v1/relations?ref={artist}"),
        format!("/api/me/v1/annotation?ref={track}"),
        format!("/api/me/v1/presentation/playback?ref={album}"),
    ]);
    for kind in [
        EntityKind::Recording,
        EntityKind::Work,
        EntityKind::ReleaseGroup,
    ] {
        routes.push(format!("/api/v1/music?ref={}", entity(kind)));
    }
    let (address, server) = start_server(state.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        assert_eq!(
            http(
                address,
                "PUT",
                &format!("/api/me/v1/annotation?ref={track}"),
                Some(&token),
                r#"{"rating":4,"loved":true,"tags":["fixture"],"note":"Retained note"}"#
            )
            .0,
            200
        );
        assert_eq!(
            http(
                address,
                "PUT",
                "/api/me/v1/collection?name=fixture",
                Some(&token),
                r#"{"expression":"rating:=4"}"#
            )
            .0,
            200
        );
        let mut known = crate::runtime::storage_stamp(&store::catalog_path(&fixture.0.data_dir));
        let legacy_path = store::catalog_path(&fixture.0.data_dir);
        let original = std::fs::read(&legacy_path).unwrap();
        let baselines: Vec<_> = routes
            .iter()
            .map(|route| {
                let (status, value, _) = http(address, "GET", route, Some(&token), "");
                assert_eq!(status, 200, "{route}: {value}");
                value
            })
            .collect();
        {
            let _lock = StoreLock::acquire(&fixture.0.data_dir).unwrap();
            assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
        }
        let mut failure = None;
        tokio::runtime::Handle::current().block_on(crate::runtime::refresh_catalog(
            &legacy_path,
            &fixture.0,
            &mut known,
            &mut failure,
        ));
        assert!(fixture.0.catalog.blocking_read().is_none());
        for (route, mut baseline) in routes.iter().zip(baselines) {
            let (status, mut value, _) = http(address, "GET", route, Some(&token), "");
            assert_eq!(status, 200, "{route}: {value}");
            if route.starts_with("/api/v1/stats?") {
                let revision = |page: &mut serde_json::Value| {
                    page.as_object_mut()
                        .unwrap()
                        .remove("catalog_revision")
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .parse::<u64>()
                        .unwrap()
                };
                assert_ne!(revision(&mut baseline), revision(&mut value));
            }
            assert_eq!(value, baseline, "{route}");
        }
        assert_eq!(std::fs::read(legacy_path).unwrap(), original);
    })
    .await
    .unwrap();
    server.abort();
}
