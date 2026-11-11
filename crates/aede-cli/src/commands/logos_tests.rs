//! What the logos pass decides, proved without a network.
//!
//! Declared in `logos.rs` with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//!
//! Mirrors `portraits_tests.rs` in shape, narrowed to one source: there is no
//! eligibility question to prove about a second source that does not exist
//! here, but there is a question `portraits_tests.rs` never had to ask —
//! whether writing a logo can clobber a portrait already on record for the
//! same artist, since both are answered by the same Fanart.tv lookup. See
//! `store_writing_a_logo_never_erases_a_portrait_already_on_record` below.

use super::*;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::sources::{ArtistFacts, Confidence, Sources};
use aede_core::store;
use aede_core::tags::RawTags;

#[test]
fn fanart_album_covers_reuse_existing_scanner_recognized_artwork_before_download() {
    struct Images(usize);
    impl Ask for Images {
        fn get_json(&mut self, _: &str) -> Result<aede_core::json::Json, Refusal> {
            panic!("the shared Fanart response is already available")
        }
        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            self.0 += 1;
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let dir = sandbox("existing_album_cover");
    let album = dir.join("album");
    std::fs::create_dir_all(&album).unwrap();
    let original = include_bytes!("../../../aede-core/tests/fixtures/images/baseline.jpg");
    let target = Target {
        entity: entity(),
        name: "Artist".into(),
        mbid: "mbid-1".into(),
        destination: dir.clone(),
        albums: vec![AlbumTarget {
            entity: entity(),
            release_group: "group-1".into(),
            destination: album.clone(),
        }],
    };
    let response = aede_core::json::parse(r#"{"albums":[{"release_group_id":"group-1","albumcover":[{"url":"https://example.org/front.png","likes":"1"}],"cdart":[] }]}"#).unwrap();
    let options = FanartOptions {
        album_cover: true,
        ..Default::default()
    };
    for name in ["Folder.JPG", "front.jpeg", "album-art.png"] {
        let path = album.join(name);
        std::fs::write(&path, original).unwrap();
        let mut transport = Images(0);
        let mut report = ExtraReport::default();
        fetch_album_artwork(
            &mut transport,
            &[],
            &target,
            &response,
            options,
            &mut report,
        )
        .unwrap();
        assert_eq!(transport.0, 0, "{name}: no redundant binary download");
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!coverart::extras_in(&album).exists());
        std::fs::remove_file(path).unwrap();
    }
    let mut transport = Images(0);
    let mut report = ExtraReport::default();
    fetch_album_artwork(
        &mut transport,
        &[],
        &target,
        &response,
        options,
        &mut report,
    )
    .unwrap();
    assert_eq!(transport.0, 1, "a missing cover still downloads");
    assert_eq!(report.written, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fanart_image_families_use_the_same_validation_and_preserve_existing_files() {
    let dir = sandbox("validated_fanart_images");
    let target = Target {
        entity: entity(),
        name: "Miles Davis".into(),
        mbid: "mbid-1".into(),
        destination: dir.join("artist"),
        albums: Vec::new(),
    };
    let png = include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png");
    for kind in [Kind::Logo, Kind::Banner, Kind::Background] {
        assert!(matches!(
            write(&target, kind, &png[..png.len() - 12]),
            Err(Refusal::Failed(_))
        ));
        assert!(write(&target, kind, png).expect("valid Fanart image"));
        assert!(!write(&target, kind, png).expect("already present"));
        assert!(write(&target, kind, &png[..png.len() - 12]).is_err());
        let path = target
            .destination
            .join(coverart::image_name(kind, "png", 0, 1));
        assert_eq!(std::fs::read(path).expect("preserved"), png);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The test that owns this folder, for a name no other test can produce —
/// see `covers_tests.rs` for why both halves of the name are needed.
fn owner() -> String {
    std::thread::current()
        .name()
        .map(|name| name.replace("::", "_"))
        .unwrap_or_else(|| "main".to_string())
}

fn sandbox(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aede_logos_{}_{name}", owner()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a data folder");
    dir
}

/// A one-artist, one-album library, with the album under `dir/music`.
fn one_album(dir: &std::path::Path) -> Catalog {
    let folder = dir.join("music/Miles Davis/Kind of Blue");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    tags.insert("musicbrainz_releasegroupid", "release-group-1");
    build(
        vec![ScannedFile {
            path: folder.join("01.flac").to_string_lossy().to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    )
}

/// The same artist, with two albums that do not share a folder: one under
/// the watched root directly, one nested one level deeper than the other —
/// nothing a shared parent can be found for.
fn scattered_albums(dir: &std::path::Path) -> Catalog {
    let mut files = Vec::new();
    for (album, rel) in [
        ("Kind of Blue", "music/Kind of Blue"),
        ("Bitches Brew", "music/1970s/Bitches Brew"),
    ] {
        let folder = dir.join(rel);
        let mut tags = RawTags::default();
        tags.insert("artist", "Miles Davis");
        tags.insert("albumartist", "Miles Davis");
        tags.insert("album", album);
        tags.insert("title", "A track");
        files.push(ScannedFile {
            path: folder.join("01.flac").to_string_lossy().to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        });
    }
    build(
        files,
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    )
}

/// A layer holding one MusicBrainz artist record for "miles davis".
fn held() -> Sources {
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: "miles davis".to_string(),
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts::default()),
    });
    sources
}

fn entity() -> EntityRef {
    EntityRef {
        kind: aede_core::model::EntityKind::Artist,
        key: "miles davis".to_string(),
    }
}

fn logo_options() -> FanartOptions {
    FanartOptions {
        logo: true,
        label_logo: true,
        ..Default::default()
    }
}

fn banner_options() -> FanartOptions {
    FanartOptions {
        banner: true,
        ..logo_options()
    }
}

fn all_options() -> FanartOptions {
    FanartOptions {
        all: true,
        logo: true,
        label_logo: true,
        portrait: true,
        background: true,
        banner: true,
        album_cover: true,
        cdart: true,
    }
}

#[test]
fn a_single_shared_folder_is_the_destination() {
    let dir = sandbox("shared_folder");
    let catalog = one_album(&dir);
    let list = targets(
        &catalog,
        &held(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        logo_options(),
    );
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].destination,
        dir.join("music/Miles Davis"),
        "beside the music, in the folder every one of the artist's albums shares"
    );
}

#[test]
fn albums_that_share_no_folder_fall_back_to_assets() {
    let dir = sandbox("scattered");
    let catalog = scattered_albums(&dir);
    let list = targets(
        &catalog,
        &held(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        logo_options(),
    );
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].destination,
        store::assets_dir(&dir).join("artists").join("mbid-1"),
        "no shared parent to write beside, so the per-artist assets/ folder, \
         named by the identifier that can never collide"
    );
}

#[test]
fn a_watched_root_is_never_treated_as_an_artist_folder() {
    // An artist with exactly one album sitting directly under the watched
    // root has a "shared folder" that is the root itself — not a place to
    // drop a logo for one artist among everyone else's.
    let dir = sandbox("root_is_shared");
    let folder = dir.join("music/Kind of Blue");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    let root_only = build(
        vec![ScannedFile {
            path: folder.join("01.flac").to_string_lossy().to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    );
    let list = targets(
        &root_only,
        &held(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        logo_options(),
    );
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].destination,
        store::assets_dir(&dir).join("artists").join("mbid-1"),
        "the root is not this artist's folder, so it falls back to assets/"
    );
}

#[test]
fn an_artist_with_a_stored_logo_is_not_a_target_again() {
    let dir = sandbox("has_logo");
    let catalog = one_album(&dir);
    let mut layer = held();
    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            logo: Some(Picture {
                url: "https://assets.fanart.tv/fanart/music/miles-davis/logo.png".to_string(),
            }),
            ..Default::default()
        }),
    });
    let target = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        true,
        logo_options(),
    )
    .remove(0);
    write(
        &target,
        Kind::Logo,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    let list = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        logo_options(),
    );
    assert!(list.is_empty(), "a logo is already on record");

    let again = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        true,
        logo_options(),
    );
    assert_eq!(again.len(), 1, "--full asks again even with a logo on file");
}

