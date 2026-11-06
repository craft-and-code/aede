use super::*;
use crate::accounts_test_support::Fixture;
use aede_core::model::Release;

#[test]
fn artist_images_follow_only_admitted_directories_and_keep_other_artists_out() {
    let fixture = Fixture::new();
    let root = fixture.0.data_dir.join("music");
    let parent = root.join("Artist");
    let album = parent.join("Album");
    let scans = album.join("Scans");
    let excluded = scans.join("Excluded");
    let other = parent.join("Other artist");
    let nested_other = album.join("Nested other artist");
    for path in [&excluded, &other, &nested_other] {
        std::fs::create_dir_all(path).unwrap();
    }
    for name in ["spectrograms", "Spectrogrammes", "SPECTRE", "Spectra"] {
        let generated = scans.join(name).join("large");
        std::fs::create_dir_all(&generated).unwrap();
        std::fs::write(generated.join("spectrum.png"), [1]).unwrap();
    }
    for path in [
        parent.join("banner.png"),
        album.join("cover.jpg"),
        scans.join("disc.webp"),
        excluded.join("private.png"),
        other.join("unrelated.png"),
        nested_other.join("unrelated.png"),
        scans.join("booklet.pdf"),
    ] {
        std::fs::write(path, [1]).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, scans.join("escape")).unwrap();
    let mut catalog = Catalog {
        roots: vec![root.to_string_lossy().into_owned()],
        releases: vec![Release {
            album_artist_id: Some(0),
            folder: album.to_string_lossy().into_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope =
        folders::Scope::new(&catalog.roots, &[excluded.to_string_lossy().into_owned()]).unwrap();
    assert_eq!(
        starting_folders(&catalog, 0, &scope),
        BTreeSet::from([parent])
    );
    catalog.releases.push(Release {
        album_artist_id: Some(1),
        folder: other.to_string_lossy().into_owned(),
        ..Default::default()
    });
    catalog.releases.push(Release {
        album_artist_id: Some(1),
        folder: nested_other.to_string_lossy().into_owned(),
        ..Default::default()
    });
    let paths = starting_folders(&catalog, 0, &scope);
    let foreign = other_album_paths(&catalog, 0, &paths);
    let (images, partial) = collect(&scope, paths, &foreign);
    assert!(!partial);
    assert_eq!(
        images
            .iter()
            .map(|row| row.location.name.as_str())
            .collect::<Vec<_>>(),
        ["cover.jpg", "disc.webp"]
    );
    assert!(
        images
            .iter()
            .all(|row| scope.resolve(&row.location.id).is_ok())
    );
}

#[test]
fn an_album_named_spectre_keeps_its_own_cover() {
    let fixture = Fixture::new();
    let root = fixture.0.data_dir.join("music");
    let album = root.join("Artist").join("Spectre");
    let generated = album.join(aede_core::spectrum::FOLDER);
    std::fs::create_dir_all(&generated).unwrap();
    std::fs::write(album.join("cover.jpg"), [1]).unwrap();
    std::fs::write(generated.join("spectrum.png"), [1]).unwrap();
    let catalog = Catalog {
        roots: vec![root.to_string_lossy().into_owned()],
        releases: vec![Release {
            album_artist_id: Some(0),
            folder: album.to_string_lossy().into_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope = folders::Scope::new(&catalog.roots, &[]).unwrap();
    let paths = starting_folders(&catalog, 0, &scope);
    assert_eq!(paths, BTreeSet::from([album]));
    let (images, partial) = collect(&scope, paths, &BTreeSet::new());
    assert!(!partial);
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].location.name, "cover.jpg");
}

#[cfg(unix)]
#[test]
fn watched_root_alias_falls_back_to_the_actual_album_folder() {
    let fixture = Fixture::new();
    let enclosing = fixture.0.data_dir.canonicalize().unwrap();
    let music = enclosing.join("music");
    let album = music.join("Album");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::write(album.join("cover.jpg"), [1]).unwrap();
    std::fs::write(music.join("unrelated.jpg"), [1]).unwrap();
    let alias = fixture.0.data_dir.join("watched");
    std::os::unix::fs::symlink(&music, &alias).unwrap();
    let mut catalog = Catalog {
        roots: vec![alias.to_string_lossy().into_owned()],
        releases: vec![Release {
            album_artist_id: Some(0),
            folder: album.to_string_lossy().into_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope = folders::Scope::new(&catalog.roots, &[]).unwrap();
    let paths = starting_folders(&catalog, 0, &scope);
    assert_eq!(paths, BTreeSet::from([album]));
    let (images, partial) = collect(&scope, paths, &BTreeSet::new());
    assert!(!partial);
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].location.name, "cover.jpg");
    let row = serde_json::to_value(&images[0]).unwrap();
    let root_id = row["rootId"].as_str().unwrap();
    let id = row["id"].as_str().unwrap();
    let parent_id = row["parentId"].as_str().unwrap();
    assert!(id.starts_with(&format!("{parent_id}2f")));
    assert!(parent_id.starts_with(&format!("{root_id}.")));
    assert_eq!(row["kind"], "image");

    catalog
        .roots
        .insert(0, enclosing.to_string_lossy().into_owned());
    let nested_scope = folders::Scope::new(&catalog.roots, &[]).unwrap();
    let nested_paths = starting_folders(&catalog, 0, &nested_scope);
    let (nested, partial) = collect(&nested_scope, nested_paths, &BTreeSet::new());
    assert!(!partial);
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].location.name, "cover.jpg");
}
