use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server};
use aede_core::{model::ScannedFile, store_lock::StoreLock, tags::RawTags};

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