#[test]
fn the_full_fanart_pass_revisits_an_old_logo_then_records_artist_and_album() {
    let dir = sandbox("fanart_completion");
    let catalog = one_album(&dir);
    let mut layer = held();
    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            logo: Some(Picture {
                url: "https://x/logo.png".to_string(),
            }),
            ..Default::default()
        }),
    });

    let list = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        all_options(),
    );
    assert_eq!(list.len(), 1, "an old logo did not fetch the newer kinds");
    assert_eq!(list[0].albums.len(), 1);
    assert_eq!(list[0].albums[0].release_group, "release-group-1");

    write(
        &list[0],
        Kind::Logo,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    store_artwork(&mut layer, &list[0], all_options());
    assert!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            all_options(),
        )
        .is_empty(),
        "a completed full-artwork lookup should not be repeated"
    );
}

#[test]
fn completing_one_fanart_family_does_not_complete_the_others() {
    let dir = sandbox("fanart_family_completion");
    let catalog = one_album(&dir);
    let mut layer = held();
    let background_only = FanartOptions {
        all: true,
        background: true,
        ..Default::default()
    };

    let list = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        background_only,
    );
    assert_eq!(list.len(), 1);
    store_artwork(&mut layer, &list[0], background_only);
    assert!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            background_only,
        )
        .is_empty(),
        "the selected family is complete"
    );

    let portrait_only = FanartOptions {
        all: true,
        portrait: true,
        ..Default::default()
    };
    assert_eq!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            portrait_only,
        )
        .len(),
        1,
        "an excluded family remains available for a later run"
    );
}

