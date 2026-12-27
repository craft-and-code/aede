use super::*;
use crate::accounts_test_support::Fixture;
use aede_core::store;
const GROUP: &str = "12345678-1234-1234-1234-123456789abc";

#[test]
fn m1_audit_archive_thumbnail_fallback_supplies_the_server_cache_before_a_day_long_miss() {
    struct Thumbnail {
        width: u32,
        requested: Vec<String>,
    }
    impl Archive for Thumbnail {
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            self.requested.push("index".into());
            Ok(Some(aede_core::json::parse(&format!(r#"{{"images":[{{"front":true,"approved":true,"thumbnails":{{"{}":"https://archive.org/download/front-{}.png"}}}}]}}"#, self.width, self.width)).unwrap()))
        }
        fn image(&mut self, url: &str) -> ImageResponse {
            self.requested.push(url.into());
            Ok(Some(
                include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec(),
            ))
        }
    }
    for width in [250, 1200] {
        let fixture = Fixture::new();
        let mut archive = Thumbnail {
            width,
            requested: Vec::new(),
        };
        assert!(
            obtain(&fixture.0.data_dir, GROUP, &mut archive)
                .unwrap()
                .is_some(),
            "a supported {width}px front is not an absent cover"
        );
        assert_eq!(
            archive.requested,
            [
                "index".into(),
                format!("https://archive.org/download/front-{width}.png")
            ]
        );
        let service = CoverService::default();
        service.0.lock().unwrap().absent.insert(
            GROUP.into(),
            aede_core::clock::now_seconds().saturating_add(86400),
        );
        assert!(
            service.fetch(&fixture.0.data_dir, GROUP).unwrap().is_some(),
            "persisted artwork is usable even while an earlier miss has a day left"
        );
        #[cfg(feature = "fetch")]
        assert!(
            service.0.lock().unwrap().client.is_none(),
            "the validated cache avoids another provider request"
        );
    }
}

#[test]
fn malformed_artwork_types_are_errors_and_a_corrected_index_remains_retrievable() {
    struct Index {
        valid: bool,
        images: usize,
    }
    impl Archive for Index {
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            let types = if self.valid { r#"["Front"]"# } else { "null" };
            Ok(Some(aede_core::json::parse(&format!(
                r#"{{"images":[{{"types":{types},"image":"https://archive.org/download/cover.png"}}]}}"#
            )).unwrap()))
        }
        fn image(&mut self, _: &str) -> ImageResponse {
            assert!(
                self.valid,
                "malformed classification cannot start an image transfer"
            );
            self.images += 1;
            Ok(Some(
                include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec(),
            ))
        }
    }
    let fixture = Fixture::new();
    let mut archive = Index {
        valid: false,
        images: 0,
    };
    assert!(obtain(&fixture.0.data_dir, GROUP, &mut archive).is_err());
    assert!(cached(&fixture.0.data_dir, GROUP).unwrap().is_none());
    assert_eq!(archive.images, 0);
    archive.valid = true;
    assert!(
        obtain(&fixture.0.data_dir, GROUP, &mut archive)
            .unwrap()
            .is_some()
    );
    assert_eq!(archive.images, 1);
    assert!(cached(&fixture.0.data_dir, GROUP).unwrap().is_some());
}

struct Fake {
    calls: usize,
    url: &'static str,
    bytes: &'static [u8],
}
impl Archive for Fake {
    fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
        self.calls += 1;
        Ok(Some(
            aede_core::json::parse(&format!(
                r#"{{"images":[{{"front":true,"approved":true,"image":"{}"}}]}}"#,
                self.url
            ))
            .unwrap(),
        ))
    }
    fn image(&mut self, url: &str) -> ImageResponse {
        assert!(url.starts_with("https://"));
        self.calls += 1;
        Ok(Some(self.bytes.to_vec()))
    }
}
#[test]
fn archive_http_addresses_are_upgraded_without_allowing_foreign_authorities() {
    let fixture = Fixture::new();
    let mut archive = Fake {
        calls: 0,
        url: "http://coverartarchive.org/release/example/front-500",
        bytes: include_bytes!("../../aede-core/tests/fixtures/images/rgba.png"),
    };
    assert!(
        obtain(&fixture.0.data_dir, GROUP, &mut archive)
            .unwrap()
            .is_some()
    );
    archive.url = "http://localhost/private";
    assert!(
        obtain(
            &fixture.0.data_dir,
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
            &mut archive
        )
        .is_err()
    );
}
#[test]
fn curated_front_bytes_do_not_depend_on_an_archive_json_index() {
    struct Direct;
    impl Archive for Direct {
        fn direct_front(&mut self, _: &str, _: Size) -> ImageResponse {
            Ok(Some(
                include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec(),
            ))
        }
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            panic!("the index must not be needed")
        }
        fn image(&mut self, _: &str) -> ImageResponse {
            panic!("the front has already been fetched")
        }
    }
    let fixture = Fixture::new();
    assert!(
        obtain(&fixture.0.data_dir, GROUP, &mut Direct)
            .unwrap()
            .is_some()
    );
    assert!(cached(&fixture.0.data_dir, GROUP).unwrap().is_some());
    // A new service instance must reuse persisted artwork without any network client.
    assert!(
        CoverService::default()
            .fetch(&fixture.0.data_dir, GROUP)
            .unwrap()
            .is_some()
    );
}

#[test]
fn an_unusable_curated_thumbnail_can_use_the_original() {
    struct Direct {
        requested: Vec<Size>,
        thumbnail: ImageResponse,
    }
    impl Archive for Direct {
        fn direct_front(&mut self, _: &str, size: Size) -> ImageResponse {
            self.requested.push(size);
            match size {
                Size::Thumbnail(_) => std::mem::replace(&mut self.thumbnail, Ok(None)),
                Size::Original => Ok(Some(
                    include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec(),
                )),
            }
        }
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            panic!("a valid original avoids the index request")
        }
        fn image(&mut self, _: &str) -> ImageResponse {
            panic!("a valid original avoids another image request")
        }
    }
    for thumbnail in [
        Ok(Some(b"broken image".to_vec())),
        Err(ImageRequestError::Unusable("body exceeds limit".into())),
    ] {
        let fixture = Fixture::new();
        let mut archive = Direct {
            requested: Vec::new(),
            thumbnail,
        };
        assert!(
            obtain(&fixture.0.data_dir, GROUP, &mut archive)
                .unwrap()
                .is_some()
        );
        assert_eq!(archive.requested, [Size::Thumbnail(500), Size::Original]);
        assert!(cached(&fixture.0.data_dir, GROUP).unwrap().is_some());
    }
}

