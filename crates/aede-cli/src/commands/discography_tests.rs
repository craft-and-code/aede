//! What the discography pass browses, and what the report derives from it.
//!
//! Declared in `discography.rs` with `#[path]`, so this is still that module's
//! own child and still reaches its private items through `use super::*`.

use super::*;
use aede_core::json::Json;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::sources::{Confidence, Sources};
use aede_core::tags::RawTags;

/// The options a pass reads, as `fetch` gathers them.
fn asked(again: bool) -> crate::commands::fetch::Asked<'static> {
    crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names: &[],
        again,
        dry_run: false,
        size: crate::commands::covers::DEFAULT_SIZE,
        images: false,
        fanart: Default::default(),
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
        langs: vec!["en".to_string()],
        size_requested: false,
    }
}
/// A transport that answers from canned text, and remembers what was asked.
struct Canned {
    answers: Vec<Result<String, Refusal>>,
    asked: Vec<String>,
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
        // These passes ask questions and never download anything; a call here
        // is a mistake worth failing on rather than a case worth answering.
        self.asked.push(url.to_string());
        Err(Refusal::Failed("this pass downloads nothing".to_string()))
    }
}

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
    let dir = std::env::temp_dir().join(format!("aede_disco_{}_{name}", owner()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a data folder");
    dir
}

#[test]
fn m1_audit_discography_cannot_count_uuid_case_variants_as_distinct_albums() {
    let lower = "aabbccdd-0000-4000-8000-000000000001";
    for (first, second, permitted) in [
        (lower.to_string(), lower.to_ascii_uppercase(), false),
        (
            lower.to_string(),
            "aabbccdd-0000-4000-8000-000000000002".into(),
            true,
        ),
        ("legacy".into(), "LEGACY".into(), false),
    ] {
        let answer = format!(
            r#"{{"release-group-count":2,"release-groups":[{{"id":"{first}","title":"One","primary-type":"Album"}},{{"id":"{second}","title":"Two","primary-type":"Album"}}]}}"#
        );
        let mut transport = Canned {
            answers: vec![Ok(answer)],
            asked: Vec::new(),
        };
        let result = browse(&mut transport, &[], "561d854a-0000-4000-8000-000000000001");
        assert_eq!(result.is_ok(), permitted, "{first} / {second}: {result:?}");
        assert_eq!(transport.asked.len(), 1);
        if let Ok(rows) = result {
            assert_eq!(rows[0].mbid, first);
            assert_eq!(rows[1].mbid, second);
        }
    }
}

#[test]
fn a_folder_is_named_by_the_test_and_by_what_it_was_asked_for() {
    // The mechanism, pinned rather than trusted, because each half prevents a
    // fault the other one caused. The test's name stops three tests sharing a
    // folder through a helper that names it once — a race that passed on Linux
    // and failed on macOS. The argument stops two sandboxes *within* one test
    // becoming one folder, which is what happened the day only the first half
    // was there: the second sandbox deleted the first one's file.
    let one = sandbox("a name several tests could pass");
    let two = sandbox("another");
    assert!(
        one.to_string_lossy()
            .contains("a_folder_is_named_by_the_test_and_by_what_it_was_asked_for"),
        "named after the test that owns it: {one:?}"
    );
    assert_ne!(one, two, "and two in one test are two folders");
}

/// A layer holding one identified MusicBrainz artist.
fn held() -> Sources {
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: "miles davis".to_string(),
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("561d854a-0000-4000-8000-000000000001".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            area: Some("United States".to_string()),
            ..Default::default()
        }),
    });
    sources
}

fn discography_of(sources: &Sources) -> Vec<KnownRelease> {
    match &sources.records[0].facts {
        Facts::Artist(a) => a.discography.clone(),
        other => panic!("expected artist facts, got {other:?}"),
    }
}

#[test]
fn malformed_retained_artist_identifiers_do_not_start_a_discography_browse() {
    let catalog = shelf();
    let mut sources = held();
    sources.records[0].source_id = Some("../artist?query=other".into());
    let before = aede_core::sources::to_json(&sources);
    assert!(
        targets(
            &catalog,
            &sources,
            &[],
            &super::super::fetch::EVERYTHING,
            true
        )
        .is_empty()
    );
    assert_eq!(aede_core::sources::to_json(&sources), before);
}

#[test]
fn a_discography_browses_the_preferred_artist_claim_once() {
    let mut catalog = shelf();
    let mut held = held();
    let id = held.records[0].source_id.clone().unwrap();
    catalog.artists[0].mbid = Some(id.clone());
    let mut legacy = held.records[0].clone();
    legacy.key = format!("mbid:{id}");
    legacy.fetched_at = 30;
    let Facts::Artist(current) = &mut held.records[0].facts else {
        panic!("artist facts");
    };
    current.discography_fetched_at = Some(20);
    held.set(legacy);

    assert_eq!(waiting(&catalog, &held), 0);
    let alias = [format!("mbid:{id}")];
    for wanted in [&[][..], &alias[..]] {
        assert!(
            targets(
                &catalog,
                &held,
                wanted,
                &super::super::fetch::EVERYTHING,
                false
            )
            .is_empty()
        );
        let full = targets(
            &catalog,
            &held,
            wanted,
            &super::super::fetch::EVERYTHING,
            true,
        );
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].entity.key, catalog.artists[0].key);
    }
}

#[test]
fn a_completed_discography_under_a_verified_former_claim_is_reused() {
    let mut catalog = shelf();
    let mut held = held();
    let canonical = held.records[0].source_id.clone().unwrap();
    let old = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    catalog.artists[0].mbid = Some(old.into());

    let mut legacy = held.records[0].clone();
    legacy.key = format!("mbid:{old}");
    legacy.source_id = Some(old.into());
    let Facts::Artist(facts) = &mut legacy.facts else {
        panic!("legacy artist facts");
    };
    facts.discography_fetched_at = Some(20);
    let Facts::Artist(facts) = &mut held.records[0].facts else {
        panic!("current artist facts");
    };
    facts.lookup_mbid = Some(old.into());
    held.set(legacy);

    assert!(aede_core::missing::has_browsed_discography(&catalog, &held));
    assert_eq!(waiting(&catalog, &held), 0);
    let full = targets(&catalog, &held, &[], &super::super::fetch::EVERYTHING, true);
    assert_eq!(full.len(), 1);
    assert_eq!(full[0].mbid, canonical);
}