#[test]
fn an_artist_with_a_logo_but_no_banner_is_still_a_target_when_banners_are_asked_for() {
    // The logo alone satisfies an ordinary run — proved just above — but
    // `--banners` asks a second question about the very same folder, and a
    let dir = sandbox("has_logo_no_banner");
    let catalog = one_album(&dir);
    let mut layer = held();
    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            logo: Some(Picture {
                url: "https://assets.fanart.tv/fanart/music/miles-davis/logo.png".to_string(),
            }),
            ..Default::default()
        }),
    });

    let target = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        true,
        logo_options(),
    )
    .remove(0);
    write(
        &target,
        Kind::Logo,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    let without_banners = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        logo_options(),
    );
    assert!(
        without_banners.is_empty(),
        "no --banners was asked for, so the logo alone is enough"
    );

    let with_banners = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        banner_options(),
    );
    assert_eq!(
        with_banners.len(),
        1,
        "the logo is on record, but no banner is on disk yet"
    );
}

#[test]
fn a_banner_already_on_disk_is_not_asked_about_again() {
    let dir = sandbox("has_banner_on_disk");
    let catalog = one_album(&dir);
    let mut layer = held();
    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            logo: Some(Picture {
                url: "https://assets.fanart.tv/fanart/music/miles-davis/logo.png".to_string(),
            }),
            ..Default::default()
        }),
    });
    let target = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        true,
        logo_options(),
    )
    .remove(0);
    write(
        &target,
        Kind::Logo,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    // A banner tracked by disk presence alone — see the module doc — so
    // putting the file there, with no source record at all, is what a
    // finished previous run looks like.
    let destination = dir.join("music/Miles Davis");
    std::fs::create_dir_all(&destination).expect("a folder");
    std::fs::write(destination.join("banner.jpg"), [0xFF, 0xD8, 0xFF, 0xE0]).expect("written");

    let list = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        banner_options(),
    );
    assert!(
        list.is_empty(),
        "the logo is on record and the banner is on disk: nothing left to ask"
    );
}

#[test]
fn store_records_a_written_logo_under_its_own_source_name() {
    let dir = sandbox("store_written");
    let mut layer = Sources::default();
    let target = Target {
        entity: entity(),
        name: "Miles Davis".to_string(),
        mbid: "mbid-1".to_string(),
        destination: dir.join("Miles Davis"),
        albums: Vec::new(),
    };
    store(
        &mut layer,
        &target,
        &Outcome::Written {
            url: "https://assets.fanart.tv/fanart/music/miles-davis/logo.png".to_string(),
            new: true,
        },
    );
    let record = layer
        .get(&entity(), fanarttv::LOGO_SOURCE)
        .expect("a record");
    let Facts::Artist(artist) = &record.facts else {
        panic!("an artist record")
    };
    assert_eq!(
        artist.logo.as_ref().map(|p| p.url.as_str()),
        Some("https://assets.fanart.tv/fanart/music/miles-davis/logo.png")
    );
}

#[test]
fn store_records_nothing_found_too() {
    let mut layer = Sources::default();
    let target = Target {
        entity: entity(),
        name: "Miles Davis".to_string(),
        mbid: "mbid-1".to_string(),
        destination: std::env::temp_dir().join("wherever"),
        albums: Vec::new(),
    };
    store(&mut layer, &target, &Outcome::Nothing);
    let record = layer
        .get(&entity(), fanarttv::LOGO_SOURCE)
        .expect("a record");
    let Facts::Artist(artist) = &record.facts else {
        panic!("an artist record")
    };
    assert!(artist.logo.is_none(), "asked, and there was nothing");
}

