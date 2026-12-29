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

use super::super::fetch_test_capture as capture;

#[test]
fn m1_failures_audit_partial_fanart_images_remain_counted_when_the_logo_fails() {
    const CHILD: &str = "AEDE_M1_FANART_PARTIAL_COUNT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        for scenario in ["logo_failed", "two_failures", "deferred"] {
            let output = capture::current_test(CHILD, scenario);
            assert!(output.status.success(), "{scenario}: {output:?}");
            let shown = String::from_utf8_lossy(&output.stdout);
            let reports: Vec<_> = shown
                .lines()
                .filter(|line| line.contains(" other images,"))
                .collect();
            let expected = match scenario {
                "logo_failed" => vec![
                    "0 logos, 1 other images, 0 with no logo found, 1 failed",
                    "1 logos, 0 other images, 0 with no logo found, 0 failed",
                ],
                "two_failures" => vec![
                    "0 logos, 1 other images, 0 with no logo found, 2 failed",
                    "1 logos, 1 other images, 0 with no logo found, 0 failed",
                ],
                _ => vec!["1 logos, 1 other images, 0 with no logo found, 0 failed"],
            };
            assert_eq!(reports.len(), expected.len(), "{scenario}: {shown}");
            for (report, expected) in reports.iter().zip(expected) {
                assert!(
                    report.contains(expected),
                    "{scenario}: partial writes/errors must survive the logo result, and saved images must not be recounted on retry: {shown}"
                );
            }
        }
        return;
    }

    struct Partial {
        response: aede_core::json::Json,
        logo_failure: Option<Refusal>,
        background_failure: bool,
        asked: Vec<String>,
    }
    impl Ask for Partial {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.asked.push(url.into());
            Ok(self.response.clone())
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.asked.push(url.into());
            if url.ends_with("logo.png") {
                if let Some(failure) = self.logo_failure.take() {
                    return Err(failure);
                }
            } else if url.ends_with("background.png")
                && std::mem::take(&mut self.background_failure)
            {
                return Err(Refusal::Failed("background transfer failed".into()));
            }
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let scenario = std::env::var(CHILD).unwrap();
    let deferred = scenario == "deferred";
    let both_fail = scenario == "two_failures";
    let dir = sandbox(&format!("partial_fanart_count_{scenario}"));
    let catalog = one_album(&dir);
    let mut layer = held();
    let identity = entity();
    let retained = SourceRecord {
        key: identity.key.clone(),
        source: fanarttv::LOGO_SOURCE.into(),
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            logo: Some(Picture {
                url: "https://images.example/previous.png".into(),
            }),
            ..Default::default()
        }),
    };
    layer.set(retained.clone());
    layer.set_review(sources::SourceReview {
        entity: identity.clone(),
        source: retained.source.clone(),
        source_id: retained.source_id.clone(),
        decision: sources::ReviewDecision::Accepted,
        reviewed_at: 2,
    });
    let reviews = layer.reviews.clone();
    let path = sources::sources_path(&dir);
    sources::save(&layer, &path).unwrap();
    let options = FanartOptions {
        background: both_fail,
        label_logo: false,
        ..banner_options()
    };
    let destination = targets(
        &catalog,
        &layer,
        &[],
        &super::super::fetch::EVERYTHING,
        &dir,
        false,
        options,
    )
    .remove(0)
    .destination;
    let asked = super::super::fetch::Asked {
        names: &[],
        scope: &super::super::fetch::EVERYTHING,
        again: false,
        dry_run: false,
        size: super::super::covers::DEFAULT_SIZE,
        size_requested: false,
        images: false,
        fanart: options,
        langs: vec!["en".into()],
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
    };
    let mut transport = Partial {
        response: aede_core::json::parse(r#"{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","musicbanner":[{"url":"https://images.example/banner.png"}],"artistbackground":[{"url":"https://images.example/background.png"}],"hdmusiclogo":[{"url":"https://images.example/logo.png"}]}"#).unwrap(),
        logo_failure: Some(if deferred { Refusal::Unreachable("temporary logo outage".into()) } else { Refusal::Failed("logo transfer failed".into()) }),
        background_failure: both_fail,
        asked: Vec::new(),
    };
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
    let banner = std::fs::read(destination.join("banner.png")).unwrap();
    assert_eq!(
        banner,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png")
    );
    assert_eq!(layer.reviews, reviews);
    assert!(
        layer.get(&identity, fanarttv::BANNER_SOURCE).is_some(),
        "a completed banner keeps its receipt if another transfer fails"
    );
    if both_fail {
        assert!(layer.get(&identity, fanarttv::BACKGROUND_SOURCE).is_none());
    }
    if !deferred {
        assert!(!destination.join("logo.png").exists());
        assert_eq!(
            layer.get(&identity, fanarttv::LOGO_SOURCE),
            Some(&retained),
            "a failed logo refresh preserves its earlier evidence"
        );
        layer = sources::load_all(&path).unwrap().unwrap();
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
    }
    assert!(destination.join("logo.png").is_file());
    assert_eq!(
        std::fs::read(destination.join("banner.png")).unwrap(),
        banner
    );
    assert_eq!(
        transport
            .asked
            .iter()
            .filter(|url| url.ends_with("banner.png"))
            .count(),
        1,
        "the already published banner is never transferred again"
    );
    assert_eq!(
        transport
            .asked
            .iter()
            .filter(|url| url.ends_with("logo.png"))
            .count(),
        2
    );
    assert_eq!(layer.reviews, reviews);
    let before = transport.asked.clone();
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
    assert_eq!(transport.asked, before, "completed artwork is reused");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ordinary_fanart_runs_only_the_pending_families_in_a_shared_answer() {
    struct Artwork {
        asked: Vec<String>,
    }
    impl Ask for Artwork {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.asked.push(url.into());
            Ok(aede_core::json::parse(r#"{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","artistbackground":[{"url":"https://images.example/background.png"}],"musicbanner":[{"url":"https://images.example/banner.png"}],"albums":[{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","albumcover":[{"url":"https://images.example/cover.png"}],"cdart":[{"url":"https://images.example/disc.png","disc":"2"}]}]}"#).unwrap())
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.asked.push(url.into());
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let dir = sandbox("only_pending_families");
    let mut catalog = one_album(&dir);
    catalog.releases[0].release_group_mbid = None;
    assert!(catalog.releases[0].release_group_id.is_some());
    let artist = entity();
    let album = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut sources = held();
    for (entity, provider, id, facts) in [
        (
            &artist,
            fanarttv::BACKGROUND_SOURCE,
            "a1a1a1a1-1111-4111-8111-111111111111",
            Facts::Artist(Default::default()),
        ),
        (
            &album,
            fanarttv::ALBUM_COVER_SOURCE,
            "f6f6f6f6-6666-4666-8666-666666666666",
            Facts::Release(Default::default()),
        ),
    ] {
        sources.set(SourceRecord {
            key: entity.key.clone(),
            source: provider.into(),
            source_id: Some(id.into()),
            facts,
            fetched_at: 4,
            confidence: Confidence::Identified,
        });
    }
    let before = sources.clone();
    let path = aede_core::sources::sources_path(&dir);
    aede_core::sources::save(&sources, &path).unwrap();
    let asked = super::super::fetch::Asked {
        names: &[],
        scope: &super::super::fetch::EVERYTHING,
        again: false,
        dry_run: false,
        size: super::super::covers::DEFAULT_SIZE,
        size_requested: false,
        images: false,
        fanart: FanartOptions {
            banner: true,
            background: true,
            album_cover: true,
            cdart: true,
            ..Default::default()
        },
        langs: vec!["en".into()],
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
    };
    let mut transport = Artwork { asked: vec![] };
    run(
        &catalog,
        &mut transport,
        &[],
        &mut sources,
        &path,
        &dir,
        Some("fixture-key"),
        &asked,
    )
    .unwrap();
    assert_eq!(transport.asked.len(), 3);
    assert_eq!(
        &transport.asked[1..],
        [
            "https://images.example/banner.png",
            "https://images.example/disc.png"
        ]
    );
    assert_eq!(
        sources.get(&artist, fanarttv::BACKGROUND_SOURCE),
        before.get(&artist, fanarttv::BACKGROUND_SOURCE)
    );
    assert_eq!(
        sources.get(&album, fanarttv::ALBUM_COVER_SOURCE),
        before.get(&album, fanarttv::ALBUM_COVER_SOURCE)
    );
    assert!(sources.get(&artist, fanarttv::BANNER_SOURCE).is_some());
    assert!(sources.get(&album, fanarttv::CDART_SOURCE).is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn m1_audit_a_label_logo_directory_cannot_publish_a_receipt_and_block_its_retry() {
    struct Provider {
        metadata: usize,
        images: usize,
    }
    impl Ask for Provider {
        fn get_json(&mut self, _: &str) -> Result<aede_core::json::Json, Refusal> {
            self.metadata += 1;
            Ok(aede_core::json::parse(r#"{"id":"b2b2b2b2-2222-4222-8222-222222222222","musiclabel":[{"url":"https://images.example/logo.png"}]}"#).unwrap())
        }
        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            self.images += 1;
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let dir = sandbox("label_logo_directory_receipt");
    let mut catalog = one_album(&dir);
    catalog.labels.push(aede_core::model::Label {
        id: 0,
        name: "Example Records".into(),
        key: "example records".into(),
        mbid: Some("b2b2b2b2-2222-4222-8222-222222222222".into()),
    });
    let entity = EntityRef::of(&catalog, EntityKind::Label, 0).unwrap();
    let destination = coverart::asset_destination(
        &dir,
        EntityKind::Label,
        "b2b2b2b2-2222-4222-8222-222222222222",
    )
    .unwrap();
    let blocked = destination.join("logo.png");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("unrelated.txt"), b"retain this directory").unwrap();
    let path = sources::sources_path(&dir);
    let mut layer = held();
    sources::save(&layer, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let asked = super::super::fetch::Asked {
        names: &[],
        scope: &super::super::fetch::EVERYTHING,
        again: false,
        dry_run: false,
        size: super::super::covers::DEFAULT_SIZE,
        size_requested: false,
        images: false,
        fanart: FanartOptions {
            label_logo: true,
            ..Default::default()
        },
        langs: vec!["en".into()],
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
    };
    let mut provider = Provider {
        metadata: 0,
        images: 0,
    };
    run(
        &catalog,
        &mut provider,
        &[],
        &mut layer,
        &path,
        &dir,
        Some("fixture-key"),
        &asked,
    )
    .unwrap();
    assert!(
        layer.get(&entity, fanarttv::LABEL_LOGO_SOURCE).is_none(),
        "a directory is a failed publication, not an already-saved logo"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "a refused publication cannot rewrite the source store"
    );
    assert_eq!(
        std::fs::read(blocked.join("unrelated.txt")).unwrap(),
        b"retain this directory"
    );
    assert_eq!((provider.metadata, provider.images), (1, 1));
    std::fs::remove_dir_all(&blocked).unwrap();
    run(
        &catalog,
        &mut provider,
        &[],
        &mut layer,
        &path,
        &dir,
        Some("fixture-key"),
        &asked,
    )
    .unwrap();
    assert_eq!(
        (provider.metadata, provider.images),
        (2, 2),
        "an ordinary retry remains eligible after removing the blocker"
    );
    assert_eq!(
        std::fs::read(&blocked).unwrap(),
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png")
    );
    assert!(layer.get(&entity, fanarttv::LABEL_LOGO_SOURCE).is_some());
    run(
        &catalog,
        &mut provider,
        &[],
        &mut layer,
        &path,
        &dir,
        Some("fixture-key"),
        &asked,
    )
    .unwrap();
    assert_eq!(
        (provider.metadata, provider.images),
        (2, 2),
        "the successful retry is reused"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn m1_audit_deleted_positive_label_logos_resume_without_reopening_negative_or_rejected_answers() {
    struct Provider {
        metadata: usize,
        images: usize,
        positive: bool,
    }
    impl Ask for Provider {
        fn get_json(&mut self, _: &str) -> Result<aede_core::json::Json, Refusal> {
            self.metadata += 1;
            let rows = if self.positive {
                r#"[{"url":"https://images.example/logo.png"}]"#
            } else {
                "[]"
            };
            Ok(aede_core::json::parse(&format!(
                r#"{{"id":"b2b2b2b2-2222-4222-8222-222222222222","musiclabel":{rows}}}"#
            ))
            .unwrap())
        }

        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            self.images += 1;
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }

    let mbid = "b2b2b2b2-2222-4222-8222-222222222222";
    for answer in ["positive", "negative", "rejected"] {
        for existing in [false, true] {
            let context = format!("answer={answer}, existing={existing}");
            let dir = sandbox(&format!("resume_label_{answer}_{existing}"));
            let mut catalog = one_album(&dir);
            catalog.labels.push(aede_core::model::Label {
                id: 0,
                name: "Example Records".into(),
                key: "example records".into(),
                mbid: Some(mbid.into()),
            });
            let entity = EntityRef::of(&catalog, EntityKind::Label, 0).unwrap();
            let destination = coverart::asset_destination(&dir, EntityKind::Label, mbid).unwrap();
            let image = destination.join("logo.png");
            let path = sources::sources_path(&dir);
            let mut layer = held();
            let asked = super::super::fetch::Asked {
                names: &[],
                scope: &super::super::fetch::EVERYTHING,
                again: false,
                dry_run: false,
                size: super::super::covers::DEFAULT_SIZE,
                size_requested: false,
                images: false,
                fanart: FanartOptions {
                    label_logo: true,
                    ..Default::default()
                },
                langs: vec!["en".into()],
                key: None,
                acoustid_user_key: None,
                portrait_key: None,
            };
            let mut provider = Provider {
                metadata: 0,
                images: 0,
                positive: answer != "negative",
            };
            run(
                &catalog,
                &mut provider,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fixture-key"),
                &asked,
            )
            .unwrap();
            assert_eq!(provider.metadata, 1, "{context}");
            assert_eq!(image.is_file(), answer != "negative", "{context}");
            if answer == "rejected" {
                layer.set_review(sources::SourceReview {
                    entity: entity.clone(),
                    source: fanarttv::LABEL_LOGO_SOURCE.into(),
                    source_id: Some(mbid.into()),
                    decision: sources::ReviewDecision::Rejected,
                    reviewed_at: 2,
                });
                sources::save(&layer, &path).unwrap();
            }
            if existing {
                std::fs::create_dir_all(&destination).unwrap();
                std::fs::write(
                    &image,
                    include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
                )
                .unwrap();
            } else if image.is_file() {
                std::fs::remove_file(&image).unwrap();
            }
            layer = sources::load_all(&path).unwrap().unwrap();
            let before = layer.clone();
            let stored = std::fs::read(&path).unwrap();
            let calls = (provider.metadata, provider.images);
            run(
                &catalog,
                &mut provider,
                &[],
                &mut layer,
                &path,
                &dir,
                Some("fixture-key"),
                &asked,
            )
            .unwrap();
            let resumed = answer == "positive" && !existing;
            assert_eq!(
                (provider.metadata, provider.images),
                (
                    calls.0 + usize::from(resumed),
                    calls.1 + usize::from(resumed)
                ),
                "a deleted positive logo is retryable, while retained images and exact negative/rejected answers need no request: {context}"
            );
            assert_eq!(image.is_file(), existing || resumed, "{context}");
            assert_eq!(layer.reviews, before.reviews, "{context}");
            if resumed {
                assert_eq!(
                    std::fs::read(&image).unwrap(),
                    include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
                    "{context}"
                );
                run(
                    &catalog,
                    &mut provider,
                    &[],
                    &mut layer,
                    &path,
                    &dir,
                    Some("fixture-key"),
                    &asked,
                )
                .unwrap();
                assert_eq!(
                    (provider.metadata, provider.images),
                    (calls.0 + 1, calls.1 + 1),
                    "the recovered image is reused: {context}"
                );
            } else {
                assert_eq!(layer, before, "{context}");
                assert_eq!(std::fs::read(&path).unwrap(), stored, "{context}");
                if existing {
                    assert_eq!(
                        std::fs::read(&image).unwrap(),
                        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
                        "{context}"
                    );
                }
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn fanart_disc_images_keep_their_numbers_when_the_album_has_gaps() {
    struct Images(Vec<String>);
    impl Ask for Images {
        fn get_json(&mut self, _: &str) -> Result<aede_core::json::Json, Refusal> {
            panic!("the shared Fanart response is already available")
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.0.push(url.into());
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let dir = sandbox("numbered_disc_art");
    let target = Target {
        entity: entity(),
        name: "Example Artist".into(),
        mbid: "artist-id".into(),
        destination: dir.clone(),
        albums: vec![AlbumTarget {
            entity: entity(),
            release_group: "group-id".into(),
            destination: dir.clone(),
            cover_allowed: true,
            cdart_allowed: true,
        }],
    };
    let response = aede_core::json::parse(
        r#"{"albums":[{"release_group_id":"group-id","cdart":[
            {"disc":"4","url":"https://example.org/disc-4.png","likes":"1"},
            {"disc":"2","url":"https://example.org/disc-2.png","likes":"2"}
        ]}]}"#,
    )
    .unwrap();
    let mut transport = Images(Vec::new());
    let options = FanartOptions {
        cdart: true,
        ..Default::default()
    };
    let mut report = ExtraReport::default();
    fetch_album_artwork(
        &mut transport,
        &[],
        &target.albums,
        &response,
        options,
        &mut report,
    )
    .unwrap();
    let folder = coverart::extras_in(&dir);
    assert!(folder.join("media-02.png").is_file());
    assert!(folder.join("media-04.png").is_file());
    assert!(!folder.join("media-01.png").exists());
    assert_eq!(report.written, 2);
    assert_eq!(
        transport.0,
        [
            "https://example.org/disc-2.png",
            "https://example.org/disc-4.png"
        ]
    );
    fetch_album_artwork(
        &mut transport,
        &[],
        &target.albums,
        &response,
        options,
        &mut report,
    )
    .unwrap();
    assert_eq!(
        transport.0.len(),
        2,
        "an ordinary retry retains both exact discs"
    );
    assert_eq!(report.written, 2);
    let response = aede_core::json::parse(
        r#"{"albums":[{"release_group_id":"group-id","cdart":[
            {"disc":"1","url":"https://example.org/disc-1.png","likes":"1"},
            {"disc":"2","url":"https://example.org/disc-2.png","likes":"2"},
            {"disc":"4","url":"https://example.org/disc-4.png","likes":"1"}
        ]}]}"#,
    )
    .unwrap();
    fetch_album_artwork(
        &mut transport,
        &[],
        &target.albums,
        &response,
        options,
        &mut report,
    )
    .unwrap();
    assert!(folder.join("media-01.png").is_file());
    assert_eq!(
        transport.0.len(),
        3,
        "filling a gap does not renumber or download retained discs"
    );
    assert_eq!(transport.0[2], "https://example.org/disc-1.png");
    assert_eq!(report.written, 3);
    std::fs::remove_dir_all(dir).unwrap();
}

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
        mbid: "a1a1a1a1-1111-4111-8111-111111111111".into(),
        destination: dir.clone(),
        albums: vec![AlbumTarget {
            entity: entity(),
            release_group: "group-1".into(),
            destination: album.clone(),
            cover_allowed: true,
            cdart_allowed: true,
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
            &target.albums,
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
        &target.albums,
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
        mbid: "a1a1a1a1-1111-4111-8111-111111111111".into(),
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

#[test]
fn a_failed_disc_transfer_keeps_the_completed_album_cover_receipt() {
    struct Artwork;
    impl Ask for Artwork {
        fn get_json(&mut self, _: &str) -> Result<Json, Refusal> {
            panic!("the metadata answer is already available")
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            if url.ends_with("/disc.png") {
                return Err(Refusal::Failed("disc transfer failed".into()));
            }
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let dir = sandbox("partial_album_artwork");
    let catalog = one_album(&dir);
    let release = &catalog.releases[0];
    let album = AlbumTarget {
        entity: EntityRef::of(&catalog, EntityKind::Release, release.id).unwrap(),
        release_group: release.release_group_mbid.clone().unwrap(),
        destination: PathBuf::from(&release.folder),
        cover_allowed: true,
        cdart_allowed: true,
    };
    let response = aede_core::json::parse(r#"{"albums":[{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","albumcover":[{"url":"https://images.example/cover.png"}],"cdart":[{"url":"https://images.example/disc.png","disc":"1"}]}]}"#).unwrap();
    let mut report = ExtraReport::default();
    fetch_album_artwork(
        &mut Artwork,
        &[],
        &[album],
        &response,
        all_options(),
        &mut report,
    )
    .unwrap();
    assert_eq!(report.written, 1);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.completed.len(), 1);
    assert_eq!(report.completed[0].source, fanarttv::ALBUM_COVER_SOURCE);
    std::fs::remove_dir_all(dir).unwrap();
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
    tags.insert(
        "musicbrainz_releasegroupid",
        "f6f6f6f6-6666-4666-8666-666666666666",
    );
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
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
        store::assets_dir(&dir)
            .join("artists")
            .join("a1a1a1a1-1111-4111-8111-111111111111"),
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
        store::assets_dir(&dir)
            .join("artists")
            .join("a1a1a1a1-1111-4111-8111-111111111111"),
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
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
    assert_eq!(
        list[0].albums[0].release_group,
        "f6f6f6f6-6666-4666-8666-666666666666"
    );

    write(
        &list[0],
        Kind::Logo,
        include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    complete_empty_extra_families(&mut layer, &list[0], all_options());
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

fn complete_empty_extra_families(held: &mut Sources, target: &Target, options: FanartOptions) {
    struct Empty;
    impl Ask for Empty {
        fn get_json(&mut self, _: &str) -> Result<Json, Refusal> {
            Err(Refusal::Missing)
        }
        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            panic!("a missing artwork index supplies no image address")
        }
    }
    let mut report = ExtraReport::default();
    attempt(
        &mut Empty,
        &[],
        target,
        &target.albums,
        "fixture-key",
        FanartOptions {
            logo: false,
            ..options
        },
        &mut report,
    )
    .unwrap();
    for receipt in report.completed {
        held.set(receipt);
    }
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
    complete_empty_extra_families(&mut layer, &list[0], background_only);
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
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
        mbid: "a1a1a1a1-1111-4111-8111-111111111111".to_string(),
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
        mbid: "a1a1a1a1-1111-4111-8111-111111111111".to_string(),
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
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
        mbid: "a1a1a1a1-1111-4111-8111-111111111111".to_string(),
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
        "a1a1a1a1-1111-4111-8111-111111111111"
    ));

    layer.set(SourceRecord {
        key: "miles davis".to_string(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some("a1a1a1a1-1111-4111-8111-111111111111".to_string()),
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
        "a1a1a1a1-1111-4111-8111-111111111111"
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
            mbid: "a1a1a1a1-1111-4111-8111-111111111111".to_string(),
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
        source_id: Some("b2b2b2b2-2222-4222-8222-222222222222".to_string()),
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
    assert_eq!(targets[0].mbid, "b2b2b2b2-2222-4222-8222-222222222222");
    assert_eq!(
        targets[0].destination,
        store::assets_dir(&dir).join("labels/b2b2b2b2-2222-4222-8222-222222222222")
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
        source_id: Some("d4d4d4d4-4444-4444-8444-444444444444".to_string()),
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
            assert_eq!(
                url,
                fanarttv::label_lookup_url("b2b2b2b2-2222-4222-8222-222222222222", "fixture-key")
            );
            self.metadata_requests += 1;
            Ok(aede_core::json::parse(
                r#"{"id":"b2b2b2b2-2222-4222-8222-222222222222","musiclabel":[{"url":"https://images.example/logo.png"}]}"#,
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
            mbid: Some("b2b2b2b2-2222-4222-8222-222222222222".into()),
        });
        let label = EntityRef::of(&catalog, EntityKind::Label, 0).expect("label");
        let destination = coverart::asset_destination(
            &dir,
            EntityKind::Label,
            "b2b2b2b2-2222-4222-8222-222222222222",
        )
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
            acoustid_user_key: None,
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
    tags.insert(
        "musicbrainz_labelid",
        "c3c3c3c3-3333-4333-8333-333333333333",
    );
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
    assert_eq!(targets[0].mbid, "c3c3c3c3-3333-4333-8333-333333333333");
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
                acoustid_user_key: None,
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
    .map(|field| {
        (
            false,
            format!(r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","{field}":{{}}}}"#),
        )
    })
    .collect::<Vec<_>>();
    for field in ["albumcover", "cdart"] {
        cases.push((false, format!(r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","{field}":{{}}}}]}}"#)));
    }
    for disc in ["null", "\"0\"", "\"two\"", "7", "{}"] {
        cases.push((false, format!(r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","cdart":[{{"disc":{disc},"url":"https://example.org/disc.png"}}]}}]}}"#)));
    }
    cases.push((
        true,
        r#"{"id":"b2b2b2b2-2222-4222-8222-222222222222","musiclabel":{}}"#.into(),
    ));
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
                format!(
                    r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","{field}":[{row}]}}"#
                ),
            ));
        }
        for field in ["albumcover", "cdart"] {
            cases.push((false, format!(r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","{field}":[{row}]}}]}}"#)));
        }
        cases.push((
            true,
            format!(r#"{{"id":"b2b2b2b2-2222-4222-8222-222222222222","musiclabel":[{row}]}}"#),
        ));
    }
    for row in [
        "null",
        "{}",
        r#"{"release_group_id":null}"#,
        r#"{"release_group_id":""}"#,
    ] {
        cases.push((
            false,
            format!(r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{row}]}}"#),
        ));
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
                    mbid: Some("b2b2b2b2-2222-4222-8222-222222222222".into()),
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
                    source_id: Some(
                        if label {
                            "b2b2b2b2-2222-4222-8222-222222222222"
                        } else {
                            "a1a1a1a1-1111-4111-8111-111111111111"
                        }
                        .into(),
                    ),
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
                acoustid_user_key: None,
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
                r#"{"id":"b2b2b2b2-2222-4222-8222-222222222222","musiclabel":[]}"#
            } else {
                r#"{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","albumcover":[],"cdart":[]}] }"#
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
            r#"{"id":"c9c9c9c9-9999-4999-8999-999999999999","release-group":{"id":"a7a7a7a7-7777-4777-8777-777777777777"}}"#,
            None,
            Some("a7a7a7a7-7777-4777-8777-777777777777"),
        ),
        (
            "edition fallback only",
            r#"{"id":"c9c9c9c9-9999-4999-8999-999999999999"}"#,
            None,
            None,
        ),
        (
            "local group takes precedence",
            r#"{"id":"c9c9c9c9-9999-4999-8999-999999999999"}"#,
            Some("b8b8b8b8-8888-4888-8888-888888888888"),
            Some("b8b8b8b8-8888-4888-8888-888888888888"),
        ),
    ] {
        let mut catalog = one_album(&dir);
        catalog.releases[0].mbid = Some("c9c9c9c9-9999-4999-8999-999999999999".into());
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
fn m1_audit_album_fanart_uses_only_admissible_release_group_selectors() {
    let artist_mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let group_mbid = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let edition_mbid = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    struct Artwork {
        requested: Vec<String>,
        response: aede_core::json::Json,
    }
    impl Ask for Artwork {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.requested.push(url.into());
            Ok(self.response.clone())
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.requested.push(url.into());
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    for selector in ["truncated-group", "../group?query=another", ""] {
        for mode in [
            "accepted",
            "exact",
            "empty-group",
            "pending",
            "rejected",
            "edition",
            "none",
            "conflicting-exact",
        ] {
            for again in [false, true] {
                let dir = sandbox("admissible_fanart_groups");
                let mut catalog = one_album(&dir);
                catalog.releases[0].release_group_mbid = Some(selector.into());
                for group in &mut catalog.release_groups {
                    group.mbid = match mode {
                        "conflicting-exact" => "retained-other-group",
                        "empty-group" => "",
                        _ => selector,
                    }
                    .into();
                }
                // Exact retained evidence is usable when no canonical local group
                // was established. An established conflicting group still needs review.
                if mode == "exact" {
                    catalog.releases[0].release_group_id = None;
                    catalog.release_groups.clear();
                }
                let album = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
                let mut layer = held();
                layer.records[0].source_id = Some(artist_mbid.into());
                if mode != "none" {
                    layer.set(SourceRecord {
                        key: album.key.clone(),
                        source: sources::MUSICBRAINZ.into(),
                        source_id: Some(
                            if mode == "edition" {
                                edition_mbid
                            } else {
                                group_mbid
                            }
                            .into(),
                        ),
                        fetched_at: 1,
                        confidence: if mode == "pending" {
                            Confidence::matched(90)
                        } else {
                            Confidence::Identified
                        },
                        facts: Facts::Release(ReleaseFacts {
                            edition_mbid: (mode == "edition").then(|| edition_mbid.into()),
                            ..Default::default()
                        }),
                    });
                    if matches!(mode, "accepted" | "rejected" | "edition") {
                        layer.set_review(sources::SourceReview {
                            entity: album.clone(),
                            source: sources::MUSICBRAINZ.into(),
                            source_id: Some(
                                if mode == "edition" {
                                    edition_mbid
                                } else {
                                    group_mbid
                                }
                                .into(),
                            ),
                            decision: if mode == "rejected" {
                                sources::ReviewDecision::Rejected
                            } else {
                                sources::ReviewDecision::Accepted
                            },
                            reviewed_at: 2,
                        });
                    }
                }
                for source in [fanarttv::ALBUM_COVER_SOURCE, fanarttv::CDART_SOURCE] {
                    layer.set(SourceRecord {
                        key: album.key.clone(),
                        source: source.into(),
                        source_id: Some("dddddddd-dddd-4ddd-8ddd-dddddddddddd".into()),
                        fetched_at: 1,
                        confidence: Confidence::Identified,
                        facts: Facts::Release(Default::default()),
                    });
                    layer.set_review(sources::SourceReview {
                        entity: album.clone(),
                        source: source.into(),
                        source_id: Some("dddddddd-dddd-4ddd-8ddd-dddddddddddd".into()),
                        decision: sources::ReviewDecision::Rejected,
                        reviewed_at: 2,
                    });
                }
                let before = layer.clone();
                let path = sources::sources_path(&dir);
                sources::save(&layer, &path).unwrap();
                let bytes = std::fs::read(&path).unwrap();
                let selected = FanartOptions {
                    album_cover: true,
                    cdart: true,
                    ..Default::default()
                };
                let eligible = matches!(mode, "accepted" | "exact" | "empty-group");
                let list = targets(
                    &catalog,
                    &layer,
                    &[],
                    &super::super::fetch::EVERYTHING,
                    &dir,
                    again,
                    selected,
                );
                assert_eq!(
                    list.iter()
                        .flat_map(|target| target
                            .albums
                            .iter()
                            .map(|album| album.release_group.as_str()))
                        .collect::<Vec<_>>(),
                    if eligible { vec![group_mbid] } else { vec![] },
                    "mode={mode}, selector={selector:?}, full={again}"
                );
                let mut transport = Artwork { requested: Vec::new(), response: aede_core::json::parse(&format!(r#"{{"mbid_id":"{artist_mbid}","albums":[{{"release_group_id":"{group_mbid}","albumcover":[{{"url":"https://example.test/cover.png"}}],"cdart":[{{"url":"https://example.test/disc.png","disc":"1"}}]}}]}}"#)).unwrap() };
                let asked = super::super::fetch::Asked {
                    names: &[],
                    scope: &super::super::fetch::EVERYTHING,
                    again,
                    dry_run: false,
                    size: super::super::covers::DEFAULT_SIZE,
                    size_requested: false,
                    images: false,
                    fanart: selected,
                    langs: vec!["en".into()],
                    key: None,
                    acoustid_user_key: None,
                    portrait_key: None,
                };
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
                assert_eq!(transport.requested.len(), if eligible { 3 } else { 0 });
                let folder = coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
                for kind in [Kind::Front, Kind::Media] {
                    assert_eq!(
                        folder
                            .join(coverart::image_name(kind, "png", 0, 1))
                            .is_file(),
                        eligible
                    );
                }
                assert_eq!(
                    layer.get(&album, sources::MUSICBRAINZ),
                    before.get(&album, sources::MUSICBRAINZ)
                );
                if !eligible {
                    assert_eq!(layer, before);
                    assert_eq!(std::fs::read(&path).unwrap(), bytes);
                }
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }
}

#[test]
fn m1_audit_artwork_selectors_are_validated_after_the_existing_identity_policy() {
    use sources::ReviewDecision::{Accepted, Rejected};
    struct Missing(Vec<String>);
    impl Ask for Missing {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.0.push(url.into());
            Err(Refusal::Missing)
        }
        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            panic!("a missing metadata answer provides no image")
        }
    }
    let valid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    for kind in [EntityKind::Artist, EntityKind::Label] {
        for invalid in ["truncated-id", "../another?query=wrong", ""] {
            for (name, local, sourced, certain, decision, expected) in [
                ("invalid local only", Some(invalid), None, true, None, None),
                (
                    "invalid exact source",
                    None,
                    Some(invalid),
                    true,
                    None,
                    None,
                ),
                (
                    "invalid accepted source",
                    Some(valid),
                    Some(invalid),
                    false,
                    Some(Accepted),
                    if kind == EntityKind::Label && invalid.is_empty() {
                        Some(valid)
                    } else {
                        None
                    },
                ),
                (
                    "pending source allows local",
                    Some(valid),
                    Some(invalid),
                    false,
                    None,
                    Some(valid),
                ),
                (
                    "accepted source overrides invalid local",
                    Some(invalid),
                    Some(valid),
                    false,
                    Some(Accepted),
                    Some(valid),
                ),
                (
                    "valid local only",
                    Some(valid),
                    None,
                    true,
                    None,
                    Some(valid),
                ),
                (
                    "valid exact source",
                    None,
                    Some(valid),
                    true,
                    None,
                    Some(valid),
                ),
                (
                    "rejected source keeps existing local policy",
                    Some(valid),
                    Some(invalid),
                    false,
                    Some(Rejected),
                    if kind == EntityKind::Label {
                        Some(valid)
                    } else {
                        None
                    },
                ),
            ] {
                for again in [false, true] {
                    let dir = sandbox("validated_identity_boundary");
                    let mut catalog = one_album(&dir);
                    let reference = if kind == EntityKind::Artist {
                        catalog.artists[0].mbid = local.map(str::to_string);
                        EntityRef::of(&catalog, kind, catalog.artists[0].id).unwrap()
                    } else {
                        catalog.labels.push(aede_core::model::Label {
                            id: 0,
                            name: "Example Records".into(),
                            key: "example records".into(),
                            mbid: local.map(str::to_string),
                        });
                        EntityRef::of(&catalog, kind, 0).unwrap()
                    };
                    let mut layer = Sources::default();
                    if let Some(id) = sourced {
                        layer.set(SourceRecord {
                            key: reference.key.clone(),
                            source: sources::MUSICBRAINZ.into(),
                            source_id: Some(id.into()),
                            fetched_at: 1,
                            confidence: if certain {
                                Confidence::Identified
                            } else {
                                Confidence::matched(90)
                            },
                            facts: if kind == EntityKind::Artist {
                                Facts::Artist(Default::default())
                            } else {
                                Facts::Label(Default::default())
                            },
                        });
                        if let Some(decision) = decision {
                            layer.set_review(sources::SourceReview {
                                entity: reference.clone(),
                                source: sources::MUSICBRAINZ.into(),
                                source_id: Some(id.into()),
                                decision,
                                reviewed_at: 2,
                            });
                        }
                    }
                    let before = layer.clone();
                    if kind == EntityKind::Artist {
                        let list = super::super::fetch::artist_image_candidates(
                            &catalog,
                            &layer,
                            &[],
                            &super::super::fetch::EVERYTHING,
                        );
                        assert_eq!(
                            list.iter()
                                .map(|(_, _, _, id)| id.as_str())
                                .collect::<Vec<_>>(),
                            expected.into_iter().collect::<Vec<_>>(),
                            "{name}, invalid={invalid:?}, full={again}"
                        );
                    } else {
                        let list = label_targets(
                            &catalog,
                            &layer,
                            &[],
                            &super::super::fetch::EVERYTHING,
                            &dir,
                            again,
                        );
                        assert_eq!(
                            list.iter()
                                .map(|target| target.mbid.as_str())
                                .collect::<Vec<_>>(),
                            expected.into_iter().collect::<Vec<_>>(),
                            "{name}, invalid={invalid:?}, full={again}"
                        );
                    }
                    let path = sources::sources_path(&dir);
                    sources::save(&layer, &path).unwrap();
                    let bytes = std::fs::read(&path).unwrap();
                    let asked = super::super::fetch::Asked {
                        names: &[],
                        scope: &super::super::fetch::EVERYTHING,
                        again,
                        dry_run: false,
                        size: super::super::covers::DEFAULT_SIZE,
                        size_requested: false,
                        images: false,
                        fanart: FanartOptions {
                            logo: kind == EntityKind::Artist,
                            label_logo: kind == EntityKind::Label,
                            ..Default::default()
                        },
                        langs: vec!["en".into()],
                        key: None,
                        acoustid_user_key: None,
                        portrait_key: None,
                    };
                    let mut transport = Missing(Vec::new());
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
                    let expected_urls = expected
                        .into_iter()
                        .map(|id| {
                            if kind == EntityKind::Artist {
                                fanarttv::lookup_url(id, "fixture-key")
                            } else {
                                fanarttv::label_lookup_url(id, "fixture-key")
                            }
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(transport.0, expected_urls, "{kind:?}, {name}");
                    assert_eq!(
                        layer.get(&reference, sources::MUSICBRAINZ),
                        before.get(&reference, sources::MUSICBRAINZ)
                    );
                    assert_eq!(layer.reviews, before.reviews);
                    if expected.is_none() {
                        assert_eq!(layer, before);
                        assert_eq!(std::fs::read(&path).unwrap(), bytes);
                    }
                    std::fs::remove_dir_all(dir).unwrap();
                }
            }
        }
    }
}

#[test]
fn m1_audit_label_logo_reviews_apply_without_a_matching_provider_receipt() {
    let mbid = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    struct Image {
        requested: Vec<String>,
        response: aede_core::json::Json,
    }
    impl Ask for Image {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.requested.push(url.into());
            Ok(self.response.clone())
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.requested.push(url.into());
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    for receipt in ["different", "missing"] {
        for again in [false, true] {
            let dir = sandbox("incoming_label_logo_review");
            let mut catalog = one_album(&dir);
            catalog.labels.push(aede_core::model::Label {
                id: 0,
                name: "Example Records".into(),
                key: "example records".into(),
                mbid: Some(mbid.into()),
            });
            let entity = EntityRef::of(&catalog, EntityKind::Label, 0).unwrap();
            let mut layer = Sources::default();
            if receipt == "different" {
                layer.set(SourceRecord {
                    key: entity.key.clone(),
                    source: fanarttv::LABEL_LOGO_SOURCE.into(),
                    source_id: Some("cccccccc-cccc-4ccc-8ccc-cccccccccccc".into()),
                    fetched_at: 1,
                    confidence: Confidence::Identified,
                    facts: Facts::Label(Default::default()),
                });
            }
            layer.set_review(sources::SourceReview {
                entity,
                source: fanarttv::LABEL_LOGO_SOURCE.into(),
                source_id: Some(mbid.to_ascii_uppercase()),
                decision: sources::ReviewDecision::Rejected,
                reviewed_at: 2,
            });
            let before = layer.clone();
            let path = sources::sources_path(&dir);
            sources::save(&layer, &path).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let asked = super::super::fetch::Asked {
                names: &[],
                scope: &super::super::fetch::EVERYTHING,
                again,
                dry_run: false,
                size: super::super::covers::DEFAULT_SIZE,
                size_requested: false,
                images: false,
                fanart: FanartOptions {
                    label_logo: true,
                    ..Default::default()
                },
                langs: vec!["en".into()],
                key: None,
                acoustid_user_key: None,
                portrait_key: None,
            };
            let mut transport = Image {
                requested: Vec::new(),
                response: aede_core::json::parse(&format!(
                    r#"{{"id":"{mbid}","musiclabel":[{{"url":"https://example.test/label.png"}}]}}"#
                ))
                .unwrap(),
            };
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
            let image = coverart::asset_destination(&dir, EntityKind::Label, mbid)
                .unwrap()
                .join("logo.png");
            assert_eq!(image.is_file(), again, "receipt={receipt}, full={again}");
            assert_eq!(transport.requested.len(), if again { 2 } else { 0 });
            assert_eq!(layer.reviews, before.reviews);
            if !again {
                assert_eq!(layer, before);
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn m1_audit_fanart_respects_each_family_rejection_while_other_images_complete() {
    assert_fanart_family_reviews("matching", false);
}

#[test]
fn m1_audit_fanart_reviews_for_an_incoming_identity_apply_without_a_matching_receipt() {
    for receipt in ["different", "missing"] {
        assert_fanart_family_reviews(receipt, false);
    }
}

#[test]
fn m1_audit_legacy_fanart_rejections_block_the_completed_extra_families() {
    assert_fanart_family_reviews("matching", true);
}

fn assert_fanart_family_reviews(receipt: &str, legacy: bool) {
    struct RecordingTransport {
        asked: Vec<String>,
        response: aede_core::json::Json,
    }
    impl Ask for RecordingTransport {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.asked.push(url.into());
            Ok(self.response.clone())
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.asked.push(url.into());
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let artist_mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let group_mbid = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let other_mbid = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let response = aede_core::json::parse(&format!(r#"{{"mbid_id":"{artist_mbid}","hdmusiclogo":[{{"url":"https://example.test/logo.png"}}],"musicbanner":[{{"url":"https://example.test/banner.png"}}],"artist4kbackground":[{{"url":"https://example.test/background.png"}}],"artistthumb":[{{"url":"https://example.test/portrait.png"}}],"albums":[{{"release_group_id":"{group_mbid}","albumcover":[{{"url":"https://example.test/cover.png"}}],"cdart":[{{"url":"https://example.test/disc.png","disc":"1"}}]}}]}}"#)).unwrap();
    let families = if legacy {
        vec![
            (fanarttv::ARTWORK_SOURCE, Kind::Background, false),
            (fanarttv::ARTWORK_SOURCE, Kind::Front, true),
        ]
    } else {
        vec![
            (fanarttv::LOGO_SOURCE, Kind::Logo, false),
            (fanarttv::BANNER_SOURCE, Kind::Banner, false),
            (fanarttv::BACKGROUND_SOURCE, Kind::Background, false),
            (fanarttv::PORTRAIT_ARTWORK_SOURCE, Kind::Artist, false),
            (fanarttv::SOURCE, Kind::Artist, false),
            (fanarttv::ALBUM_COVER_SOURCE, Kind::Front, true),
            (fanarttv::CDART_SOURCE, Kind::Media, true),
        ]
    };
    for (source, blocked_kind, album) in families {
        for same_identity in [true, false] {
            for again in [false, true] {
                let dir = sandbox("per_family_review");
                let mut catalog = one_album(&dir);
                catalog.releases[0].release_group_mbid = Some(group_mbid.into());
                let album_entity =
                    EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
                let target_entity = if album {
                    album_entity.clone()
                } else {
                    entity()
                };
                let current_mbid = if album { group_mbid } else { artist_mbid };
                let retained_id = if same_identity {
                    current_mbid.to_uppercase()
                } else {
                    other_mbid.into()
                };
                let mut layer = held();
                layer.records[0].source_id = Some(artist_mbid.into());
                if receipt != "missing" {
                    layer.set(SourceRecord {
                        key: target_entity.key.clone(),
                        source: source.into(),
                        source_id: Some(if receipt == "different" {
                            "dddddddd-dddd-4ddd-8ddd-dddddddddddd".into()
                        } else {
                            retained_id.clone()
                        }),
                        fetched_at: 1,
                        confidence: Confidence::Identified,
                        facts: if album {
                            Facts::Release(Default::default())
                        } else {
                            Facts::Artist(ArtistFacts {
                                logo: (source == fanarttv::LOGO_SOURCE).then(|| Picture {
                                    url: "https://example.test/logo.png".into(),
                                }),
                                portrait: (source == fanarttv::SOURCE).then(|| Picture {
                                    url: "https://example.test/portrait.png".into(),
                                }),
                                ..Default::default()
                            })
                        },
                    });
                }
                layer.set_review(sources::SourceReview {
                    entity: target_entity.clone(),
                    source: source.into(),
                    source_id: Some(retained_id),
                    decision: sources::ReviewDecision::Rejected,
                    reviewed_at: 2,
                });
                let before = layer.get(&target_entity, source).cloned();
                let reviews = layer.reviews.clone();
                let path = sources::sources_path(&dir);
                sources::save(&layer, &path).unwrap();
                let asked = super::super::fetch::Asked {
                    names: &[],
                    scope: &super::super::fetch::EVERYTHING,
                    again,
                    dry_run: false,
                    size: super::super::covers::DEFAULT_SIZE,
                    size_requested: false,
                    images: false,
                    fanart: all_options(),
                    langs: vec!["en".into()],
                    key: None,
                    acoustid_user_key: None,
                    portrait_key: None,
                };
                let mut transport = RecordingTransport {
                    asked: Vec::new(),
                    response: response.clone(),
                };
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
                let artist_folder = dir.join("music/Miles Davis");
                let album_folder =
                    coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
                let blocked = same_identity && !again;
                for (kind, is_album, url) in [
                    (Kind::Logo, false, "https://example.test/logo.png"),
                    (Kind::Banner, false, "https://example.test/banner.png"),
                    (
                        Kind::Background,
                        false,
                        "https://example.test/background.png",
                    ),
                    (Kind::Artist, false, "https://example.test/portrait.png"),
                    (Kind::Front, true, "https://example.test/cover.png"),
                    (Kind::Media, true, "https://example.test/disc.png"),
                ] {
                    let same_family = is_album == album
                        && if legacy {
                            kind != Kind::Logo
                        } else {
                            kind == blocked_kind
                        };
                    let allowed = !blocked || !same_family;
                    let folder = if is_album {
                        &album_folder
                    } else {
                        &artist_folder
                    };
                    let image = folder.join(coverart::image_name(kind, "png", 0, 1));
                    assert_eq!(
                        image.is_file(),
                        allowed,
                        "source={source}, same={same_identity}, full={again}, kind={kind:?}"
                    );
                    assert_eq!(transport.asked.iter().any(|asked| asked == url), allowed);
                }
                if blocked {
                    assert_eq!(layer.get(&target_entity, source), before.as_ref());
                    assert_eq!(layer.reviews, reviews);
                } else if same_identity {
                    assert_eq!(
                        layer.reviews, reviews,
                        "full preserves its existing decision"
                    );
                }
                assert_eq!(sources::load_all(&path).unwrap().unwrap(), layer);
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }
}

#[test]
fn m1_audit_rejected_logos_are_not_recovered_by_an_ordinary_logo_pass() {
    assert_logo_recovery_respects_reviews(false);
}

#[test]
fn m1_audit_rejected_logos_stay_blocked_while_a_banner_needs_completion() {
    assert_logo_recovery_respects_reviews(true);
}

fn assert_logo_recovery_respects_reviews(banner: bool) {
    use sources::ReviewDecision::{Accepted, Rejected};
    struct RecordingTransport(Vec<String>);
    impl Ask for RecordingTransport {
        fn get_json(&mut self, url: &str) -> Result<aede_core::json::Json, Refusal> {
            self.0.push(url.into());
            Ok(aede_core::json::parse(r#"{"mbid_id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","hdmusiclogo":[{"url":"https://example.test/logo.png","likes":"1"}],"musicbanner":[{"url":"https://example.test/banner.png","likes":"1"}]}"#).unwrap())
        }
        fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
            self.0.push(url.into());
            Ok(include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png").to_vec())
        }
    }
    let mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    for decision in [None, Some(Accepted), Some(Rejected)] {
        for again in [false, true] {
            let dir = sandbox("reviewed_logo_recovery");
            let catalog = one_album(&dir);
            let mut layer = held();
            layer.records[0].source_id = Some(mbid.into());
            let selected = if banner {
                banner_options()
            } else {
                logo_options()
            };
            let target = targets(
                &catalog,
                &layer,
                &[],
                &crate::commands::fetch::EVERYTHING,
                &dir,
                false,
                selected,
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
                    url: "https://example.test/logo.png".into(),
                    new: true,
                },
            );
            layer
                .records
                .iter_mut()
                .find(|record| record.source == fanarttv::LOGO_SOURCE)
                .unwrap()
                .source_id = Some(mbid.to_ascii_uppercase());
            if let Some(decision) = decision {
                layer.set_review(sources::SourceReview {
                    entity: entity(),
                    source: fanarttv::LOGO_SOURCE.into(),
                    source_id: Some(mbid.into()),
                    decision,
                    reviewed_at: 20,
                });
            }
            std::fs::remove_file(target.destination.join("logo.png")).unwrap();
            let path = sources::sources_path(&dir);
            sources::save(&layer, &path).unwrap();
            let before = layer.clone();
            let before_bytes = std::fs::read(&path).unwrap();
            let asked = super::super::fetch::Asked {
                names: &[],
                scope: &super::super::fetch::EVERYTHING,
                again,
                dry_run: false,
                size: super::super::covers::DEFAULT_SIZE,
                size_requested: false,
                images: false,
                fanart: selected,
                langs: vec!["en".into()],
                key: None,
                acoustid_user_key: None,
                portrait_key: None,
            };
            let mut transport = RecordingTransport(Vec::new());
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
            let allowed = again || decision != Some(Rejected);
            assert_eq!(
                target.destination.join("logo.png").is_file(),
                allowed,
                "decision={decision:?}, full={again}, banner={banner}"
            );
            assert_eq!(target.destination.join("banner.png").is_file(), banner);
            let mut expected = Vec::new();
            if allowed || banner {
                expected.push(fanarttv::lookup_url(mbid, "fixture-key"));
                if banner {
                    expected.push("https://example.test/banner.png".into());
                }
                if allowed {
                    expected.push("https://example.test/logo.png".into());
                }
            }
            assert_eq!(transport.0, expected);
            assert_eq!(
                layer.reviews, before.reviews,
                "refreshing never changes the owner's decision"
            );
            if !allowed {
                assert_eq!(
                    layer.get(&entity(), fanarttv::LOGO_SOURCE),
                    before.get(&entity(), fanarttv::LOGO_SOURCE)
                );
                if !banner {
                    assert_eq!(layer, before);
                    assert_eq!(std::fs::read(&path).unwrap(), before_bytes);
                }
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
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
    complete_empty_extra_families(&mut layer, &target, all_options());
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
