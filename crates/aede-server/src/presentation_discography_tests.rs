use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server};
use aede_core::{model::ScannedFile, store_lock::StoreLock, tags::RawTags};

#[test]
fn guest_discography_groups_cue_copies_using_the_uncredited_tagged_edition() {
    use aede_core::json::Json as CoreJson;

    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let state = &fixture.0;
        let path = store::catalog_path(&state.data_dir);
        let files = (0..3)
            .map(|index| {
                let mut tags = RawTags::default();
                for (key, value) in [
                    ("title", "Opening"),
                    ("album", "Example Album"),
                    ("artist", if index == 0 { "Host" } else { "Guest" }),
                    ("albumartist", "Host"),
                    ("releasetype", "album"),
                    ("date", "2003"),
                    ("tracknumber", "1"),
                ] {
                    tags.insert(key, value);
                }
                tags.properties.duration_ms = Some(10_000);
                tags.properties.sample_rate = Some(44_100);
                tags.properties.bit_depth = Some(16);
                tags.properties.channels = Some(2);
                let format = if index == 0 { "flac" } else { "ape" };
                tags.properties.container = format.into();
                tags.properties.codec = format.into();
                if index == 0 {
                    tags.insert(
                        "musicbrainz_releasegroupid",
                        "11111111-1111-4111-8111-111111111111",
                    );
                }
                ScannedFile {
                    path: format!("/music/edition-{index}/Opening.{format}"),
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
        let member = "cue-track-01";
        for track in &mut catalog.tracks {
            if catalog.files[track.file_id as usize].path.ends_with(".ape") {
                track.image_member = Some(member.into());
            }
        }
        // Build retained CUE coordinates through the ordinary catalogue reader.
        let mut document = store::to_json(&catalog);
        let mut files = document.get("file").unwrap().as_arr().unwrap().to_vec();
        for file in files
            .iter_mut()
            .filter(|file| file.field_str("path").unwrap().ends_with(".ape"))
        {
            let mut range = CoreJson::obj();
            range.set("sheet", "Opening.cue".into());
            range.set("number", 1u32.into());
            range.set("start", 0u64.into());
            range.set("end", 441_000u64.into());
            let mut entry = file.clone();
            entry.set("path", member.into());
            entry.set("cue", range);
            let mut image = CoreJson::obj();
            image.set("filesystem", "cue".into());
            image.set("entries", CoreJson::Arr(vec![entry]));
            file.set("data_image", image);
        }
        document.set("file", CoreJson::Arr(files));
        document.set("format_version", store::FORMAT_VERSION.into());
        let catalog = store::from_json(&document).unwrap();
        let guest = catalog
            .artists
            .iter()
            .find(|row| row.name == "Guest")
            .unwrap();
        let artist = reference_of(&catalog, EntityKind::Artist, guest.id).unwrap();
        let guest_editions = catalog.releases_of_artist(guest.id);
        assert_eq!(guest_editions.len(), 2);
        for &id in &guest_editions {
            assert_eq!(
                catalog.cue_edition_group(catalog.release(id).unwrap()),
                Some(0)
            );
        }
        let representative =
            reference_of(&catalog, EntityKind::Release, guest_editions[0]).unwrap();
        store::save_catalog_only(&catalog, &path).unwrap();
        *state.catalog.write().await = Some(catalog);
        let mut publication = crate::runtime::storage_stamp(&path);
        let (address, server) = start_server(state.clone()).await;
        let token = login(address, "alice");
        for sqlite in [false, true] {
            if sqlite {
                {
                    let _lock = StoreLock::acquire(&state.data_dir).unwrap();
                    assert!(store::sqlite::migrate(&state.data_dir).unwrap());
                }
                crate::runtime::refresh_catalog(&path, state, &mut publication, &mut None).await;
                assert!(state.catalog.read().await.is_none());
            }
            let route = format!(
                "/api/v1/presentation/albums?discography=true&artist={}&limit=1",
                encoded(&artist)
            );
            let (status, page, _) = http(address, "GET", &route, Some(&token), "");
            assert_eq!(status, 200, "sqlite={sqlite}: {page}");
            assert_eq!(page["total"], 1, "sqlite={sqlite}: {page}");
            assert_eq!(page["categories"], json!({"album":1}));
            assert_eq!(page["items"][0]["reference"], representative);
            assert_eq!(page["principal"], false);
            let separate = format!("{route}&separate_editions=true&offset=1");
            let (status, page, _) = http(address, "GET", &separate, Some(&token), "");
            assert_eq!(status, 200, "sqlite={sqlite}: {page}");
            assert_eq!(page["total"], 2);
            assert_eq!(page["categories"], json!({"album":2}));
            assert_ne!(page["items"][0]["reference"], representative);
        }
        server.abort();
    });
}

#[test]
fn m2_surfaces_audit_discography_groups_only_the_selected_artists_editions() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let state = &fixture.0;
        let path = store::catalog_path(&state.data_dir);
        let files = [("Alpha", "Edition A"), ("Beta", "Edition B"), ("Alpha", "Edition C")]
            .into_iter().enumerate().map(|(index, (artist, title))| {
                let mut tags = RawTags::default();
                tags.insert("title", "Track");
                tags.insert("album", title);
                tags.insert("artist", artist);
                tags.insert("albumartist", artist);
                tags.insert("releasetype", "album");
                tags.insert("date", (2000 + index).to_string());
                tags.insert("musicbrainz_releasegroupid", "abcdefab-cdef-4abc-8def-abcdefabcdef");
                ScannedFile {
                    path: format!("/music/edition-{index}/Track.flac"), size: 100, mtime: 1, tags,
                    folder_cover: None, sidecar: None, integrity: None, fingerprint: None,
                }
            }).collect();
        let catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
        assert_eq!(catalog.release_groups.len(), 1);
        assert_eq!(catalog.release_groups[0].release_ids, [0, 1, 2]);
        let artists: Vec<_> = ["Alpha", "Beta"].into_iter().map(|name| {
            let id = catalog.artists.iter().find(|artist| artist.name == name).unwrap().id;
            reference_of(&catalog, EntityKind::Artist, id).unwrap()
        }).collect();
        let editions: Vec<_> = (0..3).map(|id| {
            EntityRef::of(&catalog, EntityKind::Release, id).unwrap()
        }).collect();
        let mut data = aede_core::user::UserData::default();
        let accounts = fixture.accounts();
        data.entry(&accounts.find("alice").unwrap().id, &editions[0], 1).preferred_edition = true;
        data.entry(&accounts.find("bob").unwrap().id, &editions[1], 1).preferred_edition = true;
        let personal_path = aede_core::user::user_path(&state.data_dir);
        aede_core::user::save(&data, &personal_path).unwrap();
        let personal_before = std::fs::read(&personal_path).unwrap();
        store::save_catalog_only(&catalog, &path).unwrap();
        let loaded = store::load_catalog_only(&path).unwrap().unwrap();
        assert_eq!(store::to_json(&loaded), store::to_json(&catalog));
        *state.catalog.write().await = Some(loaded);
        let mut publication = crate::runtime::storage_stamp(&path);
        let (address, server) = start_server(state.clone()).await;
        let alice = login(address, "alice");
        let bob = login(address, "bob");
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
            let catalog_before = std::fs::read(&catalog_path).unwrap();
            for (owner, token) in [("alice", &alice), ("bob", &bob)] {
                for (artist, reference) in artists.iter().enumerate() {
                    for separate in [false, true] {
                        let selected = if artist == 0 && separate { vec![0, 2] }
                            else if artist == 0 { vec![0] } else { vec![1] };
                        for offset in 0..=selected.len() {
                            let route = format!(
                                "/api/v1/presentation/albums?discography=true&artist={}&separate_editions={separate}&offset={offset}&contribution_offset=1&limit=1",
                                encoded(reference)
                            );
                            let (status, page, _) = http(address, "GET", &route, Some(token), "");
                            assert_eq!(status, 200, "sqlite={sqlite}, {owner}: {page}");
                            let references = page["items"].as_array().unwrap().iter()
                                .map(|row| row["reference"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
                            actual.push((sqlite, owner, artist, separate, offset,
                                page["total"].as_u64().unwrap(), references, page["categories"].clone(),
                                page["contributions"]["total"].as_u64().unwrap(),
                                page["contributions"]["items"].as_array().unwrap().len(), page["principal"].as_bool().unwrap()));
                            expected.push((sqlite, owner, artist, separate, offset, selected.len() as u64,
                                selected.iter().skip(offset).take(1).map(|&id| editions[id].to_token()).collect::<Vec<_>>(),
                                json!({"album":selected.len()}), 0, 0, true));
                        }
                    }
                }
            }
            assert_eq!(std::fs::read(catalog_path).unwrap(), catalog_before);
            assert_eq!(std::fs::read(&personal_path).unwrap(), personal_before);
            assert!(!aede_core::sources::sources_path(&state.data_dir).exists());
        }
        server.abort();
        assert_eq!(actual, expected);
    });
}

