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
        fn image(&mut self, url: &str) -> Result<Vec<u8>, String> {
            self.requested.push(url.into());
            Ok(include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec())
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
        fn image(&mut self, _: &str) -> Result<Vec<u8>, String> {
            assert!(
                self.valid,
                "malformed classification cannot start an image transfer"
            );
            self.images += 1;
            Ok(include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec())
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
    fn image(&mut self, url: &str) -> Result<Vec<u8>, String> {
        assert!(url.starts_with("https://"));
        self.calls += 1;
        Ok(self.bytes.to_vec())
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
        fn direct_front(&mut self, _: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(Some(
                include_bytes!("../../aede-core/tests/fixtures/images/rgba.png").to_vec(),
            ))
        }
        fn index(&mut self, _: &str) -> Result<Option<Json>, String> {
            panic!("the index must not be needed")
        }
        fn image(&mut self, _: &str) -> Result<Vec<u8>, String> {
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
