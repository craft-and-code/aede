use super::*;
use crate::accounts_test_support::Fixture;

#[tokio::test]
async fn reports_the_same_local_artist_artwork_in_legacy_and_sqlite_catalogues() {
    let Fixture(ref state) = Fixture::new();
    let artist = state.data_dir.join("ACDC");
    let album = artist.join("Back in Black");
    let other_artist = state.data_dir.join("Other Artist");
    let other_album = other_artist.join("Other Album");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir_all(&other_album).unwrap();
    let logo = coverart::image_name(Kind::Logo, "png", 0, 1);
    std::fs::write(artist.join(logo), b"artwork presence fixture").unwrap();
    for kind in [Kind::Background, Kind::Banner, Kind::Artist] {
        let image = coverart::image_name(kind, "jpg", 0, 1);
        std::fs::write(other_artist.join(image), b"artwork presence fixture").unwrap();
    }
    let path = store::catalog_path(&state.data_dir);
    {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.releases[0].folder = album.to_string_lossy().into_owned();
        use aede_core::model::{Artist, Release};
        catalog.artists.extend([
            Artist {
                id: 1,
                name: "Guest".into(),
                key: "guest".into(),
                ..Default::default()
            },
            Artist {
                id: 2,
                name: "Other Artist".into(),
                key: "other artist".into(),
                ..Default::default()
            },
        ]);
        catalog.releases.push(Release {
            id: 1,
            album_artist_id: Some(2),
            title: "Other Album".into(),
            folder: other_album.to_string_lossy().into_owned(),
            ..Default::default()
        });
        store::save_catalog_only(catalog, &path).unwrap();
    }
    let page = |kind, offset: usize| async move {
        read(
            State(state.clone()),
            Ok(Query(Parameters {
                kind,
                offset: Some(offset.to_string()),
                limit: Some("1".into()),
            })),
        )
        .await
        .unwrap()
        .0
    };
    let legacy = page(Family::Portrait, 0).await;
    assert_eq!(legacy["artist_count"], 2);
    assert_eq!(
        legacy["missing"],
        json!({"logo": 1, "banner": 1, "background": 1, "portrait": 1})
    );
    assert_eq!(
        legacy["items"],
        json!([{"name":"AC/DC", "reference":"artist:ac/dc", "missing":["background","banner","portrait"], "logo_searchable":false, "musicbrainz_id":null}])
    );
    assert_eq!(page(Family::Portrait, 1).await["items"], json!([]));
    for kind in [Family::Background, Family::Banner] {
        assert_eq!(page(kind, 0).await["items"], legacy["items"]);
    }
    assert_eq!(
        page(Family::Logo, 0).await["items"],
        json!([{"name":"Other Artist", "reference":"artist:other artist", "missing":["logo"], "logo_searchable":false, "musicbrainz_id":null}])
    );

    let all = page(Family::All, 0).await;
    assert_eq!(all["kind"], "all");
    assert_eq!(all["missing_artists"], 2);
    assert_eq!(all["items"], legacy["items"]);
    let second = page(Family::All, 1).await;
    assert_eq!(second["items"][0]["reference"], "artist:other artist");
    assert_eq!(page(Family::All, 2).await["items"], json!([]));

    let mut stamp = runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    runtime::refresh_catalog(&path, state, &mut stamp, &mut None).await;
    assert!(state.catalog.read().await.is_none());
    assert_eq!(page(Family::Portrait, 0).await, legacy);
    assert_eq!(page(Family::All, 0).await, all);
    assert_eq!(page(Family::All, 1).await, second);
}