#[tokio::test]
async fn indexed_discography_applies_types_before_pagination() {
    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let files = (0..56)
        .map(|i| {
            let title = format!("Publication {i:02}");
            let (principal, kind) = match i {
                0..=50 => ("Field Notes", "album"),
                51..=52 => ("Field Notes", "ep"),
                53 => ("Field Notes", "single"),
                54 => ("Guest Host", "live"),
                _ => ("Field Notes", "compilation"),
            };
            let mut tags = RawTags::default();
            tags.insert("title", "Track");
            tags.insert("album", &title);
            tags.insert("artist", "Field Notes");
            tags.insert("albumartist", principal);
            tags.insert("releasetype", kind);
            tags.insert("date", (1960 + i).to_string());
            if matches!(i, 49 | 50) {
                tags.insert("musicbrainz_releasegroupid", "part-of-the-same-album");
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
    let catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    let artist = catalog
        .artists
        .iter()
        .find(|row| row.name == "Field Notes")
        .unwrap();
    let token = reference_of(&catalog, EntityKind::Artist, artist.id).unwrap();
    let sqlite = |path: &Path| crate::runtime::storage_stamp(path);
    store::save_catalog_only(&catalog, &path).unwrap();
    let mut known = sqlite(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    let (address, server) = start_server(state.clone()).await;
    tokio::task::spawn_blocking(move || {
        let account = login(address, "alice");
        let read = |query: &str| {
            http(
                address,
                "GET",
                &format!(
                    "/api/v1/presentation/albums?artist={}&discography=true&{query}",
                    encoded(&token)
                ),
                Some(&account),
                "",
            )
        };
        let (status, first, _) = read("limit=50");
        assert_eq!(status, 200, "{first}");
        assert_eq!(first["total"], 53);
        assert_eq!(first["categories"], json!({"album":50,"ep":2,"single":1}));
        let first_rows = first["items"].as_array().unwrap();
        assert_eq!(first_rows.len(), 50);
        assert!(
            first_rows
                .iter()
                .all(|item| item["release_category"] == "album")
        );
        assert_eq!(first["contributions"]["total"], 2);
        let (status, separate, _) = read("separate_editions=true&limit=1&offset=50");
        assert_eq!(status, 200, "{separate}");
        assert_eq!(separate["total"], 54);
        assert_eq!(separate["categories"]["album"], 51);
        assert_eq!(separate["items"][0]["title"], "Publication 50");
        let (status, ep, _) = read("release_category=ep&limit=1&offset=1&contribution_offset=1");
        assert_eq!(status, 200, "{ep}");
        assert_eq!(ep["total"], 2);
        assert_eq!(ep["categories"], first["categories"]);
        assert_eq!(ep["items"][0]["title"], "Publication 52");
        assert_eq!(ep["contributions"]["items"][0]["title"], "Publication 55");
        assert_eq!(ep["catalog_revision"], first["catalog_revision"]);
        assert_eq!(read("release_category=compilation").0, 400);
        assert_eq!(read("release_category=unknown-type").0, 400);
        assert_eq!(read("release_category=ep&sort=name").0, 400);
    })
    .await
    .unwrap();
    assert!(state.catalog.read().await.is_none());
    server.abort();
}