#[test]
fn a_broken_or_missing_index_thumbnail_can_use_the_original_from_the_same_front() {
    const THUMBNAIL: &str = "https://archive.org/download/thumbnail.png";
    const ORIGINAL: &str = "https://archive.org/download/original.png";
    const PNG: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    struct Indexed {
        requested: Vec<String>,
        thumbnail_url: &'static str,
        thumbnail: ImageResponse,
    }
    impl Archive for Indexed {
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            let thumbnail = self.thumbnail_url;
            Ok(Some(aede_core::json::parse(&format!(
                r#"{{"images":[
                    {{"front":true,"approved":false,"image":"https://archive.org/rejected.png"}},
                    {{"front":true,"approved":true,"image":"{ORIGINAL}","thumbnails":{{"500":"{thumbnail}"}}}}
                ]}}"#
            )).unwrap()))
        }
        fn image(&mut self, url: &str) -> ImageResponse {
            self.requested.push(url.into());
            match url {
                THUMBNAIL => std::mem::replace(&mut self.thumbnail, Ok(None)),
                ORIGINAL => Ok(Some(PNG.to_vec())),
                _ => panic!("unexpected image {url}"),
            }
        }
    }
    for thumbnail in [
        Ok(Some(PNG[..8].to_vec())),
        Ok(None),
        Err(ImageRequestError::Unusable("body exceeds limit".into())),
    ] {
        let fixture = Fixture::new();
        let mut broken = Indexed {
            requested: Vec::new(),
            thumbnail_url: THUMBNAIL,
            thumbnail,
        };
        let result = obtain(&fixture.0.data_dir, GROUP, &mut broken)
            .unwrap()
            .unwrap();
        assert_eq!(broken.requested, [THUMBNAIL, ORIGINAL]);
        assert_eq!(result.bytes, PNG);
        assert_eq!(
            cached(&fixture.0.data_dir, GROUP).unwrap().unwrap().bytes,
            PNG
        );
    }

    let fixture = Fixture::new();
    let mut unsupported_thumbnail = Indexed {
        requested: Vec::new(),
        thumbnail_url: "https://example.test/unavailable.png",
        thumbnail: Ok(None),
    };
    assert!(
        obtain(&fixture.0.data_dir, GROUP, &mut unsupported_thumbnail)
            .unwrap()
            .is_some()
    );
    assert_eq!(unsupported_thumbnail.requested, [ORIGINAL]);

    let fixture = Fixture::new();
    let mut limited = Indexed {
        requested: Vec::new(),
        thumbnail_url: THUMBNAIL,
        thumbnail: Err(ImageRequestError::Request("HTTP 429".into())),
    };
    assert_eq!(
        obtain(&fixture.0.data_dir, GROUP, &mut limited).unwrap_err(),
        "HTTP 429"
    );
    assert_eq!(limited.requested, [THUMBNAIL]);
    assert!(cached(&fixture.0.data_dir, GROUP).unwrap().is_none());
}