#[test]
fn store_writing_a_logo_never_erases_a_portrait_already_on_record() {
    // `--portraits` and `--logos` both end up asking Fanart.tv about the same
    // artist, and both used to be tempted to file the answer under the same
    // source name. `Sources::set` replaces a record whole — so if they ever
    // shared one, whichever pass ran second would silently wipe out what the
    // other had found. `fanarttv::LOGO_SOURCE` exists so that cannot happen;
    // this proves it.
    let mut layer = Sources::default();
    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::SOURCE.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            portrait: Some(Picture {
                url: "https://assets.fanart.tv/fanart/music/miles-davis/thumb.jpg".to_string(),
            }),
            ..Default::default()
        }),
    });

    let target = Target {
        entity: entity(),
        name: "Miles Davis".to_string(),
        mbid: "mbid-1".to_string(),
        destination: std::env::temp_dir().join("wherever"),
        albums: Vec::new(),
    };
    store(
        &mut layer,
        &target,
        &Outcome::Written {
            url: "https://assets.fanart.tv/fanart/music/miles-davis/logo.png".to_string(),
            new: true,
        },
    );

    let portrait_record = layer.get(&entity(), fanarttv::SOURCE).expect("still there");
    let Facts::Artist(portrait_artist) = &portrait_record.facts else {
        panic!("an artist record")
    };
    assert_eq!(
        portrait_artist.portrait.as_ref().map(|p| p.url.as_str()),
        Some("https://assets.fanart.tv/fanart/music/miles-davis/thumb.jpg"),
        "the portrait fetched earlier must survive a later --logos run"
    );

    let logo_record = layer
        .get(&entity(), fanarttv::LOGO_SOURCE)
        .expect("a record");
    let Facts::Artist(logo_artist) = &logo_record.facts else {
        panic!("an artist record")
    };
    assert_eq!(
        logo_artist.logo.as_ref().map(|p| p.url.as_str()),
        Some("https://assets.fanart.tv/fanart/music/miles-davis/logo.png")
    );
}

#[test]
fn has_logo_reads_the_dedicated_source() {
    let mut layer = Sources::default();
    assert!(!crate::commands::fetch::has_source_answer(
        &layer,
        &entity(),
        fanarttv::LOGO_SOURCE,
        "mbid-1"
    ));

    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some("mbid-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            logo: Some(Picture {
                url: "https://fanart.tv/x.png".to_string(),
            }),
            ..Default::default()
        }),
    });
    assert!(crate::commands::fetch::has_source_answer(
        &layer,
        &entity(),
        fanarttv::LOGO_SOURCE,
        "mbid-1"
    ));
}

#[test]
fn an_artist_already_asked_with_no_logo_is_not_asked_forever() {
    let dir = sandbox("empty_answer_is_final");
    let catalog = one_album(&dir);
    let mut layer = held();
    store(
        &mut layer,
        &Target {
            entity: entity(),
            name: "Miles Davis".to_string(),
            mbid: "mbid-1".to_string(),
            destination: dir.join("Miles Davis"),
            albums: Vec::new(),
        },
        &Outcome::Nothing,
    );
    assert!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            logo_options(),
        )
        .is_empty()
    );
}

#[test]
fn an_identified_label_becomes_a_fanart_label_target() {
    let dir = sandbox("label_target");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    tags.insert("label", "Columbia");
    let catalog = build(
        vec![ScannedFile {
            path: dir
                .join("music/Miles Davis/Kind of Blue/01.flac")
                .to_string_lossy()
                .to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    );
    let entity = EntityRef::of(
        &catalog,
        aede_core::model::EntityKind::Label,
        catalog.labels[0].id,
    )
    .expect("the label is in the catalog");
    let mut layer = Sources::default();
    layer.set(SourceRecord {
        key: entity.key,
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("label-mbid".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts::default()),
    });
    let targets = label_targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
    );
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].mbid, "label-mbid");
    assert_eq!(
        targets[0].destination,
        store::assets_dir(&dir).join("labels/label-mbid")
    );
    for unsafe_id in [
        "../outside",
        r"..\outside",
        ".",
        "..",
        "",
        "nul\0identifier",
    ] {
        layer.records[0].source_id = Some(unsafe_id.into());
        assert!(
            label_targets(
                &catalog,
                &layer,
                &[],
                &crate::commands::fetch::EVERYTHING,
                &dir,
                false,
            )
            .is_empty(),
            "a label identifier is never a cache path: {unsafe_id:?}"
        );
    }
}

