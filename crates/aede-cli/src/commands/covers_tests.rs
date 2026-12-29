//! What the cover pass asks about, and what it refuses to write.
//!
//! Declared in `covers.rs` with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.

use super::*;
use aede_core::json::Json;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::sources::{Confidence, Sources};
use aede_core::tags::RawTags;

use super::super::fetch_test_capture as capture;

/// A transport answering JSON from canned text and bytes from canned buffers.
struct Canned {
    answers: Vec<Result<String, Refusal>>,
    bytes: Vec<Result<Vec<u8>, Refusal>>,
    asked: Vec<String>,
}

impl Canned {
    fn new(answers: Vec<Result<String, Refusal>>, bytes: Vec<Result<Vec<u8>, Refusal>>) -> Canned {
        Canned {
            answers,
            bytes,
            asked: Vec::new(),
        }
    }
}

impl Ask for Canned {
    fn get_json(&mut self, url: &str) -> Result<Json, Refusal> {
        self.asked.push(url.to_string());
        if self.answers.is_empty() {
            return Err(Refusal::Failed("nothing canned for this".to_string()));
        }
        match self.answers.remove(0) {
            Ok(text) => Ok(aede_core::json::parse(&text).expect("valid fixture")),
            Err(why) => Err(why),
        }
    }

    fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
        self.asked.push(url.to_string());
        if self.bytes.is_empty() {
            return Err(Refusal::Failed("nothing canned for this".to_string()));
        }
        self.bytes.remove(0)
    }
}

/// A real JPEG shared with the core image-validation tests.
const JPEG: &[u8] = include_bytes!("../../../aede-core/tests/fixtures/images/baseline.jpg");

const INDEX: &str = r#"{"images":[{"front":true,"approved":true,
    "image":"https://coverartarchive.org/x/1.jpg",
    "thumbnails":{"500":"https://coverartarchive.org/x/1-500.jpg",
                  "1200":"https://coverartarchive.org/x/1-1200.jpg"}}]}"#;

/// The test that owns this folder, for a name no other test can produce.
///
/// **Both halves are needed, and each was learnt the hard way.** Naming a
/// folder by the argument alone works only while no two tests pass the same
/// word — a rule nothing enforces and no grep can check, because a helper
/// called from three tests spells the word once: three of them shared a folder,
/// each deleting it as it started, and the race passed on Linux and failed on
/// macOS. Naming it by the test alone then broke the opposite case within a
/// single test, where two sandboxes are two folders on purpose. So the name is
/// the test **and** the argument: unique across tests however they arrive here,
/// unique within one, and the same on the next run, so a re-run still clears
/// what the last one left.
fn owner() -> String {
    std::thread::current()
        .name()
        .map(|name| name.replace("::", "_"))
        .unwrap_or_else(|| "main".to_string())
}

fn sandbox(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aede_covers_{}_{name}", owner()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("music/Miles Davis/Kind of Blue")).expect("a folder");
    dir
}

/// A one-album library rooted in `dir`, so the folder really exists on disk.
fn library(dir: &std::path::Path, embedded: bool, beside: Option<&str>) -> Catalog {
    let folder = dir.join("music/Miles Davis/Kind of Blue");
    if let Some(name) = beside {
        std::fs::write(folder.join(name), JPEG).expect("the scanned sidecar exists");
    }
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    tags.insert(
        "musicbrainz_albumid",
        "59211ea4-1111-4111-8111-111111111111",
    );
    tags.has_embedded_art = embedded;
    build(
        vec![ScannedFile {
            path: folder.join("01.flac").to_string_lossy().to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: beside.map(|name| folder.join(name).to_string_lossy().to_string()),
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![dir.join("music").to_string_lossy().to_string()],
        1,
        &[],
    )
}

/// The options a pass reads, as `fetch` gathers them.
fn asked(size: Size, images: bool, dry_run: bool) -> crate::commands::fetch::Asked<'static> {
    crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names: &[],
        again: false,
        dry_run,
        size,
        images,
        fanart: Default::default(),
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
        langs: vec!["en".to_string()],
        size_requested: false,
    }
}

fn cover_in(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join("music/Miles Davis/Kind of Blue/cover.jpg")
}