#[cfg(feature = "fetch")]
#[test]
fn archive_transfer_classifies_missing_and_oversized_images_separately_from_throttling() {
    use aede_core::http::Error;
    for status in [404, 410] {
        assert!(matches!(
            image_response(Err(Error::Status(status))),
            Ok(None)
        ));
    }
    assert!(matches!(
        image_response(Err(Error::BodyTooLarge(32 * 1024 * 1024))),
        Err(ImageRequestError::Unusable(message)) if message.contains("32 MiB")
    ));
    assert!(matches!(
        image_response(Err(Error::Status(429))),
        Err(ImageRequestError::Request(_))
    ));
}

#[test]
fn an_index_with_only_thumbnails_can_fall_back_to_another_size() {
    const SMALL: &str = "https://archive.org/front-250.png";
    const MEDIUM: &str = "https://archive.org/front-500.png";
    const LARGE: &str = "https://archive.org/front-1200.png";
    const PNG: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    #[derive(Default)]
    struct Indexed(Vec<String>);
    impl Archive for Indexed {
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            aede_core::json::parse(&format!(
                r#"{{"images":[{{"front":true,"approved":true,"thumbnails":{{
                    "250":"{SMALL}","500":"{MEDIUM}","1200":"{LARGE}"
                }}}}]}}"#
            ))
            .map(Some)
            .map_err(|error| error.to_string())
        }
        fn image(&mut self, url: &str) -> ImageResponse {
            self.0.push(url.into());
            match url {
                MEDIUM => Ok(None),
                LARGE => Ok(Some(b"invalid image".to_vec())),
                SMALL => Ok(Some(PNG.to_vec())),
                _ => panic!("unexpected image {url}"),
            }
        }
    }

    let fixture = Fixture::new();
    let mut archive = Indexed::default();
    let image = obtain(&fixture.0.data_dir, GROUP, &mut archive)
        .unwrap()
        .unwrap();
    assert_eq!(archive.0, [MEDIUM, LARGE, SMALL]);
    assert_eq!(image.bytes, PNG);
    assert_eq!(
        cached(&fixture.0.data_dir, GROUP).unwrap().unwrap().bytes,
        PNG
    );
}