#[test]
fn an_approximate_label_match_never_becomes_a_fanart_target() {
    let dir = sandbox("label_suggestion");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    tags.insert("label", "Columbia");
    let catalog = build(
        vec![ScannedFile {
            path: dir.join("music/01.flac").to_string_lossy().to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    );
    let entity = EntityRef::of(
        &catalog,
        aede_core::model::EntityKind::Label,
        catalog.labels[0].id,
    )
    .expect("label");
    let mut layer = Sources::default();
    layer.set(SourceRecord {
        key: entity.key,
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("candidate-only".to_string()),
        fetched_at: 1,
        confidence: Confidence::matched(99),
        facts: Facts::Label(LabelFacts::default()),
    });

    assert!(
        label_targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
        )
        .is_empty()
    );
}

#[test]
fn existing_label_logos_are_reused_before_image_transfer() {
    struct Metadata {
        metadata_requests: usize,
        image_requests: usize,
    }
    impl Ask for Metadata {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            assert_eq!(url, fanarttv::label_lookup_url("label-mbid", "fixture-key"));
            self.metadata_requests += 1;
            Ok(aede_core::json::parse(
                r#"{"id":"label-mbid","musiclabel":[{"url":"https://images.example/logo.png"}]}"#,
            )
            .expect("canned Fanart label response"))
        }

        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            assert_eq!(url, "https://images.example/logo.png");
            self.image_requests += 1;
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }

    for existing in [Some("jpg"), Some("png"), None] {
        let dir = sandbox(&format!("reuse_label_{}", existing.unwrap_or("absent")));
        let mut catalog = one_album(&dir);
        catalog.labels.push(aede_core::model::Label {
            id: 0,
            name: "Columbia".into(),
            key: "columbia".into(),
            mbid: Some("label-mbid".into()),
        });
        let label = EntityRef::of(&catalog, EntityKind::Label, 0).expect("label");
        let destination = coverart::asset_destination(&dir, EntityKind::Label, "label-mbid")
            .expect("safe target");
        let previous = existing.map(|ext| {
            std::fs::create_dir_all(&destination).expect("existing assets folder");
            let path = destination.join(format!("logo.{ext}"));
            let bytes = if ext == "jpg" {
                &include_bytes!("../../../aede-core/tests/fixtures/images/baseline.jpg")[..]
            } else {
                &include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png")[..]
            };
            std::fs::write(&path, bytes).expect("existing valid image");
            (path, bytes.to_vec())
        });
        let mut layer = Sources::default();
        let path = sources::sources_path(&dir);
        let mut transport = Metadata {
            metadata_requests: 0,
            image_requests: 0,
        };
        let mut asked = crate::commands::fetch::Asked {
            names: &[],
            scope: &crate::commands::fetch::EVERYTHING,
            again: false,
            dry_run: false,
            size: crate::commands::covers::DEFAULT_SIZE,
            size_requested: false,
            images: false,
            fanart: FanartOptions {
                label_logo: true,
                ..Default::default()
            },
            langs: vec!["en".into()],
            key: None,
            portrait_key: None,
        };

        for refresh in [false, false, true] {
            asked.again = refresh;
            run(
                &catalog,
                &mut transport,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fixture-key"),
                &asked,
            )
            .expect("label artwork pass");
            assert_eq!(transport.metadata_requests, if refresh { 2 } else { 1 });
            assert_eq!(
                transport.image_requests,
                usize::from(existing.is_none()),
                "an existing label image needs no transfer, including a forced refresh"
            );
            if let Some((path, bytes)) = &previous {
                assert_eq!(std::fs::read(path).expect("retained image"), *bytes);
            } else {
                assert_eq!(
                    std::fs::read(destination.join("logo.png")).expect("downloaded image"),
                    include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png")
                );
            }
            layer = sources::load_all(&path)
                .expect("read saved receipt")
                .expect("receipt");
            assert!(matches!(
                layer.get(&label, fanarttv::LABEL_LOGO_SOURCE),
                Some(SourceRecord {
                    facts: Facts::Label(LabelFacts { logo: Some(_), .. }),
                    ..
                })
            ));
        }
        std::fs::remove_dir_all(dir).expect("remove isolated assets");
    }
}

#[test]
fn an_explicit_local_label_id_is_enough_for_a_fanart_target() {
    let dir = sandbox("label_local_id");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    tags.insert("label", "Columbia");
    tags.insert("musicbrainz_labelid", "local-label-id");
    let catalog = build(
        vec![ScannedFile {
            path: dir.join("music/01.flac").to_string_lossy().to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    );

    let targets = label_targets(
        &catalog,
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
    );
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].mbid, "local-label-id");
}