#[test]
fn a_folder_browses_principal_artists_even_when_their_claim_uses_a_legacy_key() {
    use super::super::fetch::Scope;

    let dir = super::super::canonical(&sandbox("scoped_discography"));
    let albums = dir.join("Albums");
    let compilations = dir.join("Compilations");
    std::fs::create_dir_all(&albums).unwrap();
    std::fs::create_dir_all(&compilations).unwrap();
    let file = |dir: &std::path::Path, title: &str, album_artist: &str| {
        let mut tags = RawTags::default();
        tags.insert("artist", "Miles Davis");
        tags.insert("albumartist", album_artist);
        tags.insert("album", title);
        tags.insert("title", "A track");
        ScannedFile {
            path: dir.join("01.flac").to_string_lossy().into_owned(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };
    let mut catalog = build(
        vec![
            file(&albums, "Kind of Blue", "Miles Davis"),
            file(&compilations, "Jazz Classics", "Various Artists"),
        ],
        vec![dir.to_string_lossy().into_owned()],
        1,
        &[],
    );
    let mut legacy = held();
    let id = legacy.records[0].source_id.clone().unwrap();
    catalog
        .artists
        .iter_mut()
        .find(|artist| artist.name == "Miles Davis")
        .unwrap()
        .mbid = Some(id.clone());
    legacy.records[0].key = format!("mbid:{id}");
    let scope = Scope::of(&catalog, &[albums.to_string_lossy().into_owned()]).unwrap();
    let filtered = targets(&catalog, &legacy, &["Miles Davis".into()], &scope, false);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].entity.key, legacy.records[0].key);

    let guest_only = Scope::of(&catalog, &[compilations.to_string_lossy().into_owned()]).unwrap();
    assert!(targets(&catalog, &held(), &[], &guest_only, false).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A library holding the albums named, all credited to Miles Davis.
fn library(albums: &[(&str, Option<&str>)]) -> Catalog {
    let files: Vec<ScannedFile> = albums
        .iter()
        .map(|(album, group)| {
            let mut tags = RawTags::default();
            tags.insert("artist", "Miles Davis");
            tags.insert("albumartist", "Miles Davis");
            tags.insert("album", *album);
            tags.insert("title", "A track");
            if let Some(group) = group {
                tags.insert("musicbrainz_releasegroupid", *group);
            }
            ScannedFile {
                path: format!("/music/Miles Davis/{album}/01.flac"),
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
    build(files, vec!["/music".to_string()], 1, &[])
}

/// A library where Miles Davis has an album of his own — the condition both
/// halves of this module require before an artist has anything to be missing.
fn shelf() -> Catalog {
    library(&[("Kind of Blue", Some("00000000-0000-4000-8000-000000000001"))])
}

const PAGE_ONE: &str = r#"{"release-group-count":3,"release-groups":[
    {"id":"00000000-0000-4000-8000-000000000001","title":"Kind of Blue","first-release-date":"1959-08-17",
     "primary-type":"Album","secondary-types":[]},
    {"id":"00000000-0000-4000-8000-000000000002","title":"Bitches Brew","first-release-date":"1970-03-30",
     "primary-type":"Album","secondary-types":[]}]}"#;

const PAGE_TWO: &str = r#"{"release-group-count":3,"release-groups":[
    {"id":"00000000-0000-4000-8000-000000000003","title":"Live-Evil","first-release-date":"1971",
     "primary-type":"Album","secondary-types":["Live"]}]}"#;

const PAGE_EMPTY: &str = r#"{"release-group-count":0,"release-groups":[]}"#;

#[test]
fn a_discography_browse_preserves_the_observation_date_of_artist_facts() {
    let dir = sandbox("artist_observation_date");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let before = layer.records[0].clone();
    let mut transport = Canned {
        answers: vec![Ok(PAGE_ONE.into()), Ok(PAGE_TWO.into())],
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut transport,
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .unwrap();
    assert_eq!(transport.asked.len(), 2);
    let retained = sources::load_all(&path).unwrap().unwrap();
    let mut artist_profile = retained.records[0].clone();
    let Facts::Artist(facts) = &mut artist_profile.facts else {
        panic!("artist facts");
    };
    assert_eq!(facts.discography.len(), 3);
    assert!(facts.discography_fetched_at.take().is_some());
    facts.discography.clear();
    assert_eq!(artist_profile, before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unreadable_album_rows_preserve_the_discography_review_and_retry() {
    for (field, invalid) in [
        ("primary-type", "false"),
        ("secondary-types", "false"),
        ("id", r#""not-a-release-group-uuid""#),
    ] {
        for previous in [false, true] {
            let dir = sandbox(&format!("unreadable_types_{field}_{previous}"));
            let path = sources::sources_path(&dir);
            let mut layer = held();
            if previous {
                let Facts::Artist(artist) = &mut layer.records[0].facts else {
                    panic!("artist")
                };
                artist.discography = vec![KnownRelease {
                    mbid: "retained-album".into(),
                    title: "Retained album".into(),
                    first_released: None,
                    primary_type: Some("Album".into()),
                    secondary_types: Vec::new(),
                }];
                artist.discography_fetched_at = Some(17);
            }
            let record = &layer.records[0];
            layer.set_review(sources::SourceReview {
                entity: record.entity(),
                source: record.source.clone(),
                source_id: record.source_id.clone(),
                decision: sources::ReviewDecision::Accepted,
                reviewed_at: 18,
            });
            sources::save(&layer, &path).unwrap();
            let before = layer.clone();
            let bytes = std::fs::read(&path).unwrap();
            let mut row = aede_core::json::parse(
                r#"{"id":"00000000-0000-4000-8000-000000000002","title":"Bitches Brew","primary-type":"Album","secondary-types":[]}"#,
            )
            .unwrap();
            row.set(field, aede_core::json::parse(invalid).unwrap());
            let mut reply = Json::obj();
            reply.set("release-group-count", 1u32.into());
            reply.set("release-groups", Json::Arr(vec![row]));
            let mut transport = Canned {
                answers: vec![Ok(reply.to_string_compact())],
                asked: Vec::new(),
            };
            run(
                &shelf(),
                &mut transport,
                &[],
                &mut layer,
                &path,
                &asked(previous),
            )
            .unwrap();
            assert_eq!(transport.asked.len(), 1);
            assert_eq!(layer, before, "{field}={invalid}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let mut retry = Canned {
                answers: vec![Ok(PAGE_EMPTY.into())],
                asked: Vec::new(),
            };
            run(
                &shelf(),
                &mut retry,
                &[],
                &mut layer,
                &path,
                &asked(previous),
            )
            .unwrap();
            assert_eq!(retry.asked.len(), 1);
            assert!(discography_of(&layer).is_empty());
            assert_eq!(layer.reviews, before.reviews);
            assert_eq!(
                waiting(&shelf(), &sources::load_all(&path).unwrap().unwrap()),
                0
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn a_complete_empty_discography_is_reused_after_reload() {
    let dir = sandbox("completed_empty");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let mut first = Canned {
        answers: vec![Ok(PAGE_EMPTY.into())],
        asked: Vec::new(),
    };
    run(&shelf(), &mut first, &[], &mut layer, &path, &asked(false)).unwrap();
    assert_eq!(first.asked.len(), 1);
    assert!(discography_of(&layer).is_empty());
    let mut reloaded = sources::load(&path).unwrap().unwrap();
    let mut second = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut second,
        &[],
        &mut reloaded,
        &path,
        &asked(false),
    )
    .unwrap();
    assert!(
        second.asked.is_empty(),
        "a complete empty answer must be reused after reopening the store"
    );
    assert_eq!(waiting(&shelf(), &reloaded), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_full_refresh_can_change_a_cached_discography_between_empty_and_populated() {
    let dir = sandbox("empty_then_full");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_EMPTY.into())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .unwrap();
    assert_eq!(waiting(&shelf(), &layer), 0);
    let mut full = Canned {
        answers: vec![Ok(PAGE_ONE.into()), Ok(PAGE_TWO.into())],
        asked: Vec::new(),
    };
    run(&shelf(), &mut full, &[], &mut layer, &path, &asked(true)).unwrap();
    assert_eq!(
        full.asked.len(),
        2,
        "--full must override the empty answer's cache"
    );
    assert_eq!(discography_of(&layer).len(), 3);
    assert_eq!(waiting(&shelf(), &layer), 0);
    let mut empty_again = Canned {
        answers: vec![Ok(PAGE_EMPTY.into())],
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut empty_again,
        &[],
        &mut layer,
        &path,
        &asked(true),
    )
    .unwrap();
    assert_eq!(empty_again.asked.len(), 1);
    let reloaded = sources::load(&path).unwrap().unwrap();
    assert!(
        discography_of(&reloaded).is_empty(),
        "a new complete empty answer replaces the earlier albums"
    );
    assert_eq!(
        waiting(&shelf(), &reloaded),
        0,
        "the new empty answer stays cached"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failed_refresh_preserves_a_complete_empty_answer() {
    let dir = sandbox("empty_then_failure");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_EMPTY.into())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .unwrap();
    let before = layer.clone();
    let before_file = std::fs::read(&path).unwrap();
    let mut full = Canned {
        answers: vec![
            Ok(PAGE_ONE.into()),
            Err(Refusal::Failed("transfer failed".into())),
        ],
        asked: Vec::new(),
    };
    run(&shelf(), &mut full, &[], &mut layer, &path, &asked(true)).unwrap();
    assert_eq!(full.asked.len(), 2);
    assert_eq!(
        layer, before,
        "a failed second page must preserve the earlier complete answer"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before_file);
    assert_eq!(
        waiting(&shelf(), &layer),
        0,
        "the previous successful empty answer stays cached"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_changed_total_cannot_mark_an_incomplete_refresh_as_complete() {
    let dir = sandbox("changed_total");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_EMPTY.into())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .unwrap();
    let before = layer.clone();
    let mut full = Canned {
        answers: vec![
            Ok(PAGE_ONE.into()),
            Ok(r#"{"release-group-count":2,"release-groups":[]}"#.into()),
        ],
        asked: Vec::new(),
    };
    run(&shelf(), &mut full, &[], &mut layer, &path, &asked(true)).unwrap();
    assert_eq!(full.asked.len(), 2);
    assert_eq!(
        layer, before,
        "a changed total must not certify a partial list as complete"
    );
    assert_eq!(sources::load(&path).unwrap().unwrap(), before);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_old_empty_discography_is_requested_once() {
    let dir = sandbox("old_empty");
    let path = sources::sources_path(&dir);
    let old = format!(
        r#"{{"format_version":{},"records":[
        {{"entity":"artist:miles davis","source":"musicbrainz","source_id":"561d854a-0000-4000-8000-000000000001",
         "confidence":"identified","fetched_at":1,"facts":{{"discography":[]}}}}
    ]}}"#,
        sources::SOURCES_FORMAT_VERSION
    );
    let mut layer = sources::from_json(&aede_core::json::parse(&old).unwrap()).unwrap();
    assert_eq!(
        waiting(&shelf(), &layer),
        1,
        "a legacy empty list has not yet proved a completed browse"
    );
    let mut first = Canned {
        answers: vec![Ok(PAGE_EMPTY.into())],
        asked: Vec::new(),
    };
    run(&shelf(), &mut first, &[], &mut layer, &path, &asked(false)).unwrap();
    assert_eq!(first.asked.len(), 1);
    let reloaded = sources::load(&path).unwrap().unwrap();
    assert_eq!(
        waiting(&shelf(), &reloaded),
        0,
        "only the first successful browse is needed to upgrade the old empty list"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_old_nonempty_discography_stays_cached() {
    let mut layer = held();
    let Facts::Artist(facts) = &mut layer.records[0].facts else {
        panic!("artist facts");
    };
    facts.discography = musicbrainz::discography(&aede_core::json::parse(PAGE_ONE).unwrap()).0;
    let encoded = sources::to_json(&layer);
    let reloaded = sources::from_json(&encoded).unwrap();
    assert_eq!(
        waiting(&shelf(), &reloaded),
        0,
        "the completion marker must remain optional for older nonempty answers"
    );
}

#[test]
fn a_first_failed_discography_attempt_is_not_cached() {
    let dir = sandbox("first_failure");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let before = layer.clone();
    let mut full = Canned {
        answers: vec![
            Ok(PAGE_ONE.into()),
            Err(Refusal::Failed("transfer failed".into())),
        ],
        asked: Vec::new(),
    };
    run(&shelf(), &mut full, &[], &mut layer, &path, &asked(false)).unwrap();
    assert_eq!(full.asked.len(), 2);
    assert_eq!(layer, before);
    assert_eq!(
        waiting(&shelf(), &layer),
        1,
        "an incomplete first attempt must be offered again"
    );
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_accepted_discography_match_retains_its_original_confidence() {
    let dir = sandbox("reviewed_identity");
    let catalog = shelf();
    let mut layer = held();
    layer.records[0].confidence = Confidence::Matched(85);
    assert!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            false
        )
        .is_empty()
    );
    let id = layer.review_items(&catalog)[0].id.clone();
    layer
        .decide(&catalog, &id, sources::ReviewDecision::Accepted, 2)
        .unwrap();
    let mut transport = Canned {
        answers: vec![Ok(PAGE_ONE.into()), Ok(PAGE_TWO.into())],
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .unwrap();
    assert_eq!(transport.asked.len(), 2);
    assert_eq!(
        layer.records[0].confidence,
        Confidence::Matched(85),
        "browsing a proposed identity does not upgrade the original name match"
    );
    assert_eq!(discography_of(&layer).len(), 3);
    layer
        .decide(&catalog, &id, sources::ReviewDecision::Rejected, 3)
        .unwrap();
    assert!(
        targets(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            true
        )
        .is_empty()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_current_artist_rejection_cannot_be_bypassed_by_a_legacy_discography() {
    let mut catalog = shelf();
    let mut layer = held();
    let current = layer.records[0].entity();
    let legacy_id = layer.records[0].source_id.clone().unwrap();
    let canonical = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    catalog.artists[0].mbid = Some(legacy_id.clone());
    layer.records[0].key = format!("mbid:{legacy_id}");
    let Facts::Artist(legacy) = &mut layer.records[0].facts else {
        unreachable!();
    };
    legacy.discography = musicbrainz::discography(&aede_core::json::parse(PAGE_ONE).unwrap()).0;
    let checked = |layer: &Sources, available: bool| {
        let candidates = targets(&catalog, layer, &[], &super::super::fetch::EVERYTHING, true);
        assert_eq!(candidates.len(), usize::from(available));
        assert_eq!(
            aede_core::missing::has_browsed_discography(&catalog, layer),
            available
        );
        assert_eq!(
            absent(&catalog, layer, &[], false).len(),
            usize::from(available)
        );
    };
    checked(&layer, true);

    let reject = |id: &str| sources::SourceReview {
        entity: current.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(id.into()),
        decision: sources::ReviewDecision::Rejected,
        reviewed_at: 4,
    };
    let mut detached = layer.clone();
    detached.set_review(reject(&legacy_id.to_ascii_uppercase()));
    checked(&detached, false);

    layer.set_review(reject(canonical));
    checked(&layer, true);
    layer.set(SourceRecord {
        key: current.key,
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(canonical.into()),
        fetched_at: 2,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            lookup_mbid: Some(legacy_id),
            ..Default::default()
        }),
    });
    let reloaded = sources::from_json(&sources::to_json(&layer)).unwrap();
    checked(&reloaded, false);
}

#[test]
fn a_failed_discography_page_preserves_the_last_complete_answer() {
    let dir = sandbox("malformed_page");
    let mut layer = held();
    let (known, _) = musicbrainz::discography(&aede_core::json::parse(PAGE_ONE).unwrap());
    let Facts::Artist(facts) = &mut layer.records[0].facts else {
        panic!("artist")
    };
    facts.discography = known;
    let before = layer.clone();
    let mut transport = Canned {
        answers: vec![Ok("{}".into())],
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(true),
    )
    .unwrap();
    assert_eq!(
        layer, before,
        "malformed data must not replace a known complete discography"
    );
    assert!(!sources::sources_path(&dir).exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_page_with_an_unnamed_album_does_not_replace_the_saved_discography() {
    let dir = sandbox("unnamed_group");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let Facts::Artist(facts) = &mut layer.records[0].facts else {
        unreachable!();
    };
    facts.discography = musicbrainz::discography(&aede_core::json::parse(PAGE_ONE).unwrap()).0;
    facts.discography_fetched_at = Some(2);
    sources::save(&layer, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    for title in ["", r#", "title": null"#, r#", "title": "  ""#] {
        let response = format!(
            r#"{{"release-group-count":1,"release-groups":[{{"id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","primary-type":"Album"{title}}}]}}"#
        );
        let mut transport = Canned {
            answers: vec![Ok(response)],
            asked: Vec::new(),
        };
        run(
            &shelf(),
            &mut transport,
            &[],
            &mut layer,
            &path,
            &asked(true),
        )
        .unwrap();
        assert_eq!(transport.asked.len(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(layer, sources::load_all(&path).unwrap().unwrap());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_discography_continues_after_the_rows_actually_returned() {
    let dir = sandbox("paged");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let mut transport = Canned {
        answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut transport,
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .expect("the pass ran");

    assert_eq!(transport.asked.len(), 2, "asked: {:?}", transport.asked);
    assert!(
        transport.asked[0].contains("offset=0"),
        "{:?}",
        transport.asked
    );
    assert!(
        transport.asked[1].ends_with("offset=2"),
        "a short page must not skip the next release: {:?}",
        transport.asked
    );
    assert_eq!(discography_of(&layer).len(), 3, "both pages were kept");
}

#[test]
fn an_unexpected_discography_offset_preserves_the_previous_answer() {
    let dir = sandbox("wrong_offset");
    let path = sources::sources_path(&dir);
    let catalog = shelf();
    let mut layer = browsed();
    sources::save(&layer, &path).unwrap();
    let before = layer.clone();
    let bytes = std::fs::read(&path).unwrap();
    for offset in ["0", "100", "null", r#""2""#] {
        let second = format!(
            r#"{{"release-group-count":3,"release-group-offset":{offset},"release-groups":[{{"id":"00000000-0000-4000-8000-000000000004","title":"Different album","primary-type":"Album"}}]}}"#
        );
        let mut transport = Canned {
            answers: vec![Ok(PAGE_ONE.into()), Ok(second)],
            asked: Vec::new(),
        };
        run(
            &catalog,
            &mut transport,
            &[],
            &mut layer,
            &path,
            &asked(true),
        )
        .unwrap();
        assert_eq!(transport.asked.len(), 2);
        assert_eq!(layer, before, "offset={offset}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    let mut retry = Canned {
        answers: vec![
            Ok(PAGE_ONE.into()),
            Ok(r#"{"release-group-count":3,"release-group-offset":2,"release-groups":[{"id":"00000000-0000-4000-8000-000000000004","title":"Different album","primary-type":"Album"}]}"#.into()),
        ],
        asked: Vec::new(),
    };
    run(&catalog, &mut retry, &[], &mut layer, &path, &asked(true)).unwrap();
    assert_eq!(
        discography_of(&layer)[2].mbid,
        "00000000-0000-4000-8000-000000000004"
    );
    assert_eq!(sources::load_all(&path).unwrap().unwrap(), layer);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_page_that_comes_back_empty_ends_the_walk() {
    // A miscounted total from the service must not turn into a request a
    // second for ever. An empty page ends it whatever the count claims.
    let dir = sandbox("empty_page");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let mut transport = Canned {
        answers: vec![
            Ok(r#"{"release-group-count":9999,"release-groups":[
                {"id":"00000000-0000-4000-8000-000000000001","title":"One","primary-type":"Album"}]}"#
                .to_string()),
            Ok(r#"{"release-group-count":9999,"release-groups":[]}"#.to_string()),
        ],
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut transport,
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .expect("the pass ran");
    assert_eq!(transport.asked.len(), 2, "it stopped rather than looping");
}

#[test]
fn the_discography_joins_the_artists_record_and_does_not_replace_it() {
    // The layer is keyed on (entity, source): a second MusicBrainz record
    // about the same artist is not a second opinion but a lost one. The area
    // stored by the first pass has to survive this one.
    let dir = sandbox("joins");
    let path = sources::sources_path(&dir);
    let mut layer = held();
    let mut transport = Canned {
        answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
        asked: Vec::new(),
    };
    run(
        &shelf(),
        &mut transport,
        &[],
        &mut layer,
        &path,
        &asked(false),
    )
    .expect("the pass ran");

    assert_eq!(layer.records.len(), 1, "one source, one row");
    match &layer.records[0].facts {
        Facts::Artist(a) => {
            assert_eq!(
                a.area.as_deref(),
                Some("United States"),
                "what the first pass stored is still there"
            );
            assert_eq!(a.discography.len(), 3);
        }
        other => panic!("expected artist facts, got {other:?}"),
    }

    // And a second run costs nothing.
    let mut second = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(&shelf(), &mut second, &[], &mut layer, &path, &asked(false)).expect("the second pass");
    assert!(
        second.asked.is_empty(),
        "already browsed, so not browsed again"
    );
}

#[test]
fn only_what_is_absent_and_a_studio_album_is_reported() {
    let mut layer = held();
    let mut transport = Canned {
        answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
        asked: Vec::new(),
    };
    let dir = sandbox("absent");
    run(
        &shelf(),
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .expect("the pass ran");

    // One album on the shelf, matched by its release-group identifier.
    let catalog = library(&[("Kind of Blue", Some("00000000-0000-4000-8000-000000000001"))]);
    let missing = absent(&catalog, &layer, &[], false);
    let titles: Vec<&str> = missing.iter().map(|a| a.known.title.as_str()).collect();
    assert_eq!(
        titles,
        vec!["Bitches Brew"],
        "the one owned is not listed, and the live record is not a gap"
    );
    assert_eq!(missing[0].artist, "Miles Davis");
    assert_eq!(missing[0].known.year(), Some("1970"));
}

#[test]
fn a_shelf_is_recognised_by_title_when_the_tags_carry_no_identifier() {
    // Most libraries are not tagged by Picard. Falling back to the normalised
    // title is what stops the report telling someone they are missing a record
    // that is sitting in front of them — and `normalize` is the same function
    // that decides two spellings are one name everywhere else.
    let mut layer = held();
    let dir = sandbox("bytitle");
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .expect("the pass ran");

    let catalog = library(&[("Kind Of  Blue", None), ("Bitches Brew", None)]);
    assert!(
        absent(&catalog, &layer, &[], false).is_empty(),
        "different spacing and case is the same album"
    );
}

#[test]
fn an_artist_with_no_album_of_their_own_has_no_shelf_to_have_gaps_in() {
    // The report's worst failure, kept as a test. The catalog holds an artist
    // for every credit it reads — a guest on one track, a composer, one name
    // on a compilation. Being in the catalog is not having a place in the
    // library, and the first version answered otherwise: one Rolling Stones
    // track on a compilation produced their entire studio discography as
    // "missing", for every passing credit at once.
    let mut layer = held();
    let dir = sandbox("guest");
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .expect("the pass ran");

    // Miles Davis plays on one track of a compilation and has no album here:
    // the album artist is somebody else entirely.
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Various Artists");
    tags.insert("album", "Jazz Classics");
    tags.insert("title", "So What");
    let compilation = build(
        vec![ScannedFile {
            path: "/music/Compilations/Jazz Classics/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );
    assert!(
        compilation.artists.iter().any(|a| a.name == "Miles Davis"),
        "he is in the catalog — that is the whole point of the test"
    );
    assert!(
        absent(&compilation, &layer, &[], false).is_empty(),
        "and still has no shelf here, so nothing of his is missing from it"
    );
    assert_eq!(
        waiting(&compilation, &held()),
        0,
        "and he is not browsed either: the two halves have to agree on who has \
         a shelf, or the pass spends a request a second on answers the report \
         will never show"
    );

    // One album of his own, and the report has something to say again.
    let shelf = library(&[("Kind of Blue", None)]);
    assert_eq!(
        absent(&shelf, &layer, &[], false).len(),
        1,
        "a discography that was started is one that can be incomplete"
    );
}

#[test]
fn an_artist_this_catalog_cannot_place_is_not_a_shelf_with_gaps() {
    // A record kept for an artist the catalog does not hold — imported, or
    // left over from a library that has moved — would otherwise have its
    // entire discography reported as missing, which is true of a shelf that
    // never claimed to hold them and drowns the real answer.
    let mut layer = held();
    let dir = sandbox("unplaced");
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .expect("the pass ran");

    let elsewhere = library(&[("Time Out", None)]);
    // The catalog above credits its album to Miles Davis, so to make the
    // artist genuinely absent the catalog has to hold somebody else.
    let mut tags = RawTags::default();
    tags.insert("artist", "Dave Brubeck");
    tags.insert("albumartist", "Dave Brubeck");
    tags.insert("album", "Time Out");
    tags.insert("title", "Take Five");
    let other = build(
        vec![ScannedFile {
            path: "/music/Dave Brubeck/Time Out/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );
    assert!(!elsewhere.artists.is_empty());
    assert!(
        absent(&other, &layer, &[], false).is_empty(),
        "no shelf, no gaps in it"
    );
}

#[test]
fn a_record_set_aside_leaves_the_report_and_the_source_untouched() {
    // MusicBrainz types a demo, a compilation and a single as `Album` until
    // somebody says otherwise there, and this program will not overrule it —
    // the whole layer exists so that what a source said stays what they said.
    // What it will do is record that the *user* disagrees, and stop showing it.
    let mut layer = held();
    let dir = sandbox("aside");
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .expect("the pass ran");

    let catalog = shelf();
    assert_eq!(absent(&catalog, &layer, &[], false).len(), 1);

    let aside = vec![aede_core::user::SetAside {
        owner: aede_core::user::LOCAL_USER.to_string(),
        release_group: "00000000-0000-4000-8000-000000000002".to_string(),
        title: "Bitches Brew".to_string(),
        created_at: 1,
    }];
    assert!(
        absent(&catalog, &layer, &aside, false).is_empty(),
        "set aside, so no longer reported"
    );

    // And the answer itself is untouched: deleting the record would lose what
    // MusicBrainz said in order to record what the user said, when the two are
    // different claims that this program keeps apart everywhere else.
    let still = discography_of(&layer);
    assert!(
        still
            .iter()
            .any(|k| k.mbid == "00000000-0000-4000-8000-000000000002"),
        "what the source said is still held: {still:?}"
    );

    // A decision about a record nobody set aside changes nothing.
    let elsewhere = vec![aede_core::user::SetAside {
        release_group: "nothing-like-it".to_string(),
        ..aside[0].clone()
    }];
    assert_eq!(absent(&catalog, &layer, &elsewhere, false).len(), 1);
}

/// The layer after one browse of Miles Davis, for the report to read.
fn browsed() -> Sources {
    let mut layer = held();
    let dir = sandbox("browsed");
    run(
        &shelf(),
        &mut Canned {
            answers: vec![Ok(PAGE_ONE.to_string()), Ok(PAGE_TWO.to_string())],
            asked: Vec::new(),
        },
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked(false),
    )
    .expect("the pass ran");
    layer
}

/// One decision on file: Bitches Brew, set aside.
fn put_aside() -> aede_core::user::UserData {
    aede_core::user::UserData {
        set_aside: vec![aede_core::user::SetAside {
            owner: aede_core::user::LOCAL_USER.to_string(),
            release_group: "00000000-0000-4000-8000-000000000002".to_string(),
            title: "Bitches Brew".to_string(),
            created_at: 1,
        }],
        ..Default::default()
    }
}

#[test]
fn what_is_held_back_can_be_asked_for_and_says_why_it_was() {
    // `--all` means what it means on every listing here: hold nothing back. The
    // report holds back two quite different things — records MusicBrainz does
    // not type as studio albums, and records the reader set aside — and one
    // word lifts both, because they answer one question: *what am I not being
    // shown*. Every row that comes back this way carries its reason; a row that
    // reappeared unmarked would read as an ordinary missing album.
    let layer = browsed();
    let catalog = shelf();

    // Two studio albums are credited and one is on the shelf, so the ordinary
    // report has one row and the live record is not in it.
    let ordinary = absent(&catalog, &layer, &[], false);
    assert_eq!(ordinary.len(), 1);
    assert_eq!(ordinary[0].known.title, "Bitches Brew");
    assert!(
        ordinary[0].held_back.is_none(),
        "a row on the ordinary report is not held back by anything"
    );

    let all = absent(&catalog, &layer, &[], true);
    let rows: Vec<(&str, Option<&str>)> = all
        .iter()
        .map(|a| (a.known.title.as_str(), a.held_back.as_deref()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Bitches Brew", None),
            // MusicBrainz's own words, not a vocabulary of ours: the reader's
            // next move is often to go and correct the type on the page where
            // it is set.
            ("Live-Evil", Some("Album · Live")),
        ]
    );

    // The reader's own decision is the second reason, and reads as itself.
    let user = put_aside();
    assert!(
        !absent(&catalog, &layer, &user.set_aside, false)
            .iter()
            .any(|a| a.known.title == "Bitches Brew"),
        "set aside, so held back from the ordinary report"
    );
    let all = absent(&catalog, &layer, &user.set_aside, true);
    let brew = all
        .iter()
        .find(|a| a.known.title == "Bitches Brew")
        .expect("produced on request");
    assert_eq!(brew.held_back.as_deref(), Some("set aside"));
    assert!(brew.set_aside);

    // And a record can be both, in which case both are said: naming one would
    // answer half the question.
    let both = vec![aede_core::user::SetAside {
        owner: aede_core::user::LOCAL_USER.to_string(),
        release_group: "00000000-0000-4000-8000-000000000003".to_string(),
        title: "Live-Evil".to_string(),
        created_at: 1,
    }];
    let all = absent(&catalog, &layer, &both, true);
    let live = all
        .iter()
        .find(|a| a.known.title == "Live-Evil")
        .expect("still there");
    assert_eq!(live.held_back.as_deref(), Some("Album · Live, set aside"));
}

#[test]
fn a_name_given_to_list_narrows_it_and_a_name_that_reaches_nothing_says_so() {
    // `aede missing "MIKA" --list` used to list every decision on file and say
    // nothing at all about the word — the fourth time a command here swallowed
    // its argument. The matching lives in `fetch::reaches`, which is what makes
    // this the same behaviour as every other listing rather than a fourth
    // private copy of it.
    let layer = browsed();
    let catalog = shelf();
    let user = put_aside();

    let all = aside_rows(&catalog, &layer, &user, &[]);
    assert_eq!(all.len(), 1, "no name given, so nothing is narrowed away");

    // By title, and by the artist the row belongs to — the second only works
    // because the artist is resolved rather than left off the row.
    let by_title = aside_rows(&catalog, &layer, &user, &["brew".to_string()]);
    assert_eq!(by_title.len(), 1);
    let by_artist = aside_rows(&catalog, &layer, &user, &["miles".to_string()]);
    assert_eq!(by_artist.len(), 1);
    assert!(
        aside_rows(&catalog, &layer, &user, &["mika".to_string()]).is_empty(),
        "a name that reaches nothing narrows to nothing, and the command says \
         so rather than listing everything"
    );
}

#[test]
fn a_set_aside_row_names_the_artist_it_belongs_to() {
    // Kept on nothing: a set-aside is keyed on the release group, which is
    // globally unique, so the artist is derived from the discography that named
    // it. "Sweet Dreams" on its own tells a reader nothing about whose decision
    // they are looking at.
    let layer = browsed();
    let catalog = shelf();
    assert_eq!(
        whose(&catalog, &layer, "00000000-0000-4000-8000-000000000002"),
        vec!["Miles Davis".to_owned()]
    );

    // And a decision whose discography has since been forgotten still shows:
    // an undone fetch must not erase a choice the reader made.
    assert!(
        whose(
            &catalog,
            &Sources::default(),
            "00000000-0000-4000-8000-000000000002"
        )
        .is_empty()
    );
    let user = aede_core::user::UserData {
        set_aside: vec![aede_core::user::SetAside {
            owner: aede_core::user::LOCAL_USER.to_string(),
            release_group: "nobody-knows".to_string(),
            title: "Sweet Dreams".to_string(),
            created_at: 1,
        }],
        ..Default::default()
    };
    let rows = aside_rows(&catalog, &layer, &user, &[]);
    assert_eq!(rows.len(), 1, "the row survives the artist being unknown");
    assert_eq!(rows[0].1, "");
}

#[test]
fn set_aside_listing_removal_and_insertion_keep_other_owners_independent() {
    let catalog = shelf();
    let layer = browsed();
    let source_before = sources::to_json(&layer);
    let dir = sandbox("aside_owners");
    let path = aede_core::user::user_path(&dir);
    let mut user = put_aside();
    let mut other = user.set_aside[0].clone();
    other.owner = "other-listener".into();
    user.set_aside.push(other.clone());
    aede_core::user::save(&user, &path).unwrap();
    let listed_owners = aside_rows(&catalog, &layer, &user, &[])
        .iter()
        .map(|(aside, _)| aside.owner.clone())
        .collect::<Vec<_>>();
    let args = crate::args::Args::parse(
        ["missing", "--forget", "--remove", "Bitches Brew"].map(str::to_string),
    );
    restore_aside(&args, &mut user, &path).unwrap();
    let restored = aede_core::user::load(&path).unwrap().unwrap();
    assert_eq!(
        (listed_owners, restored.set_aside),
        (
            vec![aede_core::user::LOCAL_USER.to_string()],
            vec![other.clone()]
        ),
        "local decisions must neither reveal nor delete another owner's choice"
    );
    assert!(aside_rows(&catalog, &layer, &user, &[]).is_empty());
    let before = std::fs::read(&path).unwrap();
    restore_aside(&args, &mut user, &path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let args =
        crate::args::Args::parse(["missing", "--forget", "Bitches Brew"].map(str::to_string));
    set_aside(&args, &catalog, &layer, &mut user, &path)
        .expect("another owner's decision must not hide a locally missing album");
    let restored = aede_core::user::load(&path).unwrap().unwrap();
    assert_eq!(restored.set_aside.len(), 2);
    assert_eq!(restored.set_aside[0], other);
    assert_eq!(restored.set_aside[1].owner, aede_core::user::LOCAL_USER);
    assert_eq!(
        restored.set_aside[1].release_group,
        "00000000-0000-4000-8000-000000000002"
    );
    assert_eq!(sources::to_json(&layer), source_before);
}

#[test]
fn putting_an_album_back_requires_one_group_when_titles_are_ambiguous() {
    let first = "abcdef01-2345-4678-9abc-abcdef012345";
    let second = "abcdef01-2345-4678-9abc-abcdef012346";
    let dir = sandbox("ambiguous_restore");
    let path = aede_core::user::user_path(&dir);
    let mut user = aede_core::user::UserData::default();
    for (owner, group) in [
        (aede_core::user::LOCAL_USER, first),
        (aede_core::user::LOCAL_USER, second),
        ("other-listener", first),
    ] {
        user.set_aside.push(aede_core::user::SetAside {
            owner: owner.into(),
            release_group: group.into(),
            title: "Shared Album Title".into(),
            created_at: 1,
        });
    }
    aede_core::user::save(&user, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let restore = |value: &str| {
        crate::args::Args::parse(["missing", "--forget", "--remove", value].map(str::to_string))
    };
    let ambiguous = restore_aside(&restore("Shared Album Title"), &mut user, &path)
        .unwrap_err()
        .to_string();
    assert!(ambiguous.contains(first) && ambiguous.contains(second));
    assert_eq!(user.set_aside.len(), 3);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    restore_aside(&restore(&first.to_ascii_uppercase()), &mut user, &path).unwrap();
    assert_eq!(user.set_aside.len(), 2);
    assert_eq!(user.set_aside[0].release_group, second);
    assert_eq!(user.set_aside[1].owner, "other-listener");
    restore_aside(&restore("Shared Album"), &mut user, &path).unwrap();
    assert_eq!(user.set_aside.len(), 1);
    assert_eq!(user.set_aside[0].owner, "other-listener");
    assert_eq!(user.set_aside[0].release_group, first);
    assert_eq!(
        aede_core::user::load(&path).unwrap().unwrap().set_aside,
        user.set_aside
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn saved_missing_decisions_can_be_listed_before_scanning_or_with_unreadable_analyses() {
    let dir = sandbox("list_aside_without_analyses");
    let user_path = aede_core::user::user_path(&dir);
    aede_core::user::save(&put_aside(), &user_path).unwrap();
    let before = std::fs::read(&user_path).unwrap();
    let arguments = crate::args::Args::parse([
        "missing".into(),
        "--list".into(),
        format!("--data={}", dir.display()),
        "00000000-0000-4000-8000-000000000002".into(),
    ]);
    assert!(missing(&arguments).is_ok());

    aede_core::store::save_catalog_only(&shelf(), &aede_core::store::catalog_path(&dir)).unwrap();
    let analyses_path = aede_core::conclusions::conclusions_path(&dir);
    std::fs::write(&analyses_path, b"{ unreadable analyses").unwrap();
    assert!(missing(&arguments).is_ok());
    assert_eq!(std::fs::read(&user_path).unwrap(), before);
    assert_eq!(
        std::fs::read(analyses_path).unwrap(),
        b"{ unreadable analyses"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn symbolic_titles_can_be_set_aside_and_restored_without_catalogue_data() {
    let (catalog, mut held) = joint_album_discographies(false);
    let group = "11111111-1111-4111-8111-111111111111";
    for record in &mut held.records {
        if let Facts::Artist(facts) = &mut record.facts
            && facts.discography[0].mbid == group
        {
            facts.discography[0].title = "!!!".into();
        }
    }
    let dir = sandbox("symbolic_set_aside");
    let path = aede_core::user::user_path(&dir);
    let source_path = sources::sources_path(&dir);
    std::fs::write(&source_path, "{").unwrap();
    let mut user = aede_core::user::UserData::default();
    let select = crate::args::Args::parse(["missing", "--forget", "!!!"].map(str::to_string));
    set_aside(&select, &catalog, &held, &mut user, &path).unwrap();
    assert_eq!(user.set_aside[0].release_group, group);
    let restore = crate::args::Args::parse([
        "missing".to_string(),
        "--forget".into(),
        "--remove".into(),
        format!("--data={}", dir.display()),
        "!!!".into(),
    ]);
    missing(&restore).unwrap();
    assert!(
        aede_core::user::load(&path)
            .unwrap()
            .unwrap()
            .set_aside
            .is_empty()
    );
    assert_eq!(std::fs::read_to_string(source_path).unwrap(), "{");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_artist_with_no_identifier_cannot_be_browsed() {
    let mut layer = Sources::default();
    layer.set(SourceRecord {
        key: "someone".to_string(),
        source: sources::MUSICBRAINZ.to_string(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::matched(80),
        facts: Facts::Artist(ArtistFacts::default()),
    });
    assert_eq!(waiting(&shelf(), &layer), 0, "nothing to browse by");
}

fn joint_album_discographies(same_group: bool) -> (Catalog, Sources) {
    let files = ["First Artist", "Second Artist"]
        .into_iter()
        .enumerate()
        .map(|(index, artist)| {
            let mut tags = RawTags::default();
            tags.insert("artist", artist);
            tags.insert("albumartist", artist);
            tags.insert("album", format!("Owned Album {index}"));
            tags.insert("title", "Owned Track");
            ScannedFile {
                path: format!("/music/{artist}/owned.flac"),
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
    let catalog = build(files, vec!["/music".into()], 1, &[]);
    let mut held = Sources::default();
    for (index, artist) in catalog.artists.iter().enumerate() {
        held.set(SourceRecord {
            key: artist.key.clone(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(format!("00000000-0000-4000-8000-{:012}", index + 1)),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                discography: vec![KnownRelease {
                    mbid: if index == 0 || same_group {
                        "11111111-1111-4111-8111-111111111111"
                    } else {
                        "22222222-2222-4222-8222-222222222222"
                    }
                    .into(),
                    title: "Joint Album".into(),
                    first_released: Some("2020".into()),
                    primary_type: Some("Album".into()),
                    secondary_types: vec![],
                }],
                discography_fetched_at: Some(1),
                ..Default::default()
            }),
        });
    }
    (catalog, held)
}

#[test]
fn m1_strict_audit_joint_album_is_one_set_aside_candidate_without_collapsing_namesakes() {
    for same_group in [true, false] {
        let (catalog, held) = joint_album_discographies(same_group);
        let source_before = sources::to_json(&held);
        let dir = sandbox(if same_group {
            "joint_album"
        } else {
            "namesakes"
        });
        let path = aede_core::user::user_path(&dir);
        let mut user = aede_core::user::UserData::default();
        aede_core::user::save(&user, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let args =
            crate::args::Args::parse(["missing", "--forget", "Joint Album"].map(str::to_string));
        let result = set_aside(&args, &catalog, &held, &mut user, &path);
        assert_eq!(
            result.is_ok(),
            same_group,
            "same_group={same_group}: {result:?}"
        );
        if same_group {
            assert_eq!(user.set_aside.len(), 1);
            assert_eq!(
                user.set_aside[0].release_group,
                "11111111-1111-4111-8111-111111111111"
            );
            assert!(absent(&catalog, &held, &local_asides(&user), false).is_empty());
            assert_eq!(
                aede_core::user::load(&path).unwrap().unwrap().set_aside,
                user.set_aside
            );
        } else {
            let first = "11111111-1111-4111-8111-111111111111";
            let second = "22222222-2222-4222-8222-222222222222";
            let error = result.unwrap_err().to_string();
            assert!(error.contains(first) && error.contains(second));
            assert!(user.set_aside.is_empty());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            let args =
                crate::args::Args::parse(["missing".to_string(), "--forget".into(), second.into()]);
            set_aside(&args, &catalog, &held, &mut user, &path).unwrap();
            assert_eq!(user.set_aside[0].release_group, second);
            assert!(aside_rows(&catalog, &held, &user, &[first.into()]).is_empty());
            assert_eq!(
                aside_rows(&catalog, &held, &user, &[second.into()]).len(),
                1
            );
        }
        assert_eq!(sources::to_json(&held), source_before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_set_aside_namesake_does_not_make_another_album_unambiguous() {
    let (catalog, held) = joint_album_discographies(false);
    let dir = sandbox("already_set_aside_namesake");
    let path = aede_core::user::user_path(&dir);
    let mut user = aede_core::user::UserData::default();
    let first = "11111111-1111-4111-8111-111111111111";
    let second = "22222222-2222-4222-8222-222222222222";
    let selector =
        |value: &str| crate::args::Args::parse(["missing", "--forget", value].map(str::to_string));
    set_aside(&selector(first), &catalog, &held, &mut user, &path).unwrap();
    let before = std::fs::read(&path).unwrap();

    let ambiguous = set_aside(&selector("Joint Album"), &catalog, &held, &mut user, &path)
        .unwrap_err()
        .to_string();
    assert!(ambiguous.contains(first) && ambiguous.contains(second));
    set_aside(&selector(first), &catalog, &held, &mut user, &path).unwrap();
    assert_eq!(user.set_aside.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        absent(&catalog, &held, &local_asides(&user), false)[0]
            .known
            .mbid,
        second
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn m1_strict_audit_joint_album_set_aside_listing_reaches_every_credited_artist() {
    let (catalog, held) = joint_album_discographies(true);
    let source_before = sources::to_json(&held);
    let user = aede_core::user::UserData {
        set_aside: vec![aede_core::user::SetAside {
            owner: aede_core::user::LOCAL_USER.into(),
            release_group: "11111111-1111-4111-8111-111111111111".into(),
            title: "Joint Album".into(),
            created_at: 1,
        }],
        ..Default::default()
    };
    for artist in ["First Artist", "Second Artist"] {
        let rows = aside_rows(
            &catalog,
            &held,
            &user,
            &[aede_core::text::normalize(artist)],
        );
        assert_eq!(
            rows.len(),
            1,
            "the one global decision must remain discoverable for {artist}"
        );
        assert_eq!(rows[0].0.title, "Joint Album");
    }
    for separator in [",", "Artist Second"] {
        let rows = aside_rows(&catalog, &held, &user, &[separator.into()]);
        assert!(
            rows.is_empty(),
            "the filter matched a display join: {separator}"
        );
    }
    assert_eq!(sources::to_json(&held), source_before);
}

#[test]
fn m1_strict_audit_repeated_groups_in_one_cached_discography_are_requested_again() {
    let group = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    for (index, (first, second, repeated)) in [
        (group, group, true),
        (group, other, false),
        ("legacy-group", "legacy-group", true),
        ("legacy-group", "LEGACY-GROUP", false),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = sandbox(&format!("repeated_cache_{index}"));
        let path = sources::sources_path(&dir);
        let mut layer = held();
        let Facts::Artist(facts) = &mut layer.records[0].facts else {
            panic!("artist facts")
        };
        facts.discography = [first, second]
            .into_iter()
            .map(|mbid| KnownRelease {
                mbid: mbid.into(),
                title: "A missing album".into(),
                first_released: Some("2020".into()),
                primary_type: Some("Album".into()),
                secondary_types: vec![],
            })
            .collect();
        facts.discography_fetched_at = Some(17);
        let record = &layer.records[0];
        layer.set_review(sources::SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: sources::ReviewDecision::Accepted,
            reviewed_at: 18,
        });
        sources::save(&layer, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let loaded = sources::load_all(&path).unwrap().unwrap();
        assert_eq!(
            waiting(&shelf(), &loaded),
            usize::from(repeated),
            "{first}/{second}"
        );
        let Facts::Artist(facts) = &loaded.records[0].facts else {
            panic!("artist facts")
        };
        assert_eq!(facts.discography_is_cached(), !repeated);
        assert_eq!(facts.discography.len(), if repeated { 0 } else { 2 });
        assert_eq!(facts.area.as_deref(), Some("United States"));
        assert_eq!(loaded.reviews, layer.reviews);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn m1_strict_audit_set_aside_artist_filters_preserve_group_identity_and_stored_spelling() {
    let group = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for (known, stored, matches_identity) in [
        (group, group.to_ascii_uppercase(), true),
        (group, group.to_owned(), true),
        ("legacy-group", "legacy-group".into(), true),
        ("legacy-group", "LEGACY-GROUP".into(), false),
    ] {
        let catalog = shelf();
        let mut layer = held();
        let Facts::Artist(facts) = &mut layer.records[0].facts else {
            panic!("artist facts")
        };
        facts.discography = vec![KnownRelease {
            mbid: known.into(),
            title: "Missing Album".into(),
            first_released: Some("2020".into()),
            primary_type: Some("Album".into()),
            secondary_types: vec![],
        }];
        facts.discography_fetched_at = Some(1);
        let layer = sources::from_json(&sources::to_json(&layer)).unwrap();
        let imported = aede_core::user::UserData {
            set_aside: vec![aede_core::user::SetAside {
                owner: aede_core::user::LOCAL_USER.into(),
                release_group: stored.clone(),
                title: "Missing Album".into(),
                created_at: 1,
            }],
            ..Default::default()
        };
        let user = aede_core::user::from_json(&aede_core::user::to_json(&imported)).unwrap();
        let source_before = sources::to_json(&layer);
        let user_before = aede_core::user::to_json(&user);
        assert_eq!(
            absent(&catalog, &layer, &local_asides(&user), false).len(),
            usize::from(!matches_identity),
            "the decision already uses the declared group identity"
        );
        assert_eq!(aside_rows(&catalog, &layer, &user, &[]).len(), 1);
        let rows = aside_rows(&catalog, &layer, &user, &["miles davis".into()]);
        assert_eq!(
            rows.len(),
            usize::from(matches_identity),
            "{known}/{stored}"
        );
        if matches_identity {
            assert_eq!(rows[0].1, "Miles Davis");
        }
        assert_eq!(user.set_aside[0].release_group, stored);
        assert_eq!(discography_of(&layer)[0].mbid, known);
        assert_eq!(sources::to_json(&layer), source_before);
        assert_eq!(aede_core::user::to_json(&user), user_before);
    }
}