#[test]
fn a_broken_curated_front_without_index_art_is_an_error_not_an_absence() {
    struct Broken;
    impl Archive for Broken {
        fn direct_front(&mut self, _: &str, size: Size) -> ImageResponse {
            Ok((size == Size::Thumbnail(500)).then(|| b"broken image".to_vec()))
        }
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            Ok(Some(aede_core::json::parse(r#"{"images":[]}"#).unwrap()))
        }
        fn image(&mut self, _: &str) -> ImageResponse {
            panic!("the index has no image address")
        }
    }
    let fixture = Fixture::new();
    assert!(obtain(&fixture.0.data_dir, GROUP, &mut Broken).is_err());
    assert!(cached(&fixture.0.data_dir, GROUP).unwrap().is_none());
}

#[test]
fn missing_cover_receipts_share_the_same_uuid_case_and_expiration() {
    let mut network = Network::default();
    let uppercase = GROUP.to_ascii_uppercase();
    network.remember_absence(&uppercase, 100);
    assert!(network.recently_absent(GROUP, 101));
    assert!(network.recently_absent(&uppercase, 101));
    assert_eq!(network.absent.len(), 1);
    assert!(!network.recently_absent(GROUP, 100 + 86_400));
}

#[test]
fn missing_covers_cache_validated_images_and_refuse_invalid_targets_without_touching_music() {
    let fixture = Fixture::new();
    let catalog = std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap();
    let mut archive = Fake {
        calls: 0,
        url: "https://archive.org/download/cover.png",
        bytes: include_bytes!("../../aede-core/tests/fixtures/images/rgba.png"),
    };
    assert!(
        obtain(&fixture.0.data_dir, GROUP, &mut archive)
            .unwrap()
            .is_some()
    );
    assert!(
        obtain(&fixture.0.data_dir, GROUP, &mut archive)
            .unwrap()
            .is_some()
    );
    assert_eq!(archive.calls, 2);
    assert_eq!(
        std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap(),
        catalog
    );
    assert!(cached(&fixture.0.data_dir, "../private").is_err());
    let other = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    archive.url = "https://localhost/private";
    assert!(obtain(&fixture.0.data_dir, other, &mut archive).is_err());
    assert_eq!(archive.calls, 3);
    archive.url = "https://archive.org/download/cover.png";
    archive.bytes = b"broken PNG";
    assert!(obtain(&fixture.0.data_dir, other, &mut archive).is_err());
    assert!(cached(&fixture.0.data_dir, other).unwrap().is_none());
}
#[test]
fn a_readable_alternate_cache_image_survives_an_unreadable_preferred_file() {
    const PNG: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    let fixture = Fixture::new();
    let data = &fixture.0.data_dir;
    let target = folder(data, GROUP).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    let broken = target.join("cover.jpg");
    let valid = target.join("cover.png");
    std::fs::write(&broken, b"incomplete archive image").unwrap();
    assert!(cached(data, GROUP).is_err());
    std::fs::write(&valid, PNG).unwrap();

    let cover = CoverService::default().fetch(data, GROUP).unwrap().unwrap();
    assert_eq!(cover.bytes, PNG);
    assert_eq!(std::fs::read(broken).unwrap(), b"incomplete archive image");
    assert_eq!(std::fs::read(valid).unwrap(), PNG);
}

#[cfg(unix)]
#[test]
fn missing_cover_cache_rejects_symlinked_directories_and_files() {
    let fixture = Fixture::new();
    let root = fixture.0.data_dir.join("missing-coverartarchive");
    std::os::unix::fs::symlink(std::env::temp_dir(), &root).unwrap();
    assert!(cached(&fixture.0.data_dir, GROUP).is_err());
    std::fs::remove_file(&root).unwrap();
    std::fs::create_dir_all(root.join(GROUP)).unwrap();
    std::os::unix::fs::symlink(
        store::catalog_path(&fixture.0.data_dir),
        root.join(GROUP).join("cover.png"),
    )
    .unwrap();
    assert!(cached(&fixture.0.data_dir, GROUP).is_err());
}