#[test]
fn no_key_means_nothing_is_ever_waiting() {
    let dir = sandbox("waiting_no_key");
    let catalog = one_album(&dir);
    assert_eq!(
        waiting(&catalog, &held(), &dir, None),
        0,
        "fanart.tv is the only source, so no key means nothing this pass can ask"
    );
}

#[test]
fn changed_artwork_identity_reopens_fanart_families_without_repeating_current_answers() {
    struct EmptyAnswer {
        label: bool,
        requested: usize,
    }
    impl Ask for EmptyAnswer {
        fn get_json(&mut self, _url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.requested += 1;
            Ok(aede_core::json::parse(if self.label {
                r#"{"id":"33333333-3333-4333-8333-333333333333","musiclabel":[]}"#
            } else {
                r#"{"mbid_id":"11111111-1111-4111-8111-111111111111","albums":[{"release_group_id":"22222222-2222-4222-8222-222222222222","albumcover":[],"cdart":[]}]}"#
            }).unwrap())
        }
        fn get_bytes(&mut self, _url: &str) -> Result<Vec<u8>, Refusal> {
            panic!("an empty image answer has nothing to download")
        }
    }
    for (case, source, kind) in [
        (0, fanarttv::LOGO_SOURCE, EntityKind::Artist),
        (1, fanarttv::PORTRAIT_ARTWORK_SOURCE, EntityKind::Artist),
        (2, fanarttv::BACKGROUND_SOURCE, EntityKind::Artist),
        (3, fanarttv::BANNER_SOURCE, EntityKind::Artist),
        (4, fanarttv::ARTWORK_SOURCE, EntityKind::Artist),
        (5, fanarttv::ALBUM_COVER_SOURCE, EntityKind::Release),
        (6, fanarttv::CDART_SOURCE, EntityKind::Release),
        (7, fanarttv::ARTWORK_SOURCE, EntityKind::Release),
        (8, fanarttv::LABEL_LOGO_SOURCE, EntityKind::Label),
    ] {
        for changed in [false, true] {
            let dir = sandbox(&format!("changed_identity_{case}_{changed}"));
            let mut catalog = one_album(&dir);
            catalog.releases[0].release_group_mbid =
                Some("22222222-2222-4222-8222-222222222222".into());
            catalog.labels.push(aede_core::model::Label {
                id: 0,
                name: "Fixture Records".into(),
                key: "fixture records".into(),
                mbid: Some("33333333-3333-4333-8333-333333333333".into()),
            });
            let entity = EntityRef::of(&catalog, kind, 0).unwrap();
            let identity = match kind {
                EntityKind::Artist => "11111111-1111-4111-8111-111111111111",
                EntityKind::Release => "22222222-2222-4222-8222-222222222222",
                EntityKind::Label => "33333333-3333-4333-8333-333333333333",
                _ => unreachable!(),
            };
            let mut layer = held();
            layer.records[0].source_id = Some("11111111-1111-4111-8111-111111111111".into());
            layer.set(SourceRecord {
                key: entity.key,
                source: source.into(),
                source_id: Some(
                    if changed {
                        "44444444-4444-4444-8444-444444444444"
                    } else {
                        identity
                    }
                    .into(),
                ),
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: match kind {
                    EntityKind::Artist => Facts::Artist(Default::default()),
                    EntityKind::Release => Facts::Release(Default::default()),
                    EntityKind::Label => Facts::Label(Default::default()),
                    _ => unreachable!(),
                },
            });
            let selected = FanartOptions {
                logo: case == 0,
                portrait: case == 1,
                background: matches!(case, 2 | 4),
                banner: case == 3,
                album_cover: case == 5,
                cdart: matches!(case, 6 | 7),
                label_logo: case == 8,
                ..Default::default()
            };
            let asked = crate::commands::fetch::Asked {
                names: &[],
                scope: &crate::commands::fetch::EVERYTHING,
                again: false,
                dry_run: false,
                size: crate::commands::covers::DEFAULT_SIZE,
                size_requested: false,
                images: false,
                fanart: selected,
                langs: vec!["en".into()],
                key: None,
                portrait_key: None,
            };
            let path = sources::sources_path(&dir);
            sources::save(&layer, &path).unwrap();
            let mut transport = EmptyAnswer {
                label: case == 8,
                requested: 0,
            };
            for _ in 0..2 {
                run(
                    &catalog,
                    &mut transport,
                    &[],
                    &mut layer,
                    &path,
                    &dir,
                    Some("fixture-key"),
                    &asked,
                )
                .unwrap();
                assert_eq!(
                    transport.requested,
                    usize::from(changed),
                    "case {case}, changed {changed}"
                );
                layer = sources::load_all(&path).unwrap().unwrap();
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn what_fetch_offers_is_exactly_what_this_pass_would_ask() {
    let dir = sandbox("waiting");
    let catalog = one_album(&dir);
    assert_eq!(waiting(&catalog, &held(), &dir, Some("key")), 1);
}

#[test]
fn malformed_fanart_families_preserve_answers_and_completion_eligibility() {
    struct Metadata {
        doc: aede_core::json::Json,
        requested: usize,
    }
    impl Ask for Metadata {
        fn get_json(&mut self, _url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.requested += 1;
            Ok(self.doc.clone())
        }
        fn get_bytes(&mut self, _url: &str) -> Result<Vec<u8>, Refusal> {
            panic!("unreadable or empty metadata supplies no image address")
        }
    }

    let mut cases = [
        "hdmusiclogo",
        "musiclogo",
        "artistthumb",
        "musicbanner",
        "artist4kbackground",
        "artistbackground",
        "albums",
    ]
    .into_iter()
    .map(|field| (false, format!(r#"{{"mbid_id":"mbid-1","{field}":{{}}}}"#)))
    .collect::<Vec<_>>();
    for field in ["albumcover", "cdart"] {
        cases.push((false, format!(r#"{{"mbid_id":"mbid-1","albums":[{{"release_group_id":"release-group-1","{field}":{{}}}}]}}"#)));
    }
    cases.push((true, r#"{"id":"label-mbid","musiclabel":{}}"#.into()));
    for row in [
        "null",
        r#""not-an-image""#,
        "{}",
        r#"{"url":null}"#,
        r#"{"url":""}"#,
        r#"{"url":7}"#,
    ] {
        for field in [
            "hdmusiclogo",
            "musiclogo",
            "artistthumb",
            "musicbanner",
            "artist4kbackground",
            "artistbackground",
        ] {
            cases.push((
                false,
                format!(r#"{{"mbid_id":"mbid-1","{field}":[{row}]}}"#),
            ));
        }
        for field in ["albumcover", "cdart"] {
            cases.push((false, format!(r#"{{"mbid_id":"mbid-1","albums":[{{"release_group_id":"release-group-1","{field}":[{row}]}}]}}"#)));
        }
        cases.push((
            true,
            format!(r#"{{"id":"label-mbid","musiclabel":[{row}]}}"#),
        ));
    }
    for row in [
        "null",
        "{}",
        r#"{"release_group_id":null}"#,
        r#"{"release_group_id":""}"#,
    ] {
        cases.push((false, format!(r#"{{"mbid_id":"mbid-1","albums":[{row}]}}"#)));
    }

    for (case, (label, invalid)) in cases.into_iter().enumerate() {
        for refresh in [false, true] {
            let dir = sandbox(&format!("malformed_family_{case}_{refresh}"));
            let mut catalog = one_album(&dir);
            let mut layer = held();
            let target_entity = if label {
                catalog.labels.push(aede_core::model::Label {
                    id: 0,
                    name: "Columbia".into(),
                    key: "columbia".into(),
                    mbid: Some("label-mbid".into()),
                });
                EntityRef::of(&catalog, aede_core::model::EntityKind::Label, 0).unwrap()
            } else {
                entity()
            };
            if refresh {
                let picture = Some(Picture {
                    url: "https://retained.example/credited.png".into(),
                });
                layer.set(SourceRecord {
                    key: target_entity.key.clone(),
                    source: if label {
                        fanarttv::LABEL_LOGO_SOURCE
                    } else {
                        fanarttv::LOGO_SOURCE
                    }
                    .into(),
                    source_id: Some(if label { "label-mbid" } else { "mbid-1" }.into()),
                    fetched_at: 7,
                    confidence: Confidence::Identified,
                    facts: if label {
                        Facts::Label(LabelFacts {
                            logo: picture,
                            ..Default::default()
                        })
                    } else {
                        Facts::Artist(ArtistFacts {
                            logo: picture,
                            ..Default::default()
                        })
                    },
                });
            }
            let path = sources::sources_path(&dir);
            sources::save(&layer, &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let before_layer = sources::to_json(&layer);
            let options = if label {
                FanartOptions {
                    label_logo: true,
                    ..Default::default()
                }
            } else {
                FanartOptions {
                    label_logo: false,
                    ..all_options()
                }
            };
            let mut asked = crate::commands::fetch::Asked {
                names: &[],
                scope: &crate::commands::fetch::EVERYTHING,
                again: refresh,
                dry_run: false,
                size: crate::commands::covers::DEFAULT_SIZE,
                size_requested: false,
                images: false,
                fanart: options,
                langs: vec!["en".into()],
                key: None,
                portrait_key: None,
            };
            let mut transport = Metadata {
                doc: aede_core::json::parse(&invalid).unwrap(),
                requested: 0,
            };
            run(
                &catalog,
                &mut transport,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fictitious-key"),
                &asked,
            )
            .unwrap();
            assert_eq!(transport.requested, 1, "{invalid}");
            assert_eq!(sources::to_json(&layer), before_layer, "{invalid}");
            assert_eq!(std::fs::read(&path).unwrap(), before, "{invalid}");
            layer = sources::load_all(&path).unwrap().unwrap();
            run(
                &catalog,
                &mut transport,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fictitious-key"),
                &asked,
            )
            .unwrap();
            assert_eq!(
                transport.requested, 2,
                "an invalid family never completes: {invalid}"
            );

            // Omitted optional families and empty arrays remain valid absences.
            transport.doc = aede_core::json::parse(if label {
                r#"{"id":"label-mbid","musiclabel":[]}"#
            } else {
                r#"{"mbid_id":"mbid-1","albums":[{"release_group_id":"release-group-1","albumcover":[],"cdart":[]}] }"#
            }).unwrap();
            run(
                &catalog,
                &mut transport,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fictitious-key"),
                &asked,
            )
            .unwrap();
            assert_eq!(transport.requested, 3);
            layer = sources::load_all(&path).unwrap().unwrap();
            asked.again = false;
            run(
                &catalog,
                &mut transport,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fictitious-key"),
                &asked,
            )
            .unwrap();
            assert_eq!(transport.requested, 3, "a valid empty answer is completed");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn album_fanart_never_treats_a_retained_edition_as_a_release_group() {
    let dir = sandbox("album_identity_namespace");
    for (name, response, local_group, expected_group) in [
        (
            "normal group answer",
            r#"{"id":"edition-local","release-group":{"id":"source-group"}}"#,
            None,
            Some("source-group"),
        ),
        (
            "edition fallback only",
            r#"{"id":"edition-local"}"#,
            None,
            None,
        ),
        (
            "local group takes precedence",
            r#"{"id":"edition-local"}"#,
            Some("local-group"),
            Some("local-group"),
        ),
    ] {
        let mut catalog = one_album(&dir);
        catalog.releases[0].mbid = Some("edition-local".into());
        catalog.releases[0].release_group_mbid = local_group.map(str::to_owned);
        catalog.releases[0].release_group_id = None;
        catalog.release_groups.clear();
        let candidate =
            aede_core::musicbrainz::release(&aede_core::json::parse(response).unwrap()).unwrap();
        let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        let mut layer = held();
        layer.set(SourceRecord {
            key: entity.key,
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(candidate.mbid),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Release(candidate.facts),
        });
        let before = sources::to_json(&layer);
        let list = targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            all_options(),
        );
        assert_eq!(list.len(), 1, "artist artwork remains available: {name}");
        assert_eq!(
            list[0].albums.len(),
            usize::from(expected_group.is_some()),
            "{name}"
        );
        if let Some(expected) = expected_group {
            assert_eq!(list[0].albums[0].release_group, expected, "{name}");
        }
        assert_eq!(
            sources::to_json(&layer),
            before,
            "planning does not change source evidence"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_deleted_artwork_directory_reopens_a_known_positive_logo_without_forcing_metadata() {
    let dir = sandbox("deleted_artwork");
    let catalog = one_album(&dir);
    let mut layer = held();
    let target = targets(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        &dir,
        false,
        all_options(),
    )
    .remove(0);
    write(
        &target,
        Kind::Logo,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    store(
        &mut layer,
        &target,
        &Outcome::Written {
            url: "https://example.org/logo.png".into(),
            new: true,
        },
    );
    store_artwork(&mut layer, &target, all_options());
    assert!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            all_options()
        )
        .is_empty()
    );
    std::fs::remove_dir_all(&target.destination).unwrap();
    assert_eq!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            &dir,
            false,
            all_options()
        )
        .len(),
        1
    );
    std::fs::remove_dir_all(dir).unwrap();
}