#[test]
fn m1_audit_cover_lookup_uses_a_valid_group_when_the_edition_selector_is_unusable() {
    let group = "11111111-1111-4111-8111-111111111111";
    for invalid in ["../release-group?query=another", "truncated-edition", ""] {
        let dir = sandbox("invalid_edition_valid_group");
        let mut catalog = library(&dir, false, None);
        catalog.releases[0].mbid = Some(invalid.into());
        catalog.releases[0].release_group_mbid = Some(group.into());
        let mut held = Sources::default();
        let surveyed = survey(
            &catalog,
            &held,
            &[],
            &super::super::fetch::EVERYTHING,
            false,
            false,
            false,
        );
        assert_eq!(surveyed.targets.len(), 1);
        assert_eq!(surveyed.targets[0].url, coverart::index_url(group));
        let path = sources::sources_path(&dir);
        let mut transport = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
        run(
            &catalog,
            &mut transport,
            &[],
            &mut held,
            &path,
            &asked(Size::Thumbnail(1200), false, false),
        )
        .unwrap();
        assert_eq!(transport.asked.first(), Some(&coverart::index_url(group)));
        assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
        let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        assert_eq!(
            held.get(&entity, coverart::SOURCE)
                .unwrap()
                .source_id
                .as_deref(),
            Some(coverart::index_url(group).as_str())
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn cover_lookup_can_use_the_group_from_the_catalogue_graph() {
    let dir = sandbox("cover_graph_group");
    let mut catalog = library(&dir, false, None);
    let group = "abcdef01-2345-4678-9abc-abcdef012345";
    catalog.releases[0].mbid = None;
    catalog.releases[0].release_group_mbid = Some("unreadable group tag".into());
    catalog.releases[0].release_group_id = Some(0);
    catalog.release_groups.push(aede_core::model::ReleaseGroup {
        id: 0,
        title: "Kind of Blue".into(),
        key: "kind of blue".into(),
        mbid: group.into(),
        release_ids: vec![0],
    });
    let targets = targets(&catalog, &Sources::default());
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].index_url(), coverart::index_url(group));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_cover_accepts_one_trusted_former_disc_answer_but_refuses_ambiguous_evidence() {
    let dir = sandbox("cover_former_disc");
    let mut catalog = library(&dir, false, None);
    catalog.releases[0].mbid = None;
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let edition = "abcdef01-2345-4678-9abc-abcdef012345";
    let record = SourceRecord {
        key: format!("{}/Disc 1", entity.key),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(edition.into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            edition_mbid: Some(edition.into()),
            ..Default::default()
        }),
    };
    let mut held = Sources::default();
    held.set(record.clone());
    let selected = targets(&catalog, &held);
    assert_eq!(selected.len(), 1);
    assert_eq!(
        selected[0].index_url(),
        coverart::release_index_url(edition)
    );

    let competing = "22222222-2222-4222-8222-222222222222";
    held.set(SourceRecord {
        key: format!("{}/Disc 2", entity.key),
        source_id: Some(competing.into()),
        facts: Facts::Release(ReleaseFacts {
            edition_mbid: Some(competing.into()),
            ..Default::default()
        }),
        ..record
    });
    assert!(targets(&catalog, &held).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn m1_audit_unusable_cover_selectors_do_not_create_completed_absences_or_replace_receipts() {
    for origin in ["local", "retained-group", "retained-edition"] {
        for again in [false, true] {
            let dir = sandbox(&format!("invalid_cover_selector_{origin}_{again}"));
            let mut catalog = library(&dir, false, None);
            let invalid = "../another-entity?query=unexpected";
            catalog.releases[0].mbid = (origin == "local").then(|| invalid.into());
            catalog.releases[0].release_group_mbid =
                (origin == "local").then(|| "invalid-group".into());
            let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
            let mut held = Sources::default();
            if origin != "local" {
                held.set(SourceRecord {
                    key: entity.key.clone(),
                    source: sources::MUSICBRAINZ.into(),
                    source_id: Some(invalid.into()),
                    fetched_at: 1,
                    confidence: Confidence::matched(90),
                    facts: Facts::Release(ReleaseFacts {
                        edition_mbid: (origin == "retained-edition").then(|| invalid.into()),
                        ..Default::default()
                    }),
                });
                held.set_review(sources::SourceReview {
                    entity: entity.clone(),
                    source: sources::MUSICBRAINZ.into(),
                    source_id: Some(invalid.into()),
                    decision: sources::ReviewDecision::Accepted,
                    reviewed_at: 2,
                });
            }
            if again {
                let old_lookup = coverart::index_url("22222222-2222-4222-8222-222222222222");
                held.set(SourceRecord {
                    key: entity.key.clone(),
                    source: coverart::SOURCE.into(),
                    source_id: Some(old_lookup.clone()),
                    fetched_at: 3,
                    confidence: Confidence::Identified,
                    facts: Facts::Release(ReleaseFacts {
                        cover_art: Some("https://retained.example/prior-cover.jpg".into()),
                        ..Default::default()
                    }),
                });
                held.set_review(sources::SourceReview {
                    entity: entity.clone(),
                    source: coverart::SOURCE.into(),
                    source_id: Some(old_lookup),
                    decision: sources::ReviewDecision::Rejected,
                    reviewed_at: 4,
                });
            }
            let path = sources::sources_path(&dir);
            sources::save(&held, &path).unwrap();
            let before = held.clone();
            let bytes = std::fs::read(&path).unwrap();
            let surveyed = survey(
                &catalog,
                &held,
                &[],
                &super::super::fetch::EVERYTHING,
                false,
                again,
                false,
            );
            assert!(surveyed.targets.is_empty(), "{origin}, full={again}");
            assert_eq!(surveyed.unidentified, 1);
            let mut options = asked(Size::Thumbnail(1200), false, false);
            options.again = again;
            let mut transport = Canned::new(vec![Err(Refusal::Missing)], Vec::new());
            run(&catalog, &mut transport, &[], &mut held, &path, &options).unwrap();
            assert!(transport.asked.is_empty());
            assert_eq!(held, before);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            assert!(!cover_in(&dir).exists());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn m1_audit_cover_rejections_do_not_block_permitted_booklets_or_revive_the_front() {
    for missing in [false, true] {
        assert_archive_family_review_is_respected(coverart::SOURCE, missing, "matching");
    }
}

#[test]
fn m1_audit_booklet_rejections_are_not_bypassed_by_a_permitted_front_download() {
    for missing in [false, true] {
        assert_archive_family_review_is_respected(ARTWORK_SOURCE, missing, "matching");
    }
}

#[test]
fn m1_audit_archive_reviews_for_an_incoming_query_apply_without_a_matching_receipt() {
    for source in [coverart::SOURCE, ARTWORK_SOURCE] {
        for receipt in ["different", "missing"] {
            assert_archive_family_review_is_respected(source, false, receipt);
        }
    }
}

fn assert_archive_family_review_is_respected(blocked_source: &str, missing: bool, receipt: &str) {
    let edition = "59211ea4-1111-4111-8111-111111111111";
    for scope in ["same", "changed-id", "changed-namespace"] {
        for mode in ["ordinary", "size", "full"] {
            let again = mode == "full";
            for images in [false, true] {
                if blocked_source == ARTWORK_SOURCE && !images {
                    continue;
                }
                let dir = sandbox("reviewed_archive_family");
                let catalog = library(&dir, false, None);
                let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
                let current = coverart::release_index_url(edition);
                let prior = match scope {
                    "same" => coverart::release_index_url(&edition.to_uppercase()),
                    "changed-id" => {
                        coverart::release_index_url("33333333-3333-4333-8333-333333333333")
                    }
                    _ => coverart::index_url(edition),
                };
                let mut held = Sources::default();
                if receipt != "missing" {
                    held.set(SourceRecord {
                        key: entity.key.clone(),
                        source: blocked_source.into(),
                        source_id: Some(if receipt == "different" {
                            coverart::release_index_url("44444444-4444-4444-8444-444444444444")
                        } else {
                            prior.clone()
                        }),
                        fetched_at: 1,
                        confidence: Confidence::matched(90),
                        facts: Facts::Release(ReleaseFacts {
                            cover_art: (blocked_source == coverart::SOURCE)
                                .then(|| "https://retained.example/prior-front.jpg".into()),
                            ..Default::default()
                        }),
                    });
                }
                held.set_review(sources::SourceReview {
                    entity: entity.clone(),
                    source: blocked_source.into(),
                    source_id: Some(prior),
                    decision: sources::ReviewDecision::Rejected,
                    reviewed_at: 2,
                });
                let path = sources::sources_path(&dir);
                sources::save(&held, &path).unwrap();
                let before = held.clone();
                let bytes = std::fs::read(&path).unwrap();
                let blocked = scope == "same" && !again;
                let front_allowed = !(blocked && blocked_source == coverart::SOURCE);
                let extras_allowed = images && !(blocked && blocked_source == ARTWORK_SOURCE);
                let mut options = asked(Size::Thumbnail(1200), images, false);
                options.again = again;
                options.size_requested = mode == "size";
                let mut transport = Canned::new(
                    vec![if missing {
                        Err(Refusal::Missing)
                    } else {
                        Ok(INDEX_ALL.into())
                    }],
                    vec![Ok(JPEG.to_vec()); 4],
                );
                run(&catalog, &mut transport, &[], &mut held, &path, &options).unwrap();
                assert_eq!(
                    cover_in(&dir).is_file(),
                    front_allowed && !missing,
                    "{blocked_source}, {scope}, full={again}, images={images}"
                );
                let album = std::path::Path::new(&catalog.releases[0].folder);
                let extras = coverart::extras_in(album);
                assert_eq!(
                    extras.join("back.jpg").is_file(),
                    extras_allowed && !missing
                );
                assert_eq!(
                    extras.join("booklet-01.jpg").is_file(),
                    extras_allowed && !missing
                );
                assert_eq!(
                    extras.join("booklet-02.jpg").is_file(),
                    extras_allowed && !missing
                );
                let mut expected = Vec::new();
                if front_allowed || extras_allowed {
                    expected.push(current);
                    if extras_allowed && !missing {
                        expected.extend(
                            [
                                "https://x/2-1200.jpg",
                                "https://x/3-1200.jpg",
                                "https://x/4-1200.jpg",
                            ]
                            .into_iter()
                            .map(str::to_string),
                        );
                    }
                    if front_allowed && !missing {
                        expected.push("https://x/1-1200.jpg".into());
                    }
                }
                assert_eq!(transport.asked, expected);
                if blocked {
                    assert_eq!(
                        held.get(&entity, blocked_source),
                        before.get(&entity, blocked_source)
                    );
                    assert_eq!(held.reviews, before.reviews);
                    if !front_allowed && !extras_allowed {
                        assert_eq!(held, before);
                        assert_eq!(std::fs::read(&path).unwrap(), bytes);
                    }
                } else if scope == "same" {
                    assert_eq!(
                        held.reviews, before.reviews,
                        "full retains the existing review"
                    );
                } else {
                    assert!(
                        held.review_for(held.get(&entity, blocked_source).unwrap())
                            .is_none(),
                        "a different archive query cannot inherit this rejection"
                    );
                }
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }
}

#[test]
fn m1_audit_completed_archive_extras_remain_permitted_when_a_front_lookup_supplies_the_index() {
    let dir = sandbox("permitted_completed_extras");
    let catalog = library(&dir, false, None);
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let url = coverart::release_index_url("59211ea4-1111-4111-8111-111111111111");
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: entity.key,
        source: ARTWORK_SOURCE.into(),
        source_id: Some(url.clone()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(Default::default()),
    });
    let mut transport = Canned::new(vec![Ok(INDEX_ALL.into())], vec![Ok(JPEG.to_vec()); 4]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut held,
        &sources::sources_path(&dir),
        &asked(DEFAULT_SIZE, true, false),
    )
    .unwrap();
    assert_eq!(
        transport.asked,
        [
            url,
            "https://x/2-1200.jpg".into(),
            "https://x/3-1200.jpg".into(),
            "https://x/4-1200.jpg".into(),
            "https://x/1-1200.jpg".into()
        ]
    );
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
    let folder = coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
    for file in ["back.jpg", "booklet-01.jpg", "booklet-02.jpg"] {
        assert_eq!(std::fs::read(folder.join(file)).unwrap(), JPEG);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn m1_audit_archive_thumbnail_fallbacks_cannot_be_filed_as_missing_fronts_or_booklets() {
    for size in [Size::Original, Size::Thumbnail(1200)] {
        let dir = sandbox("supported_thumbnail_fallback");
        let catalog = library(&dir, false, None);
        let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        let mut held = Sources::default();
        let path = sources::sources_path(&dir);
        let mut transport = Canned::new(vec![Ok(r#"{"images":[
            {"front":true,"approved":true,"image":null,"thumbnails":{"500":"https://example.test/front-500.jpg"}},
            {"types":["Booklet"],"thumbnails":{"250":"https://example.test/booklet-250.jpg"}}
        ]}"#.into())], vec![Ok(JPEG.to_vec()); 2]);
        run(
            &catalog,
            &mut transport,
            &[],
            &mut held,
            &path,
            &asked(size, true, false),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(cover_in(&dir)).expect("the archive supplied a real front"),
            JPEG
        );
        let folder = coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
        let booklet = folder.join(coverart::image_name(coverart::Kind::Booklet, "jpg", 0, 1));
        assert_eq!(
            std::fs::read(booklet).expect("the supported booklet is not an absence"),
            JPEG
        );
        assert_eq!(
            transport.asked,
            [
                coverart::release_index_url("59211ea4-1111-4111-8111-111111111111"),
                "https://example.test/booklet-250.jpg".into(),
                "https://example.test/front-500.jpg".into()
            ]
        );
        assert!(
            matches!(&held.get(&entity, coverart::SOURCE).unwrap().facts, Facts::Release(facts) if facts.cover_art.as_deref() == Some("https://example.test/front-500.jpg"))
        );
        let bytes = std::fs::read(&path).unwrap();
        let mut repeated = Canned::new(vec![], vec![]);
        run(
            &catalog,
            &mut repeated,
            &[],
            &mut held,
            &path,
            &asked(size, true, false),
        )
        .unwrap();
        assert!(
            repeated.asked.is_empty(),
            "published files and completed extras are reused"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn an_album_that_already_has_a_cover_is_never_asked_about() {
    // The promise of the whole command, and the catalog answers it offline:
    // an image inside the files, or one beside them, and nothing happens.
    let dir = sandbox("has_one");
    assert_eq!(
        waiting(&library(&dir, false, None), &Sources::default()),
        1,
        "no cover anywhere, so there is something to look for"
    );
    assert_eq!(
        waiting(&library(&dir, true, None), &Sources::default()),
        0,
        "the image is inside the files"
    );
    assert_eq!(
        waiting(
            &library(&dir, false, Some("cover.jpg")),
            &Sources::default()
        ),
        0,
        "and here it sits beside them"
    );
}

#[test]
fn what_was_left_alone_is_counted_by_reason_and_not_by_one_word() {
    // The defect this pins: one sentence for four states. A reader who
    // deleted a cover to see what would happen was told "every album already
    // has a cover, or none has been identified yet" — and had no way to learn
    // that the image was inside the files all along.
    let dir = sandbox("survey");

    let inside = survey(
        &library(&dir, true, None),
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert_eq!((inside.embedded, inside.beside), (1, 0));
    assert!(inside.targets.is_empty());

    let alongside = survey(
        &library(&dir, false, Some("cover.jpg")),
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert_eq!((alongside.embedded, alongside.beside), (0, 1));

    // No cover and nothing naming it: a different state again, and the one
    // whose answer is "run fetch first".
    let folder = dir.join("music/Miles Davis/Kind of Blue");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    let unknown = build(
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
    let nameless = survey(
        &unknown,
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert_eq!(nameless.unidentified, 1);
    assert_eq!(
        (nameless.embedded, nameless.beside, nameless.asked),
        (0, 0, 0)
    );

    // And asked-already is the fourth, which is why a second run is quiet.
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).expect("a release");
    layer.set(SourceRecord {
        key: entity.key,
        source: coverart::SOURCE.to_string(),
        source_id: Some(coverart::release_index_url(
            "59211ea4-1111-4111-8111-111111111111",
        )),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts::default()),
    });
    let again = survey(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert_eq!(again.asked, 1);
    assert!(again.targets.is_empty());
}

#[test]
fn an_album_whose_artwork_is_inside_its_files_is_told_where_to_go() {
    // `aede extract` was in the help and in the README and still could not be
    // found, because it was named nowhere near the moment somebody needs it:
    // delete a cover, run this, be told the image is inside the files, and
    // that is the end of the road. A command named only where nobody is
    // looking is a command nobody has.
    //
    // For one release this command ran the extraction itself instead. That was
    // reverted: two commands that both wrote, one of them not named for it,
    // cost more to hold in the head than the duplicated request it saved.
    let dir = sandbox("handover");
    let inside = survey(
        &library(&dir, true, None),
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    let lines = reasons(&inside);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("aede extract"),
        "the way forward is named on the line that gives up: {}",
        lines[0]
    );
    // And the count leads the sentence, so the verb follows it.
    assert!(lines[0].starts_with("1 album carries"), "{}", lines[0]);

    let two = library(&dir, true, None);
    let mut both = survey(
        &two,
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    both.embedded = 2;
    assert!(reasons(&both)[0].starts_with("2 albums carry"));
}

#[test]
fn a_cover_deleted_since_it_was_fetched_comes_back_from_the_stored_address() {
    // What sent a reader looking for `sources --forget`: they deleted a cover,
    // ran this, and were told the album had been asked about already. It had —
    // and the answer, an address, was sitting in the layer. A question that
    // was answered with a picture is not finished while the picture is gone.
    let dir = sandbox("again");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).expect("a release");
    layer.set(SourceRecord {
        key: entity.key,
        source: coverart::SOURCE.to_string(),
        source_id: Some(coverart::release_index_url(
            "59211ea4-1111-4111-8111-111111111111",
        )),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            cover_art: Some("https://coverartarchive.org/x/1-1200.jpg".to_string()),
            ..Default::default()
        }),
    });

    let survey = survey(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert_eq!(survey.asked, 0, "not a finished question");
    assert_eq!(survey.targets.len(), 1);
    assert!(survey.targets[0].known, "the address is the image");

    let mut transport = Canned::new(vec![], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .expect("the pass ran");

    assert_eq!(
        transport.asked,
        vec!["https://coverartarchive.org/x/1-1200.jpg"],
        "one request, and no index: the service is asked nothing it has \
         already answered"
    );
    assert_eq!(
        std::fs::read(cover_in(&dir)).expect("a cover on disk"),
        JPEG
    );
}

#[test]
fn a_missing_cached_cover_address_reopens_its_index_without_losing_valid_evidence() {
    let expired = "https://coverartarchive.org/x/retired.jpg";
    let replacement = "https://coverartarchive.org/x/1-1200.jpg";
    for (mode, index, bytes, written, expected_address) in [
        (
            "recovered",
            INDEX,
            Some(Ok(JPEG.to_vec())),
            true,
            replacement,
        ),
        (
            "retry_replacement",
            INDEX,
            Some(Err(Refusal::Failed("transfer interrupted".into()))),
            false,
            replacement,
        ),
        (
            "unreadable_index",
            r#"{"images":null}"#,
            None,
            false,
            expired,
        ),
    ] {
        let dir = sandbox(mode);
        let catalog = library(&dir, false, None);
        let mut held = Sources::default();
        let target = targets(&catalog, &held).remove(0);
        store(&mut held, &target, Some(expired.into()));
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut transport = Canned::new(
            vec![Ok(index.into())],
            std::iter::once(Err(Refusal::Missing))
                .chain(bytes)
                .collect(),
        );
        run(
            &catalog,
            &mut transport,
            &[],
            &mut held,
            &path,
            &asked(Size::Thumbnail(1200), false, false),
        )
        .unwrap();

        let mut expected = vec![expired.to_string(), target.url.clone()];
        if expected_address == replacement {
            expected.push(replacement.into());
        } else {
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        assert_eq!(transport.asked, expected, "{mode}");
        let saved = sources::load_all(&path).unwrap().unwrap();
        let record = saved.get(&target.entity, coverart::SOURCE).unwrap();
        assert_eq!(record.source_id.as_deref(), Some(target.url.as_str()));
        let Facts::Release(facts) = &record.facts else {
            panic!("expected release facts")
        };
        assert_eq!(facts.cover_art.as_deref(), Some(expected_address));
        assert_eq!(cover_in(&dir).exists(), written, "{mode}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_missing_or_invalid_thumbnail_uses_another_size_of_the_same_front() {
    let thumbnail = "https://coverartarchive.org/x/1-1200.jpg";
    let original = "https://coverartarchive.org/x/1.jpg";
    for (cached, failure) in [
        (false, Err(Refusal::Missing)),
        (true, Err(Refusal::Missing)),
        (false, Ok(b"unreadable image".to_vec())),
        (true, Ok(b"unreadable image".to_vec())),
        (false, Err(Refusal::UnavailableImage("HTTP 410".into()))),
        (true, Err(Refusal::UnavailableImage("too large".into()))),
    ] {
        let dir = sandbox(if cached {
            "cached_thumbnail"
        } else {
            "fresh_thumbnail"
        });
        let catalog = library(&dir, false, None);
        let path = sources::sources_path(&dir);
        let mut layer = Sources::default();
        let target = targets(&catalog, &layer).remove(0);
        if cached {
            store(&mut layer, &target, Some(thumbnail.into()));
        }
        let mut transport = Canned::new(vec![Ok(INDEX.into())], vec![failure, Ok(JPEG.to_vec())]);
        run(
            &catalog,
            &mut transport,
            &[],
            &mut layer,
            &path,
            &asked(DEFAULT_SIZE, false, false),
        )
        .unwrap();

        let index = target.index_url();
        let expected = if cached {
            [thumbnail, index, original]
        } else {
            [index, thumbnail, original]
        };
        assert_eq!(transport.asked, expected);
        assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
        let saved = sources::load_all(&path).unwrap().unwrap();
        assert!(matches!(
            &saved.get(&target.entity, coverart::SOURCE).unwrap().facts,
            Facts::Release(facts) if facts.cover_art.as_deref() == Some(original)
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn an_unusable_booklet_thumbnail_falls_back_to_the_original_at_the_same_position() {
    let thumb = "https://example.test/booklet-1200.jpg";
    let original = "https://example.test/booklet.jpg";
    let index = aede_core::json::parse(&format!(
        r#"{{"images":[{{"types":["Booklet"],"image":"{original}",
                          "thumbnails":{{"1200":"{thumb}"}}}}]}}"#
    ))
    .unwrap();
    for thumbnail in [
        Ok(b"unreadable image".to_vec()),
        Err(Refusal::UnavailableImage("too large".into())),
    ] {
        let dir = sandbox("invalid_booklet_thumbnail");
        let folder = coverart::extras_in(&dir);
        let missing = missing_extras(&index, Size::Thumbnail(1200), &folder);
        let mut transport = Canned::new(vec![], vec![thumbnail, Ok(JPEG.to_vec())]);
        let mut written = 0;
        download_others(&mut transport, &[], &missing, &folder, &mut written).unwrap();
        assert_eq!(transport.asked, [thumb, original]);
        assert_eq!(written, 1);
        assert_eq!(std::fs::read(folder.join("booklet.jpg")).unwrap(), JPEG);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_second_archive_front_is_used_when_all_addresses_for_the_preferred_front_fail() {
    let dir = sandbox("alternate_archive_front");
    let catalog = library(&dir, false, None);
    let path = sources::sources_path(&dir);
    let mut held = Sources::default();
    let target = targets(&catalog, &held).remove(0);
    let indexed = r#"{"images":[
        {"front":true,"image":"https://example.test/alternate.jpg",
         "thumbnails":{"1200":"https://example.test/first-1200.jpg"}},
        {"front":true,"approved":true,"image":"https://example.test/first.jpg",
         "thumbnails":{"1200":"https://example.test/first-1200.jpg"}},
        {"types":["Back"],"image":"https://example.test/back.jpg"}
    ]}"#;
    let mut transport = Canned::new(
        vec![Ok(indexed.into())],
        vec![
            Err(Refusal::Missing),
            Ok(b"unreadable original".to_vec()),
            Ok(JPEG.to_vec()),
        ],
    );
    run(
        &catalog,
        &mut transport,
        &[],
        &mut held,
        &path,
        &asked(DEFAULT_SIZE, false, false),
    )
    .unwrap();
    assert_eq!(
        transport.asked,
        [
            target.index_url(),
            "https://example.test/first-1200.jpg",
            "https://example.test/first.jpg",
            "https://example.test/alternate.jpg",
        ]
    );
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
    assert!(matches!(
        &held.get(&target.entity, coverart::SOURCE).unwrap().facts,
        Facts::Release(facts) if facts.cover_art.as_deref() == Some("https://example.test/alternate.jpg")
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unreachable_new_front_is_retried_after_the_first_attempt() {
    let dir = sandbox("retry_new_front");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(
        vec![Ok(INDEX.into()), Ok(INDEX.into())],
        vec![
            Err(Refusal::Unreachable("connection lost".into())),
            Ok(JPEG.to_vec()),
        ],
    );
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(DEFAULT_SIZE, false, false),
    )
    .unwrap();
    assert_eq!(transport.asked.len(), 4);
    assert_eq!(transport.asked[..2], transport.asked[2..]);
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_album_the_archive_had_nothing_for_stays_a_finished_question() {
    // The other half of the same rule. Without it, every album with no artwork
    // anywhere would be asked about on every single run for ever.
    let dir = sandbox("nothing_finished");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).expect("a release");
    layer.set(SourceRecord {
        key: entity.key,
        source: coverart::SOURCE.to_string(),
        source_id: Some(coverart::release_index_url(
            "59211ea4-1111-4111-8111-111111111111",
        )),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts::default()),
    });
    let survey = survey(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert_eq!((survey.asked, survey.targets.len()), (1, 0));
}

#[test]
fn a_changed_cover_identity_reopens_front_and_extras_in_the_exact_namespace() {
    let old = "11111111-1111-4111-8111-111111111111";
    let new = "22222222-2222-4222-8222-222222222222";
    for (case, was_edition, is_edition, next) in [
        ("edition", true, true, new),
        ("group", false, false, new),
        ("namespace", false, true, old),
    ] {
        for answer in ["missing", "front", "extras"] {
            let dir = sandbox(&format!("changed_identity_{case}_{answer}"));
            let mut catalog = library(&dir, false, None);
            catalog.releases[0].mbid = was_edition.then(|| old.into());
            catalog.releases[0].release_group_mbid = (!was_edition).then(|| old.into());
            let mut layer = Sources::default();
            let path = sources::sources_path(&dir);
            let options = asked(Size::Thumbnail(1200), answer == "extras", false);
            let mut first = Canned::new(
                vec![if answer == "front" {
                    Ok(INDEX.into())
                } else {
                    Err(Refusal::Missing)
                }],
                if answer == "front" {
                    vec![Ok(JPEG.to_vec())]
                } else {
                    Vec::new()
                },
            );
            run(&catalog, &mut first, &[], &mut layer, &path, &options).unwrap();
            if answer == "front" {
                std::fs::remove_file(cover_in(&dir)).unwrap();
            }
            layer = sources::load_all(&path).unwrap().unwrap();
            catalog.releases[0].mbid = is_edition.then(|| next.into());
            catalog.releases[0].release_group_mbid = (!is_edition).then(|| next.into());
            let expected = if is_edition {
                coverart::release_index_url(next)
            } else {
                coverart::index_url(next)
            };
            let mut second = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
            run(&catalog, &mut second, &[], &mut layer, &path, &options).unwrap();
            assert_eq!(second.asked.first(), Some(&expected), "{case}, {answer}");
            assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
            let mut repeated = Canned::new(Vec::new(), Vec::new());
            layer = sources::load_all(&path).unwrap().unwrap();
            run(&catalog, &mut repeated, &[], &mut layer, &path, &options).unwrap();
            assert!(
                repeated.asked.is_empty(),
                "the corrected identity is cached: {case}, {answer}"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn legacy_cover_receipts_are_confirmed_once_without_losing_them_on_failure() {
    for image in [false, true] {
        for extras in [false, true] {
            let dir = sandbox(&format!("legacy_receipt_{image}_{extras}"));
            let catalog = library(&dir, false, None);
            let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
            let mut layer = Sources::default();
            layer.set(SourceRecord {
                key: entity.key.clone(),
                source: coverart::SOURCE.into(),
                source_id: None,
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Release(ReleaseFacts {
                    cover_art: image.then(|| "https://retained.example/legacy.jpg".into()),
                    ..Default::default()
                }),
            });
            if extras {
                layer.set(SourceRecord {
                    key: entity.key.clone(),
                    source: ARTWORK_SOURCE.into(),
                    source_id: None,
                    fetched_at: 1,
                    confidence: Confidence::Identified,
                    facts: Facts::Release(Default::default()),
                });
            }
            let path = sources::sources_path(&dir);
            sources::save(&layer, &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let options = asked(Size::Thumbnail(1200), extras, false);
            let index = coverart::release_index_url("59211ea4-1111-4111-8111-111111111111");
            let mut unavailable = Canned::new(
                vec![Err(Refusal::Failed("fixture unavailable".into()))],
                Vec::new(),
            );
            run(&catalog, &mut unavailable, &[], &mut layer, &path, &options).unwrap();
            assert_eq!(unavailable.asked.as_slice(), std::slice::from_ref(&index));
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "a failed confirmation preserves legacy evidence"
            );
            layer = sources::load_all(&path).unwrap().unwrap();
            let mut retry = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
            run(&catalog, &mut retry, &[], &mut layer, &path, &options).unwrap();
            assert_eq!(
                retry.asked,
                [
                    index.clone(),
                    "https://coverartarchive.org/x/1-1200.jpg".into()
                ]
            );
            layer = sources::load_all(&path).unwrap().unwrap();
            assert_eq!(
                layer
                    .get(&entity, coverart::SOURCE)
                    .unwrap()
                    .source_id
                    .as_deref(),
                Some(index.as_str())
            );
            if extras {
                assert_eq!(
                    layer
                        .get(&entity, ARTWORK_SOURCE)
                        .unwrap()
                        .source_id
                        .as_deref(),
                    Some(index.as_str())
                );
            }
            let mut completed = Canned::new(Vec::new(), Vec::new());
            run(&catalog, &mut completed, &[], &mut layer, &path, &options).unwrap();
            assert!(
                completed.asked.is_empty(),
                "a confirmed receipt does not repeat metadata requests"
            );
            std::fs::remove_file(cover_in(&dir)).unwrap();
            let mut recovery = Canned::new(Vec::new(), vec![Ok(JPEG.to_vec())]);
            run(&catalog, &mut recovery, &[], &mut layer, &path, &options).unwrap();
            assert_eq!(recovery.asked, ["https://coverartarchive.org/x/1-1200.jpg"]);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn the_index_is_asked_first_and_the_image_second() {
    let dir = sandbox("walk");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![Ok(INDEX.to_string())], vec![Ok(JPEG.to_vec())]);

    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .expect("the pass ran");

    assert_eq!(
        transport.asked,
        vec![
            // The edition the shelf holds, not the one somebody thought
            // representative: a reissue often has other artwork.
            "https://coverartarchive.org/release/59211ea4-1111-4111-8111-111111111111",
            "https://coverartarchive.org/x/1-1200.jpg",
        ]
    );
    assert_eq!(
        std::fs::read(cover_in(&dir)).expect("a cover on disk"),
        JPEG,
        "written beside the music, under the name the scanner looks for first"
    );
}

#[test]
fn bytes_that_are_not_an_image_are_not_written() {
    // The guard that matters most here. A download that went wrong — an error
    // page, a redirect gone astray, a truncated transfer — arrives as bytes
    // like any other, and writing them as `cover.jpg` is silent corruption
    // that surfaces months later when something tries to display it.
    let dir = sandbox("not_an_image");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(
        vec![Ok(INDEX.to_string())],
        vec![Ok(b"<!DOCTYPE html><html>Not Found".to_vec())],
    );

    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .expect("a refusal is reported, not fatal");

    assert!(
        !cover_in(&dir).exists(),
        "nothing was written into the music folder"
    );
    assert!(
        layer.records.is_empty(),
        "and nothing was recorded either, so the next run tries again"
    );
}

#[test]
fn a_file_that_appeared_since_the_scan_is_left_alone() {
    // The catalog is a snapshot; the disk is not. This is the one moment in
    // the program where being out of date destroys something the user made.
    let dir = sandbox("race");
    let catalog = library(&dir, false, None);
    std::fs::write(cover_in(&dir), b"mine, chosen by hand").expect("a cover put there by hand");

    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![Ok(INDEX.to_string())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .expect("a refusal is reported, not fatal");

    assert_eq!(
        std::fs::read(cover_in(&dir)).expect("still there"),
        b"mine, chosen by hand",
        "what was already there is what is still there"
    );
}

#[test]
fn a_cover_created_during_transfer_counts_as_already_present() {
    struct AddsCover(std::path::PathBuf, Result<Vec<u8>, Refusal>);
    impl Ask for AddsCover {
        fn get_json(&mut self, _: &str) -> Result<Json, Refusal> {
            panic!("the cover address is already known")
        }

        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            std::fs::write(&self.0, JPEG).unwrap();
            self.1.clone()
        }
    }

    let dir = sandbox("cover_appears_during_transfer");
    let folder = dir.join("music/Miles Davis/Kind of Blue");
    let existing = folder.join("Folder.jpg");
    for (response, expected) in [
        (Ok(JPEG.to_vec()), Ok(false)),
        (Err(Refusal::Missing), Ok(false)),
        (Err(Refusal::TooManyRequests), Err(Refusal::TooManyRequests)),
    ] {
        let mut transport = AddsCover(existing.clone(), response);
        assert_eq!(
            download(
                &mut transport,
                &[],
                "https://coverartarchive.org/x/1.jpg",
                folder.to_str().unwrap()
            )
            .map_err(FrontFailure::into_refusal),
            expected
        );
        assert_eq!(std::fs::read(&existing).unwrap(), JPEG);
        assert!(!cover_in(&dir).exists());
        std::fs::remove_file(&existing).unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_record_with_no_artwork_is_recorded_so_it_is_not_asked_about_twice() {
    let dir = sandbox("nothing");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![Ok(r#"{"images":[]}"#.to_string())], vec![]);
    let path = sources::sources_path(&dir);

    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), false, false),
    )
    .expect("the pass ran");
    assert_eq!(transport.asked.len(), 1, "no image, so nothing downloaded");
    assert!(!cover_in(&dir).exists());
    assert_eq!(
        waiting(&catalog, &layer),
        0,
        "asked and answered — the next run costs nothing"
    );
}

#[test]
fn the_size_asked_for_is_the_one_downloaded_when_it_exists() {
    let dir = sandbox("size");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![Ok(INDEX.to_string())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(500), false, false),
    )
    .expect("the pass ran");
    assert_eq!(
        transport.asked[1],
        "https://coverartarchive.org/x/1-500.jpg"
    );

    // And the original, for a caller that asked for it.
    let dir = sandbox("size_original");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![Ok(INDEX.to_string())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Original, false, false),
    )
    .expect("the pass ran");
    assert_eq!(transport.asked[1], "https://coverartarchive.org/x/1.jpg");
}

#[test]
fn a_dry_run_asks_nothing_and_writes_nothing() {
    let dir = sandbox("dry");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![], vec![]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, true),
    )
    .expect("the pass ran");
    assert!(transport.asked.is_empty());
    assert!(!cover_in(&dir).exists());
    assert!(layer.records.is_empty());
}

#[test]
fn an_album_nothing_has_identified_cannot_be_asked_about() {
    let dir = sandbox("unknown");
    let folder = dir.join("music/Miles Davis/Kind of Blue");
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    let catalog = build(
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
    assert_eq!(
        waiting(&catalog, &Sources::default()),
        0,
        "no identifier in the tags and nothing fetched: no question to ask"
    );

    // Once MusicBrainz has answered about the album, the group identifier is
    // the way in.
    let mut layer = Sources::default();
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).expect("a release");
    layer.set(SourceRecord {
        key: entity.key,
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("c9fdb94c-2222-4222-8222-222222222222".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts::default()),
    });
    assert_eq!(waiting(&catalog, &layer), 1);
    assert_eq!(
        targets(&catalog, &layer)[0].url,
        "https://coverartarchive.org/release-group/c9fdb94c-2222-4222-8222-222222222222"
    );
}

/// An index with a front, a back and two booklet pages: what `--images` is for.
const INDEX_ALL: &str = r#"{"images":[
    {"front":true,"approved":true,"image":"https://x/1.jpg",
     "thumbnails":{"1200":"https://x/1-1200.jpg"}},
    {"types":["Back"],"image":"https://x/2.jpg",
     "thumbnails":{"1200":"https://x/2-1200.jpg"}},
    {"types":["Booklet"],"image":"https://x/3.jpg",
     "thumbnails":{"1200":"https://x/3-1200.jpg"}},
    {"types":["Booklet"],"image":"https://x/4.jpg",
     "thumbnails":{"1200":"https://x/4-1200.jpg"}}]}"#;

#[test]
fn a_full_cover_run_rechecks_a_previous_negative_answer() {
    let dir = sandbox("full_negative");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let target = targets(&catalog, &layer).remove(0);
    store(&mut layer, &target, None);
    let mut transport = Canned::new(vec![Ok(INDEX.to_string())], vec![Ok(JPEG.to_vec())]);
    let mut options = asked(Size::Thumbnail(1200), false, false);
    options.again = true;
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &options,
    )
    .unwrap();
    assert_eq!(
        transport.asked.len(),
        2,
        "--full must ask again after a previous miss"
    );
    assert!(cover_in(&dir).is_file());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_full_cover_answer_that_fails_download_does_not_keep_an_old_negative_cache() {
    let dir = sandbox("full_retry");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let target = targets(&catalog, &layer).remove(0);
    store(&mut layer, &target, None);
    let mut options = asked(Size::Thumbnail(1200), false, false);
    options.again = true;
    let mut first = Canned::new(
        vec![Ok(INDEX.into())],
        vec![Err(Refusal::Failed("transfer failed".into()))],
    );
    run(
        &catalog,
        &mut first,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &options,
    )
    .unwrap();
    assert!(!cover_in(&dir).exists());
    let mut layer = sources::load(&sources::sources_path(&dir))
        .unwrap()
        .unwrap();
    let mut retry = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut retry,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .unwrap();
    assert!(
        cover_in(&dir).is_file(),
        "the prior miss must not prevent retry of an image now known to exist"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_explicit_cover_size_does_not_reuse_a_previously_saved_width() {
    let dir = sandbox("requested_size");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let target = targets(&catalog, &layer).remove(0);
    store(
        &mut layer,
        &target,
        Some("https://coverartarchive.org/x/old-1200.jpg".into()),
    );
    let mut options = asked(Size::Thumbnail(500), false, false);
    options.size_requested = true;
    let mut transport = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &options,
    )
    .unwrap();
    assert_eq!(
        transport.asked,
        vec![
            "https://coverartarchive.org/release/59211ea4-1111-4111-8111-111111111111",
            "https://coverartarchive.org/x/1-500.jpg"
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn http_429_stops_cover_fetching_without_marking_the_album_done() {
    let dir = sandbox("429");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(vec![Err(Refusal::TooManyRequests)], Vec::new());
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), true, false),
    )
    .expect_err("429 stops the pass");
    assert_eq!(transport.asked.len(), 1);
    assert!(layer.records.is_empty());
    assert!(!cover_in(&dir).exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_malformed_cover_index_is_retried_instead_of_saved_as_a_miss() {
    let dir = sandbox("malformed_index");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut first = Canned::new(vec![Ok("{}".into())], Vec::new());
    run(
        &catalog,
        &mut first,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .unwrap();
    assert!(
        layer.records.is_empty(),
        "a malformed response is not evidence that the archive has no cover"
    );
    let mut retry = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut retry,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .unwrap();
    assert!(cover_in(&dir).is_file());
    assert_eq!(retry.asked.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn malformed_cover_classification_preserves_saved_answers_and_ordinary_retries() {
    for previous in [false, true] {
        let dir = sandbox(&format!("malformed_classification_{previous}"));
        let catalog = library(&dir, false, None);
        let path = sources::sources_path(&dir);
        let mut layer = Sources::default();
        if previous {
            let mut first = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
            run(
                &catalog,
                &mut first,
                &[],
                &mut layer,
                &path,
                &asked(Size::Original, false, false),
            )
            .unwrap();
            std::fs::remove_file(cover_in(&dir)).unwrap();
        }
        sources::save(&layer, &path).unwrap();
        let original = layer.clone();
        let original_bytes = std::fs::read(&path).unwrap();
        let mut malformed = Canned::new(
            vec![Ok(
                r#"{"images":[{"image":"https://coverartarchive.org/x/222.jpg","types":null}]}"#
                    .into(),
            )],
            vec![],
        );
        let mut refresh = asked(Size::Original, false, false);
        refresh.again = true;
        run(&catalog, &mut malformed, &[], &mut layer, &path, &refresh).unwrap();
        assert_eq!(
            layer, original,
            "unreadable types cannot erase a retained front or cache a miss"
        );
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
        assert!(!cover_in(&dir).exists());

        let mut retry = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
        run(
            &catalog,
            &mut retry,
            &[],
            &mut layer,
            &path,
            &asked(Size::Original, false, false),
        )
        .unwrap();
        assert!(cover_in(&dir).is_file());
        assert_eq!(retry.asked.len(), if previous { 1 } else { 2 });
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_cover_does_not_follow_an_unreviewed_release_group_match() {
    let dir = sandbox("cover_identity");
    let mut catalog = library(&dir, false, None);
    catalog.releases[0].mbid = None;
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut layer = Sources::default();
    layer.set(SourceRecord {
        key: entity.key.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some("33333333-3333-4333-8333-333333333333".into()),
        fetched_at: 1,
        confidence: Confidence::Matched(95),
        facts: Facts::Release(Default::default()),
    });
    assert!(targets(&catalog, &layer).is_empty());
    let id = layer.review_items(&catalog)[0].id.clone();
    layer
        .decide(&catalog, &id, sources::ReviewDecision::Accepted, 2)
        .unwrap();
    assert_eq!(targets(&catalog, &layer).len(), 1);
    layer
        .decide(&catalog, &id, sources::ReviewDecision::Rejected, 3)
        .unwrap();
    assert!(targets(&catalog, &layer).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_local_release_group_identifier_needs_no_prior_musicbrainz_fetch() {
    let dir = sandbox("local_group");
    let mut catalog = library(&dir, false, None);
    catalog.releases[0].mbid = None;
    catalog.releases[0].release_group_mbid = Some("44444444-4444-4444-8444-444444444444".into());
    let selected = targets(&catalog, &Sources::default());
    assert_eq!(selected.len(), 1);
    assert_eq!(
        selected[0].url,
        "https://coverartarchive.org/release-group/44444444-4444-4444-8444-444444444444"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn m1_failures_audit_partial_caa_images_remain_counted_before_a_later_failure() {
    const CHILD: &str = "AEDE_M1_CAA_PARTIAL_COUNT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = capture::current_test(CHILD, "1");
        assert!(output.status.success(), "{output:?}");
        let shown = String::from_utf8_lossy(&output.stdout);
        let reports: Vec<_> = shown
            .lines()
            .filter(|line| line.contains(" other images,"))
            .collect();
        assert_eq!(reports.len(), 2, "{shown}");
        assert!(
            reports[0]
                .contains("0 covers, 1 other images, 0 with no cover in the archive, 1 failed"),
            "the saved back image must remain counted when the next booklet fails: {shown}"
        );
        assert!(
            reports[1]
                .contains("0 covers, 2 other images, 0 with no cover in the archive, 0 failed"),
            "the retry counts only its two newly written pages: {shown}"
        );
        return;
    }

    let dir = sandbox("partial_count");
    let catalog = library(&dir, false, Some("cover.jpg"));
    let entity =
        aede_core::user::EntityRef::of(&catalog, aede_core::model::EntityKind::Release, 0).unwrap();
    let retained = SourceRecord {
        key: entity.key.clone(),
        source: "retained-source".into(),
        source_id: Some("retained".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            label: Some("Retained label".into()),
            ..Default::default()
        }),
    };
    let mut layer = Sources::default();
    layer.set(retained.clone());
    layer.set_review(sources::SourceReview {
        entity: entity.clone(),
        source: retained.source.clone(),
        source_id: retained.source_id.clone(),
        decision: sources::ReviewDecision::Accepted,
        reviewed_at: 2,
    });
    let reviews = layer.reviews.clone();
    let path = sources::sources_path(&dir);
    sources::save(&layer, &path).unwrap();
    let mut first = Canned::new(
        vec![Ok(INDEX_ALL.into())],
        vec![
            Ok(JPEG.to_vec()),
            Err(Refusal::Failed("booklet transfer failed".into())),
        ],
    );
    run(
        &catalog,
        &mut first,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    let into = dir.join("music/Miles Davis/Kind of Blue/artwork");
    let back = std::fs::read(into.join("back.jpg")).unwrap();
    assert_eq!(back, JPEG);
    assert!(!into.join("booklet-01.jpg").exists());
    assert!(
        layer.get(&entity, ARTWORK_SOURCE).is_none(),
        "partial images cannot complete the family"
    );
    assert_eq!(layer.get(&entity, "retained-source"), Some(&retained));
    assert_eq!(layer.reviews, reviews);
    layer = sources::load_all(&path).unwrap().unwrap();
    let mut retry = Canned::new(
        vec![Ok(INDEX_ALL.into())],
        vec![Ok(JPEG.to_vec()), Ok(JPEG.to_vec())],
    );
    run(
        &catalog,
        &mut retry,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    assert_eq!(retry.bytes.len(), 0);
    assert!(
        !retry.asked.iter().any(|url| url == "https://x/2-1200.jpg"),
        "the saved back image must not be transferred again"
    );
    assert_eq!(std::fs::read(into.join("back.jpg")).unwrap(), back);
    assert!(into.join("booklet-01.jpg").is_file() && into.join("booklet-02.jpg").is_file());
    assert!(layer.get(&entity, ARTWORK_SOURCE).is_some());
    assert_eq!(layer.get(&entity, "retained-source"), Some(&retained));
    assert_eq!(layer.reviews, reviews);
    let mut complete = Canned::new(Vec::new(), Vec::new());
    run(
        &catalog,
        &mut complete,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    assert!(complete.asked.is_empty());
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_partial_artwork_download_resumes_only_its_missing_images() {
    let dir = sandbox("resume_images");
    let catalog = library(&dir, false, Some("cover.jpg"));
    std::fs::write(cover_in(&dir), b"chosen cover").unwrap();
    let mut layer = Sources::default();
    let path = sources::sources_path(&dir);
    let mut first = Canned::new(
        vec![Ok(INDEX_ALL.to_string())],
        vec![
            Ok(JPEG.to_vec()),
            Err(Refusal::Failed("image transfer failed".into())),
        ],
    );
    run(
        &catalog,
        &mut first,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    let into = dir.join("music/Miles Davis/Kind of Blue/artwork");
    assert!(into.join("back.jpg").is_file());
    assert!(!into.join("booklet-01.jpg").exists());

    let mut retry = Canned::new(
        vec![Ok(INDEX_ALL.to_string())],
        vec![Ok(JPEG.to_vec()), Ok(JPEG.to_vec())],
    );
    run(
        &catalog,
        &mut retry,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    assert!(
        into.join("booklet-01.jpg").is_file(),
        "an existing artwork folder does not prove the transfer finished"
    );
    assert!(into.join("booklet-02.jpg").is_file());
    assert!(
        !retry.asked.iter().any(|url| url == "https://x/2-1200.jpg"),
        "the existing back cover is not downloaded again"
    );
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), b"chosen cover");
    let mut completed = Canned::new(Vec::new(), Vec::new());
    run(
        &catalog,
        &mut completed,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    assert!(
        completed.asked.is_empty(),
        "finished artwork stays finished"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_missing_booklet_thumbnail_uses_the_original_for_that_page() {
    let dir = sandbox("booklet_thumbnail_fallback");
    let catalog = library(&dir, false, Some("cover.jpg"));
    let folder = coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
    let mut layer = Sources::default();
    let mut transport = Canned::new(
        vec![Ok(INDEX_ALL.into())],
        vec![
            Ok(JPEG.to_vec()),
            Err(Refusal::Missing),
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
        ],
    );
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(DEFAULT_SIZE, true, false),
    )
    .unwrap();
    assert_eq!(
        &transport.asked[1..],
        [
            "https://x/2-1200.jpg",
            "https://x/3-1200.jpg",
            "https://x/3.jpg",
            "https://x/4-1200.jpg",
        ]
    );
    assert_eq!(std::fs::read(folder.join("booklet-01.jpg")).unwrap(), JPEG);
    assert_eq!(std::fs::read(folder.join("booklet-02.jpg")).unwrap(), JPEG);
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    assert!(layer.get(&entity, ARTWORK_SOURCE).is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_artwork_page_does_not_delay_the_other_pages_until_the_retry() {
    let dir = sandbox("failed_booklet_page");
    let catalog = library(&dir, false, Some("cover.jpg"));
    let mut layer = Sources::default();
    let path = sources::sources_path(&dir);
    let mut first = Canned::new(
        vec![Ok(INDEX_ALL.into())],
        vec![
            Ok(JPEG.to_vec()),
            Err(Refusal::Missing),
            Err(Refusal::Missing),
            Ok(JPEG.to_vec()),
        ],
    );
    run(
        &catalog,
        &mut first,
        &[],
        &mut layer,
        &path,
        &asked(DEFAULT_SIZE, true, false),
    )
    .unwrap();
    let extras = coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
    assert!(extras.join("back.jpg").is_file());
    assert!(!extras.join("booklet-01.jpg").exists());
    assert!(extras.join("booklet-02.jpg").is_file());
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    assert!(layer.get(&entity, ARTWORK_SOURCE).is_none());
    let mut retry = Canned::new(vec![Ok(INDEX_ALL.into())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut retry,
        &[],
        &mut layer,
        &path,
        &asked(DEFAULT_SIZE, true, false),
    )
    .unwrap();
    assert_eq!(
        retry.asked,
        [
            coverart::release_index_url("59211ea4-1111-4111-8111-111111111111"),
            "https://x/3-1200.jpg".into(),
        ]
    );
    assert!(extras.join("booklet-01.jpg").is_file());
    assert!(layer.get(&entity, ARTWORK_SOURCE).is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_repair_reopens_an_existing_artwork_completion_without_removing_its_review() {
    let dir = sandbox("repair_completed_artwork");
    let catalog = library(&dir, false, Some("cover.jpg"));
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let lookup = coverart::release_index_url("59211ea4-1111-4111-8111-111111111111");
    let report = SourceRecord {
        key: entity.key.clone(),
        source: ARTWORK_SOURCE.into(),
        source_id: Some(lookup.clone()),
        fetched_at: 4,
        confidence: Confidence::Identified,
        facts: Facts::Release(Default::default()),
    };
    let review = sources::SourceReview {
        entity: entity.clone(),
        source: ARTWORK_SOURCE.into(),
        source_id: Some(lookup),
        decision: sources::ReviewDecision::Accepted,
        reviewed_at: 5,
    };
    let mut held = Sources::default();
    held.set(report);
    held.set_review(review.clone());
    let path = sources::sources_path(&dir);
    sources::save(&held, &path).unwrap();
    let extras = coverart::extras_in(std::path::Path::new(&catalog.releases[0].folder));
    std::fs::create_dir(&extras).unwrap();
    for existing in ["back.jpg", "booklet-02.jpg"] {
        std::fs::write(extras.join(existing), JPEG).unwrap();
    }

    let mut full = asked(DEFAULT_SIZE, true, false);
    full.again = true;
    let mut failed = Canned::new(
        vec![Ok(INDEX_ALL.into())],
        vec![Err(Refusal::TooManyRequests)],
    );
    assert!(run(&catalog, &mut failed, &[], &mut held, &path, &full).is_err());
    let mut held = sources::load_all(&path).unwrap().unwrap();
    assert!(held.get(&entity, ARTWORK_SOURCE).is_none());
    assert_eq!(held.reviews, std::slice::from_ref(&review));

    let mut retry = Canned::new(vec![Ok(INDEX_ALL.into())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut retry,
        &[],
        &mut held,
        &path,
        &asked(DEFAULT_SIZE, true, false),
    )
    .unwrap();
    assert_eq!(retry.asked.len(), 2);
    assert_eq!(retry.asked[1], "https://x/3-1200.jpg");
    assert!(extras.join("booklet-01.jpg").is_file());
    assert!(held.get(&entity, ARTWORK_SOURCE).is_some());
    assert_eq!(held.reviews, [review]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn with_images_an_album_that_has_a_cover_is_asked_about_once() {
    // The cover is one question and the booklet is another, and `--images`
    // asks the second of an album finished for the first. Only a completed
    // attributed answer proves that the extras pass succeeded.
    let dir = sandbox("images_scope");
    let catalog = library(&dir, false, Some("cover.jpg"));

    let plain = survey(
        &catalog,
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
        false,
        false,
    );
    assert!(plain.targets.is_empty());
    assert_eq!(plain.beside, 1);

    let wider = survey(
        &catalog,
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        true,
        false,
        false,
    );
    assert_eq!(wider.targets.len(), 1);
    assert!(
        !wider.targets[0].cover,
        "the cover is there; only the rest is missing"
    );

    std::fs::create_dir_all(dir.join("music/Miles Davis/Kind of Blue/artwork")).expect("a folder");
    let incomplete = survey(
        &catalog,
        &Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        true,
        false,
        false,
    );
    assert_eq!(
        incomplete.targets.len(),
        1,
        "an existing folder can hold only a partial download"
    );
    let mut layer = Sources::default();
    store_artwork(&mut layer, &incomplete.targets[0]);
    let done = survey(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        true,
        false,
        false,
    );
    assert!(
        done.targets.is_empty(),
        "a completed extras answer is reused"
    );
    assert_eq!(done.beside, 1);
}

#[test]
fn with_images_a_stored_address_is_not_enough_and_the_index_is_asked() {
    // The stored address is the front image. It says nothing about the back,
    // so the one-request shortcut is no use here and the index is fetched.
    let dir = sandbox("images_known");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let entity = aede_core::user::EntityRef::of(
        &catalog,
        aede_core::model::EntityKind::Release,
        catalog.releases[0].id,
    )
    .expect("an album with an identifier");
    layer.set(SourceRecord {
        key: entity.key,
        source: coverart::SOURCE.to_string(),
        source_id: Some(coverart::release_index_url(
            "59211ea4-1111-4111-8111-111111111111",
        )),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            cover_art: Some("https://x/1-1200.jpg".to_string()),
            ..Default::default()
        }),
    });

    assert!(
        survey(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            false,
            false,
            false
        )
        .targets[0]
            .known
    );
    let wider = survey(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        true,
        false,
        false,
    );
    assert!(!wider.targets[0].known, "the index has to be asked again");
    assert!(
        wider.targets[0]
            .url
            .starts_with("https://coverartarchive.org/")
    );
}

#[test]
fn the_cover_stays_beside_the_music_and_the_rest_goes_one_level_down() {
    // The point of the whole option. A `back.jpg` next to the tracks would be
    // taken for the album's cover by this program's own scanner, which is the
    // wrong picture and one nothing would look at again.
    let dir = sandbox("images_run");
    let catalog = library(&dir, false, None);
    let mut layer = Sources::default();
    let mut transport = Canned::new(
        vec![Ok(INDEX_ALL.to_string())],
        vec![
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
        ],
    );
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), true, false),
    )
    .expect("the pass ran");

    let folder = dir.join("music/Miles Davis/Kind of Blue");
    let into = coverart::extras_in(&folder);
    assert!(cover_in(&dir).exists(), "the cover, where everything looks");
    for name in ["back.jpg", "booklet-01.jpg", "booklet-02.jpg"] {
        assert!(into.join(name).exists(), "missing: {name}");
        assert!(
            !folder.join(name).exists(),
            "{name} must not sit beside the music"
        );
    }

    assert_eq!(
        transport.asked,
        vec![
            "https://coverartarchive.org/release/59211ea4-1111-4111-8111-111111111111",
            "https://x/2-1200.jpg",
            "https://x/3-1200.jpg",
            "https://x/4-1200.jpg",
            "https://x/1-1200.jpg",
        ],
        "one index, then every image it named, the front last"
    );

    // Once the disk has been read again there is nothing left to ask about:
    // `cover.jpg` answers for the front and `artwork/` for the rest. It takes
    // a scan, because the catalog is a snapshot and the file this pass just
    // wrote is not in it until something looks.
    let rescanned = library(&dir, false, Some("cover.jpg"));
    assert!(
        survey(
            &rescanned,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            true,
            false,
            false
        )
        .targets
        .is_empty(),
        "the artwork folder is there now, and the cover is too"
    );

    // And a second run before that scan writes over nothing: every image is
    // already on disk, and a file already there is not a failure.
    let mut again = Canned::new(
        vec![Ok(INDEX_ALL.to_string())],
        vec![
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
            Ok(JPEG.to_vec()),
        ],
    );
    run(
        &catalog,
        &mut again,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), true, false),
    )
    .expect("the pass ran");
    assert_eq!(
        std::fs::read_dir(&into).expect("readable").count(),
        3,
        "the same three images, not six"
    );
}

#[test]
fn cached_cover_addresses_require_a_trusted_claim() {
    use aede_core::sources::ReviewDecision;

    for (name, confidence, decision, should_download) in [
        ("pending", Confidence::matched(42), None, false),
        (
            "rejected",
            Confidence::matched(42),
            Some(ReviewDecision::Rejected),
            false,
        ),
        (
            "accepted",
            Confidence::matched(42),
            Some(ReviewDecision::Accepted),
            true,
        ),
        ("identified", Confidence::Identified, None, true),
    ] {
        let dir = sandbox(name);
        let mut catalog = library(&dir, false, None);
        // No separate local identity can justify an archive lookup here.
        catalog.releases[0].mbid = None;
        catalog.releases[0].release_group_mbid = None;
        let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        let mut layer = Sources::default();
        let cached_url = "https://example.invalid/cached.jpg";
        layer.set(SourceRecord {
            key: entity.key,
            source: coverart::SOURCE.into(),
            source_id: Some("cached-image".into()),
            fetched_at: 1,
            confidence,
            facts: Facts::Release(ReleaseFacts {
                cover_art: Some(cached_url.into()),
                ..Default::default()
            }),
        });
        if let Some(decision) = decision {
            let item = layer.review_items(&catalog).remove(0);
            layer.decide(&catalog, &item.id, decision, 2).unwrap();
        }
        let before = sources::to_json(&layer);
        let source = dir.join("music/Miles Davis/Kind of Blue/01.flac");
        std::fs::write(&source, b"original audio remains unchanged").unwrap();
        let mut transport = Canned::new(Vec::new(), vec![Ok(JPEG.to_vec())]);
        run(
            &catalog,
            &mut transport,
            &[],
            &mut layer,
            &sources::sources_path(&dir),
            &asked(Size::Thumbnail(1200), false, false),
        )
        .unwrap();
        assert_eq!(
            transport.asked,
            if should_download {
                vec![cached_url.to_string()]
            } else {
                Vec::new()
            },
            "{name}"
        );
        assert_eq!(cover_in(&dir).exists(), should_download, "{name}");
        if should_download {
            assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
        }
        assert_eq!(sources::to_json(&layer), before, "{name}");
        assert_eq!(
            std::fs::read(&source).unwrap(),
            b"original audio remains unchanged"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn existing_front_covers_are_reused_before_image_transfer_without_a_rescan() {
    const PNG: &[u8] = include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png");
    const AUDIO: &[u8] = include_bytes!("../../../aede-core/tests/fixtures/track.flac");
    let cached_url = "https://coverartarchive.org/saved-front.jpg";
    let index_url = "https://coverartarchive.org/x/1-1200.jpg";
    for (filename, original) in [
        ("cover.jpg", JPEG),
        ("cover.png", PNG),
        ("Folder.JPEG", JPEG),
        ("chosen-art.png", PNG),
    ] {
        for cached in [false, true] {
            for full in [false, true] {
                let dir = sandbox(&format!("existing_front_{filename}_{cached}_{full}"));
                let catalog = library(&dir, false, None);
                let folder = dir.join("music/Miles Davis/Kind of Blue");
                let image = folder.join(filename);
                let audio = folder.join("01.flac");
                std::fs::write(&image, original).unwrap();
                std::fs::write(&audio, AUDIO).unwrap();
                let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
                let mut layer = Sources::default();
                let unrelated = SourceRecord {
                    key: "unrelated artist".into(),
                    source: sources::MUSICBRAINZ.into(),
                    source_id: Some("unrelated-artist-id".into()),
                    fetched_at: 1,
                    confidence: Confidence::matched(80),
                    facts: Facts::Artist(sources::ArtistFacts::default()),
                };
                layer.set(unrelated.clone());
                if cached {
                    layer.set(SourceRecord {
                        key: entity.key.clone(),
                        source: coverart::SOURCE.into(),
                        source_id: Some(coverart::release_index_url(
                            "59211ea4-1111-4111-8111-111111111111",
                        )),
                        fetched_at: 1,
                        confidence: Confidence::Identified,
                        facts: Facts::Release(ReleaseFacts {
                            cover_art: Some(cached_url.into()),
                            ..Default::default()
                        }),
                    });
                }
                let path = sources::sources_path(&dir);
                sources::save(&layer, &path).unwrap();
                let before = std::fs::read(&path).unwrap();
                let mut options = asked(Size::Thumbnail(1200), false, false);
                options.again = full;
                let mut transport = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
                run(&catalog, &mut transport, &[], &mut layer, &path, &options).unwrap();
                assert!(
                    !transport
                        .asked
                        .iter()
                        .any(|url| url == cached_url || url == index_url),
                    "{filename}, cached={cached}, full={full}: an existing front was downloaded again: {:?}",
                    transport.asked
                );
                assert_eq!(
                    transport.asked.len(),
                    usize::from(!cached || full),
                    "index metadata selection remains unchanged"
                );
                assert_eq!(std::fs::read(&image).unwrap(), original);
                assert_eq!(std::fs::read(&audio).unwrap(), AUDIO);
                assert_eq!(
                    std::fs::read_dir(&folder).unwrap().count(),
                    2,
                    "reuse does not add another cover filename"
                );
                let saved = sources::load_all(&path).unwrap().unwrap();
                assert!(saved.records.contains(&unrelated));
                assert_eq!(saved, layer);
                if cached && !full {
                    assert_eq!(std::fs::read(&path).unwrap(), before);
                } else {
                    assert!(matches!(
                        &saved.get(&entity, coverart::SOURCE).unwrap().facts,
                        Facts::Release(facts) if facts.cover_art.as_deref() == Some(index_url)
                    ));
                }
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    // The ordinary retry of a successful first pass still sees the old catalog.
    let dir = sandbox("new_front_then_retry_without_scan");
    let catalog = library(&dir, false, None);
    let audio = dir.join("music/Miles Davis/Kind of Blue/01.flac");
    std::fs::write(&audio, AUDIO).unwrap();
    let path = sources::sources_path(&dir);
    let mut layer = Sources::default();
    let mut first = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
    run(
        &catalog,
        &mut first,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), false, false),
    )
    .unwrap();
    assert_eq!(first.asked.len(), 2, "a missing front is still acquired");
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
    let before = std::fs::read(&path).unwrap();
    let mut repeat = Canned::new(Vec::new(), Vec::new());
    run(
        &catalog,
        &mut repeat,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), false, false),
    )
    .unwrap();
    assert!(repeat.asked.is_empty(), "completed front bytes are reused");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
    assert_eq!(std::fs::read(&audio).unwrap(), AUDIO);
    std::fs::remove_dir_all(dir).unwrap();

    let dir = sandbox("existing_front_does_not_complete_missing_extras");
    let catalog = library(&dir, false, None);
    let folder = dir.join("music/Miles Davis/Kind of Blue");
    let image = folder.join("cover.png");
    let audio = folder.join("01.flac");
    std::fs::write(&image, PNG).unwrap();
    std::fs::write(&audio, AUDIO).unwrap();
    let path = sources::sources_path(&dir);
    let mut layer = Sources::default();
    let mut transport = Canned::new(
        vec![Ok(INDEX_ALL.into())],
        vec![Ok(JPEG.to_vec()), Ok(JPEG.to_vec()), Ok(JPEG.to_vec())],
    );
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    assert_eq!(transport.asked.len(), 4, "index and three missing extras");
    assert!(
        !transport
            .asked
            .iter()
            .any(|url| url == "https://x/1-1200.jpg"),
        "the front on disk does not need another transfer"
    );
    for name in ["back.jpg", "booklet-01.jpg", "booklet-02.jpg"] {
        assert_eq!(
            std::fs::read(folder.join("artwork").join(name)).unwrap(),
            JPEG
        );
    }
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    assert!(layer.get(&entity, ARTWORK_SOURCE).is_some());
    let before = std::fs::read(&path).unwrap();
    let mut completed = Canned::new(Vec::new(), Vec::new());
    run(
        &catalog,
        &mut completed,
        &[],
        &mut layer,
        &path,
        &asked(Size::Thumbnail(1200), true, false),
    )
    .unwrap();
    assert!(
        completed.asked.is_empty(),
        "completed extras retain their receipt"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read(&image).unwrap(), PNG);
    assert_eq!(std::fs::read(&audio).unwrap(), AUDIO);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_removed_catalogued_front_is_recovered_before_a_rescan() {
    const PNG: &[u8] = include_bytes!("../../../aede-core/tests/fixtures/images/rgba.png");
    const AUDIO: &[u8] = include_bytes!("../../../aede-core/tests/fixtures/track.flac");
    let saved_url = "https://coverartarchive.org/saved-front.jpg";
    for (filename, original) in [
        ("cover.jpg", JPEG),
        ("cover.png", PNG),
        ("Folder.JPEG", JPEG),
    ] {
        for full in [false, true] {
            for cached in [false, true] {
                for scoped in [false, true] {
                    let dir = sandbox(&format!(
                        "removed_front_{filename}_{full}_{cached}_{scoped}"
                    ))
                    .canonicalize()
                    .unwrap();
                    let catalog = library(&dir, false, Some(filename));
                    let folder = dir.join("music/Miles Davis/Kind of Blue");
                    let front = folder.join(filename);
                    let audio = folder.join("01.flac");
                    std::fs::write(&front, original).unwrap();
                    std::fs::write(&audio, AUDIO).unwrap();
                    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
                    let mut held = Sources::default();
                    if cached {
                        held.set(SourceRecord {
                            key: entity.key.clone(),
                            source: coverart::SOURCE.into(),
                            source_id: Some(coverart::release_index_url(
                                "59211ea4-1111-4111-8111-111111111111",
                            )),
                            fetched_at: 1,
                            confidence: Confidence::Identified,
                            facts: Facts::Release(ReleaseFacts {
                                cover_art: Some(saved_url.into()),
                                ..Default::default()
                            }),
                        });
                    }
                    let source_path = sources::sources_path(&dir);
                    sources::save(&held, &source_path).unwrap();
                    let source_before = std::fs::read(&source_path).unwrap();
                    let catalog_path = aede_core::store::catalog_path(&dir);
                    aede_core::store::save(&catalog, &catalog_path).unwrap();
                    let catalog_before = std::fs::read(&catalog_path).unwrap();
                    let folders = if scoped {
                        vec![folder.to_string_lossy().into_owned()]
                    } else {
                        Vec::new()
                    };
                    let scope = super::super::fetch::Scope::of(&catalog, &folders).unwrap();
                    let mut options = asked(Size::Thumbnail(1200), false, false);
                    options.scope = &scope;
                    options.again = full;
                    let mut present = Canned::new(Vec::new(), Vec::new());
                    run(
                        &catalog,
                        &mut present,
                        &[],
                        &mut held,
                        &source_path,
                        &options,
                    )
                    .unwrap();
                    assert!(
                        present.asked.is_empty(),
                        "an existing scanned front is kept"
                    );
                    assert_eq!(std::fs::read(&front).unwrap(), original);
                    assert_eq!(std::fs::read(&source_path).unwrap(), source_before);

                    std::fs::remove_file(&front).unwrap();
                    let missing = survey(&catalog, &held, &[], &scope, false, full, false);
                    assert_eq!(
                        missing.targets.len(),
                        1,
                        "a remembered path is not a current front: {filename}, full={full}, cached={cached}, scoped={scoped}"
                    );
                    assert_eq!(missing.beside, 0);
                    assert_eq!(missing.targets[0].known, cached && !full);
                    options.dry_run = true;
                    let mut preview = Canned::new(Vec::new(), Vec::new());
                    run(
                        &catalog,
                        &mut preview,
                        &[],
                        &mut held,
                        &source_path,
                        &options,
                    )
                    .unwrap();
                    assert!(preview.asked.is_empty());
                    assert!(!front.exists());
                    assert_eq!(std::fs::read(&source_path).unwrap(), source_before);
                    options.dry_run = false;
                    let mut recovery = Canned::new(vec![Ok(INDEX.into())], vec![Ok(JPEG.to_vec())]);
                    run(
                        &catalog,
                        &mut recovery,
                        &[],
                        &mut held,
                        &source_path,
                        &options,
                    )
                    .unwrap();
                    assert_eq!(
                        recovery.asked,
                        if cached && !full {
                            vec![saved_url.to_string()]
                        } else {
                            vec![
                                coverart::release_index_url("59211ea4-1111-4111-8111-111111111111"),
                                "https://coverartarchive.org/x/1-1200.jpg".to_string(),
                            ]
                        },
                        "recovery reuses the address or asks the requested index"
                    );
                    assert_eq!(std::fs::read(cover_in(&dir)).unwrap(), JPEG);
                    let completed_before = std::fs::read(&source_path).unwrap();
                    let mut repeat = Canned::new(Vec::new(), Vec::new());
                    options.again = false;
                    run(
                        &catalog,
                        &mut repeat,
                        &[],
                        &mut held,
                        &source_path,
                        &options,
                    )
                    .unwrap();
                    assert!(
                        repeat.asked.is_empty(),
                        "successful recovery is reused immediately"
                    );
                    assert_eq!(std::fs::read(&source_path).unwrap(), completed_before);
                    assert_eq!(std::fs::read(&audio).unwrap(), AUDIO);
                    assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_before);
                    std::fs::remove_dir_all(dir).unwrap();
                }
            }
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let dir = sandbox("unresolved_catalogued_front");
        let mut catalog = library(&dir, false, None);
        let cycle = dir.join("cycle");
        symlink("cycle", &cycle).unwrap();
        let unresolved = cycle.join("cover.jpg");
        let error = std::fs::symlink_metadata(&unresolved).unwrap_err();
        assert_ne!(error.kind(), std::io::ErrorKind::NotFound);
        let dangling = dir.join("remembered-cover.jpg");
        symlink("absent-cover.jpg", &dangling).unwrap();
        for remembered in [&unresolved, &dangling] {
            catalog.releases[0].cover_path = Some(remembered.to_string_lossy().into_owned());
            for full in [false, true] {
                let held = Sources::default();
                let found = survey(
                    &catalog,
                    &held,
                    &[],
                    &super::super::fetch::EVERYTHING,
                    false,
                    full,
                    false,
                );
                assert!(
                    found.targets.is_empty(),
                    "only established absence releases a remembered front: {remembered:?}"
                );
                assert_eq!(found.beside, 1);
            }
        }
        assert!(
            std::fs::symlink_metadata(&dangling)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_retained_edition_fallback_asks_the_edition_artwork_namespace() {
    let dir = sandbox("retained_edition_namespace");
    let mut catalog = library(&dir, false, None);
    // The source answer remains after an edition tag is removed. Its retained
    // identifier still names an edition, not a newly inferred release group.
    catalog.releases[0].mbid = None;
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let candidate = musicbrainz::release(
        &aede_core::json::parse(
            r#"{"id":"59211ea4-1111-4111-8111-111111111111","title":"Kind of Blue"}"#,
        )
        .unwrap(),
    )
    .unwrap();
    let mut layer = Sources::default();
    let claim = SourceRecord {
        key: entity.key.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(candidate.mbid),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(candidate.facts),
    };
    layer.set(claim.clone());
    let before = sources::to_json(&layer);
    let selected = targets(&catalog, &layer);
    assert_eq!(selected.len(), 1);
    assert_eq!(
        selected[0].url,
        coverart::release_index_url("59211ea4-1111-4111-8111-111111111111")
    );
    assert_eq!(sources::to_json(&layer), before, "planning is read-only");

    let mut transport = Canned::new(vec![Ok(r#"{"images":[]}"#.into())], vec![]);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(Size::Thumbnail(1200), false, false),
    )
    .unwrap();
    assert_eq!(
        transport.asked,
        [coverart::release_index_url(
            "59211ea4-1111-4111-8111-111111111111"
        )]
    );
    assert_eq!(layer.get(&entity, sources::MUSICBRAINZ), Some(&claim));
    assert!(
        !cover_in(&dir).exists(),
        "a completed empty answer creates no image"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
