//! What the labels pass decides, proved without a network.
//!
//! Declared in `labels.rs` with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.

use super::*;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::sources::{Confidence, ReleaseFacts, Sources};
use aede_core::tags::RawTags;

#[test]
fn malformed_label_identifiers_do_not_supply_exact_lookups() {
    let invalid = "../label?query=other";
    let mut catalog = catalog_with_label("Columbia");
    for local in [false, true] {
        catalog.labels[0].mbid = local.then(|| invalid.into());
        let mut held = Sources::default();
        let entity = aede_core::user::EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        held.set(SourceRecord {
            key: entity.key,
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("11111111-1111-4111-8111-111111111111".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Release(ReleaseFacts {
                label: Some("Columbia".into()),
                label_mbid: Some(invalid.into()),
                ..Default::default()
            }),
        });
        let selected = targets(
            &catalog,
            &held,
            &[],
            &super::super::fetch::EVERYTHING,
            false,
        );
        assert_eq!(selected.len(), 1);
        assert!(selected[0].known_mbid.is_none(), "local={local}");
        assert!(selected[0].url().contains("/label/?query="));
    }
}

struct Canned {
    answers: Vec<aede_core::json::Json>,
    asked: Vec<String>,
}

impl Ask for Canned {
    fn get_json(
        &mut self,
        url: &str,
    ) -> Result<aede_core::json::Json, super::super::fetch::Refusal> {
        self.asked.push(url.to_string());
        Ok(self.answers.remove(0))
    }

    fn get_bytes(&mut self, _url: &str) -> Result<Vec<u8>, super::super::fetch::Refusal> {
        unreachable!("labels do not download images")
    }
}

#[test]
fn a_name_search_is_confirmed_by_lookup_and_keeps_the_wikidata_link() {
    let catalog = catalog_with_label("Columbia");
    let mut held = Sources::default();
    let mut transport = Canned {
        answers: [
            r#"{"labels":[{"id":"11111111-1111-4111-8111-111111111111","name":"Columbia","score":100}]}"#,
            r#"{"id":"11111111-1111-4111-8111-111111111111","name":"Columbia","relations":[{"type":"wikidata","url":{"resource":"https://www.wikidata.org/wiki/Q123"}}]}"#,
        ]
        .iter()
        .map(|text| aede_core::json::parse(text).expect("fixture"))
        .collect(),
        asked: Vec::new(),
    };
    let path =
        std::env::temp_dir().join(format!("aede_labels_wikidata_{}.json", std::process::id()));
    let asked = crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names: &[],
        again: false,
        dry_run: false,
        size: crate::commands::covers::DEFAULT_SIZE,
        images: false,
        fanart: Default::default(),
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
        langs: vec!["en".to_string()],
        size_requested: false,
    };
    run(&catalog, &mut transport, &[], &mut held, &path, &asked).expect("label pass");
    let _ = std::fs::remove_file(&path);
    assert_eq!(transport.asked.len(), 2);
    assert!(transport.asked[1].contains("inc=url-rels"));
    let Facts::Label(facts) = &held.records[0].facts else {
        panic!("label facts");
    };
    assert_eq!(
        facts.wikidata.as_deref(),
        Some("https://www.wikidata.org/wiki/Q123")
    );
}

#[test]
fn malformed_label_search_identifiers_cannot_hide_a_valid_candidate_or_be_selected_alone() {
    let catalog = catalog_with_label("Columbia");
    let target = targets_over(&catalog, &Sources::default(), false).remove(0);
    let answer = aede_core::json::parse(r#"{"labels":[{"id":"not-a-musicbrainz-id","name":"Columbia","score":100},{"id":"11111111-1111-4111-8111-111111111111","name":"Columbia","score":95}]}"#).unwrap();
    let (candidate, confidence) = target.read(&answer).unwrap();
    assert_eq!(candidate.mbid, "11111111-1111-4111-8111-111111111111");
    assert_eq!(confidence, Confidence::Matched(95));
    let alone = aede_core::json::parse(
        r#"{"labels":[{"id":"not-a-musicbrainz-id","name":"Columbia","score":100}]}"#,
    )
    .unwrap();
    assert!(target.read(&alone).is_err());
}

#[test]
fn a_merged_label_search_result_retains_its_match_and_receives_biography_links() {
    let catalog = catalog_with_label("Columbia");
    let mut held = Sources::default();
    let matched = "11111111-1111-4111-8111-111111111111";
    let mut transport = Canned {
        answers: [
            format!(r#"{{"labels":[{{"id":"{matched}","name":"Columbia","score":100}}]}}"#),
            r#"{"id":"22222222-2222-4222-8222-222222222222","name":"Columbia","relations":[{"type":"wikidata","url":{"resource":"https://www.wikidata.org/wiki/Q123"}}]}"#.into(),
        ].iter().map(|text| aede_core::json::parse(text).unwrap()).collect(),
        asked: Vec::new(),
    };
    let path = std::env::temp_dir().join(format!("aede_labels_merged_{}.json", std::process::id()));
    let asked = crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names: &[],
        again: false,
        dry_run: false,
        size: crate::commands::covers::DEFAULT_SIZE,
        images: false,
        fanart: Default::default(),
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
        langs: vec!["en".into()],
        size_requested: false,
    };
    run(&catalog, &mut transport, &[], &mut held, &path, &asked).unwrap();
    let entity = EntityRef::of(&catalog, EntityKind::Label, catalog.labels[0].id).unwrap();
    let record = held
        .get(&entity, sources::MUSICBRAINZ)
        .expect("a merged lookup must not discard the name match");
    assert_eq!(
        record.source_id.as_deref(),
        Some("22222222-2222-4222-8222-222222222222")
    );
    assert_eq!(record.musicbrainz_lookup_alias(), Some(matched));
    assert_eq!(record.confidence, Confidence::matched(95));
    let Facts::Label(facts) = &record.facts else {
        panic!("label");
    };
    assert_eq!(
        facts.wikidata.as_deref(),
        Some("https://www.wikidata.org/wiki/Q123")
    );
    assert_eq!(transport.asked.len(), 2);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_redirected_known_label_lookup_keeps_its_identity_and_review() {
    let queried = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let unrelated = "33333333-3333-4333-8333-333333333333";
    for tagged in [false, true] {
        for previous_id in [queried, canonical, unrelated] {
            for decision in [
                None,
                Some(sources::ReviewDecision::Accepted),
                Some(sources::ReviewDecision::Rejected),
            ] {
                let mut catalog = catalog_with_label("Example Records");
                if tagged {
                    catalog.labels[0].mbid = Some(queried.into());
                }
                let entity =
                    EntityRef::of(&catalog, EntityKind::Label, catalog.labels[0].id).unwrap();
                let mut held = Sources::default();
                if !tagged {
                    let release =
                        EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id)
                            .unwrap();
                    held.set(release_record(
                        &release.key,
                        "Example Records",
                        Some(queried),
                    ));
                }
                held.set(SourceRecord {
                    key: entity.key.clone(),
                    source: sources::MUSICBRAINZ.into(),
                    source_id: Some(previous_id.into()),
                    fetched_at: 1,
                    confidence: Confidence::matched(95),
                    facts: Facts::Label(LabelFacts::default()),
                });
                if let Some(decision) = decision {
                    held.set_review(sources::SourceReview {
                        entity: entity.clone(),
                        source: sources::MUSICBRAINZ.into(),
                        source_id: Some(previous_id.into()),
                        decision,
                        reviewed_at: 17,
                    });
                }
                let path = std::env::temp_dir().join(format!(
                    "aede_label_lookup_redirect_{}_{tagged}_{previous_id}_{decision:?}.json",
                    std::process::id()
                ));
                let asked = crate::commands::fetch::Asked {
                    scope: &crate::commands::fetch::EVERYTHING,
                    names: &[],
                    again: true,
                    dry_run: false,
                    size: crate::commands::covers::DEFAULT_SIZE,
                    images: false,
                    fanart: Default::default(),
                    key: None,
                    acoustid_user_key: None,
                    portrait_key: None,
                    langs: vec!["en".into()],
                    size_requested: false,
                };
                for returned in [canonical, unrelated] {
                    let answer = aede_core::json::parse(&format!(
                        r#"{{"id":"{returned}","name":"Example Records","relations":[{{"type":"wikidata","url":{{"resource":"https://www.wikidata.org/wiki/Q123"}}}}]}}"#
                    )).unwrap();
                    let mut transport = Canned {
                        answers: vec![answer],
                        asked: Vec::new(),
                    };
                    run(&catalog, &mut transport, &[], &mut held, &path, &asked).unwrap();
                    held = sources::load_all(&path).unwrap().unwrap();
                    let record = held.get(&entity, sources::MUSICBRAINZ).unwrap();
                    let retained = if previous_id == queried || previous_id == canonical {
                        decision
                    } else {
                        None
                    };
                    assert_eq!(
                        held.review_for(record)
                            .map(|review| (review.decision, review.reviewed_at)),
                        retained.map(|decision| (decision, 17)),
                        "a merged lookup keeps only the queried identity's decision"
                    );
                    assert_eq!(
                        held.is_trusted(&catalog, record),
                        retained != Some(sources::ReviewDecision::Rejected),
                        "the queried alias must not turn an exact label lookup into a conflict"
                    );
                    let mut retagged = catalog.clone();
                    retagged.labels[0].mbid = Some(returned.into());
                    let reloaded = sources::load_all(&path).unwrap().unwrap();
                    let retagged_record = reloaded.get(&entity, sources::MUSICBRAINZ).unwrap();
                    assert_eq!(
                        reloaded.is_trusted(&retagged, retagged_record),
                        retained != Some(sources::ReviewDecision::Rejected),
                        "the canonical ID confirmed by that lookup remains usable after retagging"
                    );
                    assert_eq!(record.source_id.as_deref(), Some(returned));
                    assert_eq!(record.musicbrainz_lookup_alias(), Some(queried));
                    let resolved = held.label_identities(&catalog);
                    if retained == Some(sources::ReviewDecision::Rejected) {
                        assert!(resolved.is_empty());
                    } else {
                        assert_eq!(resolved.len(), 1);
                        assert_eq!(resolved[0].mbid, returned);
                    }
                    assert_eq!(
                        super::super::summaries::waiting(&held, Some(&catalog), &["en".into()]),
                        usize::from(retained != Some(sources::ReviewDecision::Rejected)),
                        "only a usable identity can supply the biography link"
                    );
                    assert!(transport.asked[0].contains(&format!("/label/{queried}?")));
                    assert_eq!(transport.asked.len(), 1);
                    let Facts::Label(facts) = &record.facts else {
                        panic!("label facts");
                    };
                    assert_eq!(
                        facts.wikidata.as_deref(),
                        Some("https://www.wikidata.org/wiki/Q123")
                    );
                }
                std::fs::remove_file(path).unwrap();
            }
        }
    }
}

/// A one-album catalog whose release is tagged with the given label.
fn catalog_with_label(label: &str) -> Catalog {
    catalog_with_label_and_albums(label, &["Kind of Blue"])
}

fn catalog_with_label_and_albums(label: &str, albums: &[&str]) -> Catalog {
    build(
        albums
            .iter()
            .map(|&album| {
                let mut tags = RawTags::default();
                tags.insert("artist", "Miles Davis");
                tags.insert("albumartist", "Miles Davis");
                tags.insert("album", album);
                tags.insert("title", "So What");
                tags.insert("label", label);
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
            .collect(),
        vec!["/music".to_string()],
        1,
        &[],
    )
}

/// A `Facts::Release` record, as a release lookup would leave it, naming the
/// given label and — when one is given — its identifier.
fn release_record(key: &str, label: &str, label_mbid: Option<&str>) -> SourceRecord {
    SourceRecord {
        key: key.to_string(),
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("release-mbid".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            label: Some(label.to_string()),
            label_mbid: label_mbid.map(str::to_string),
            ..Default::default()
        }),
    }
}

/// [`targets`] over the whole library, unnarrowed — the shape every test
/// below wants, `again` aside.
fn targets_over(catalog: &Catalog, held: &Sources, again: bool) -> Vec<Target> {
    targets(
        catalog,
        held,
        &[],
        &crate::commands::fetch::EVERYTHING,
        again,
    )
}

#[test]
fn a_label_with_no_release_lookup_yet_is_a_target_with_no_known_identifier() {
    let catalog = catalog_with_label("Columbia");
    let held = Sources::default();
    let list = targets_over(&catalog, &held, false);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "Columbia");
    assert!(
        list[0].known_mbid.is_none(),
        "nothing has named this label's identifier yet, so this asks a search"
    );
}

#[test]
fn conflicting_passive_label_ids_require_a_search_instead_of_an_arbitrary_exact_lookup() {
    let catalog = catalog_with_label_and_albums("Columbia", &["First", "Second", "Third"]);
    let [first_release, second_release, third_release] =
        ["First", "Second", "Third"].map(|title| {
            let release = catalog
                .releases
                .iter()
                .find(|release| release.title == title)
                .unwrap();
            EntityRef::of(&catalog, EntityKind::Release, release.id)
                .unwrap()
                .key
        });
    let known = |held: &Sources| {
        known_mbids(&catalog, held, &held.edition_sources(&catalog))
            .remove("columbia")
            .flatten()
    };
    let first = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let second = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let response = aede_core::json::parse(&format!(
        r#"{{"labels":[{{"id":"{first}","name":"Columbia","score":100}}]}}"#
    ))
    .unwrap();
    for (left, right) in [(first, second), (second, first)] {
        let mut held = Sources::default();
        held.set(release_record(&first_release, "Columbia", Some(left)));
        held.set(release_record(&second_release, "Columbia", Some(right)));
        let target = targets_over(&catalog, &held, false).remove(0);
        assert!(target.known_mbid.is_none(), "{left} versus {right}");
        assert!(target.url().contains("/label/?query="));
        let (candidate, confidence) = target.read(&response).unwrap();
        assert_eq!(candidate.mbid, first);
        assert_eq!(confidence, Confidence::Matched(95));
    }
    let mut held = Sources::default();
    held.set(release_record(&first_release, "Columbia", Some(first)));
    let mut other = release_record(&second_release, "Columbia", Some(second));
    other.confidence = Confidence::matched(90);
    held.set(other.clone());
    assert_eq!(known(&held).as_deref(), Some(first));
    for (decision, expected) in [
        (sources::ReviewDecision::Accepted, None),
        (sources::ReviewDecision::Rejected, Some(first)),
    ] {
        held.set_review(sources::SourceReview {
            entity: other.entity(),
            source: other.source.clone(),
            source_id: other.source_id.clone(),
            decision,
            reviewed_at: 2,
        });
        assert_eq!(known(&held).as_deref(), expected);
    }
    let upper = first.to_uppercase();
    held.set(release_record(&third_release, "Columbia", Some(&upper)));
    assert!(known(&held).unwrap().eq_ignore_ascii_case(first));
}

#[test]
fn known_mbid_finds_the_identifier_a_release_lookup_already_named() {
    let catalog = catalog_with_label("Columbia");
    let local = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut held = Sources::default();
    held.set(release_record(
        "another artist|another album|music/another album",
        "Columbia",
        Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
    ));
    assert!(targets_over(&catalog, &held, false)[0].known_mbid.is_none());
    held.set(release_record(
        &local.key,
        "Columbia",
        Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
    ));
    let list = targets_over(&catalog, &held, false);
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].known_mbid.as_deref(),
        Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
        "a release this catalog looked up already named this label's identifier"
    );
}

#[test]
fn known_mbid_ignores_a_release_naming_a_different_label() {
    let catalog = catalog_with_label("Columbia");
    let local = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut held = Sources::default();
    held.set(release_record(
        &local.key,
        "EMI",
        Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
    ));
    let list = targets_over(&catalog, &held, false);
    assert_eq!(list.len(), 1);
    assert!(
        list[0].known_mbid.is_none(),
        "the identifier on record names a different label"
    );
}

#[test]
fn release_evidence_preserves_literal_symbol_only_label_names() {
    let catalog = catalog_with_label(" ?! ");
    let reference = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let exact = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut held = Sources::default();
    held.set(release_record(&reference.key, " !? ", Some(exact)));
    assert!(targets_over(&catalog, &held, false)[0].known_mbid.is_none());

    held.set(release_record(&reference.key, " ?! ", Some(exact)));
    let target = targets_over(&catalog, &held, false).remove(0);
    assert_eq!(target.known_mbid.as_deref(), Some(exact));
    assert!(target.url().contains(&format!("/label/{exact}?")));
}

#[test]
fn a_retained_label_credit_cannot_follow_a_retagged_edition_in_the_same_group() {
    let edition = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let alias = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let replacement = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let group = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    let label = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    let mut catalog = catalog_with_label("Columbia");
    catalog.releases[0].release_group_mbid = Some(group.into());
    let reference = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut record = release_record(&reference.key, "Columbia", Some(label));
    record.source_id = Some(group.into());
    let Facts::Release(facts) = &mut record.facts else {
        unreachable!();
    };
    facts.edition_mbid = Some(edition.into());
    facts.edition_lookup_mbid = Some(alias.into());
    facts.relationships_complete = true;
    let mut held = Sources::default();
    held.set(record);

    for (tag, expected) in [
        (edition, Some(label)),
        (alias, Some(label)),
        (replacement, None),
    ] {
        catalog.releases[0].mbid = Some(tag.to_ascii_uppercase());
        assert!(
            held.is_trusted(&catalog, &held.records[0]),
            "the group still agrees"
        );
        let target = targets_over(&catalog, &held, false).remove(0);
        assert_eq!(target.known_mbid.as_deref(), expected, "edition {tag}");
    }
}

#[test]
fn a_pressing_without_an_exact_identifier_cannot_identify_a_label_on_a_known_edition() {
    let edition = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let group = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    let label = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    let mut catalog = catalog_with_label("Columbia");
    catalog.releases[0].release_group_mbid = Some(group.into());
    catalog.releases[0].mbid = Some(edition.into());
    let release = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    for (captured, expected) in [
        (None, None),
        (Some("legacy"), None),
        (Some(edition), Some(label)),
    ] {
        let mut record = release_record(&release.key, "Columbia", Some(label));
        record.source_id = Some(group.into());
        let Facts::Release(facts) = &mut record.facts else {
            unreachable!();
        };
        facts.edition_mbid = captured.map(str::to_owned);
        let held = Sources {
            records: vec![record],
            ..Default::default()
        };
        assert!(
            held.is_trusted(&catalog, &held.records[0]),
            "the group still agrees"
        );
        assert_eq!(
            targets_over(&catalog, &held, false)[0]
                .known_mbid
                .as_deref(),
            expected
        );
    }
}

#[test]
fn known_mbid_ignores_a_release_named_but_with_no_identifier() {
    // Passive capture only fills `label_mbid` when the very same `label-info`
    // entry carried one — plenty of releases name a label and nothing else.
    let catalog = catalog_with_label("Columbia");
    let mut held = Sources::default();
    let local = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    held.set(release_record(&local.key, "Columbia", None));
    let list = targets_over(&catalog, &held, false);
    assert_eq!(list.len(), 1);
    assert!(list[0].known_mbid.is_none());
}

#[test]
fn a_release_label_identifier_requires_trust_before_it_can_identify_a_label() {
    let catalog = catalog_with_label("Columbia");
    let release = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id)
        .expect("local release");
    let mut record = release_record(
        &release.key,
        "Columbia",
        Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
    );
    record.confidence = Confidence::matched(95);
    let mut held = Sources::default();
    held.set(record.clone());
    assert!(targets_over(&catalog, &held, false)[0].known_mbid.is_none());

    let selector = held.review_items(&catalog)[0].id.clone();
    held.decide(&catalog, &selector, sources::ReviewDecision::Accepted, 2)
        .expect("accept exact claim");
    assert_eq!(
        targets_over(&catalog, &held, false)[0]
            .known_mbid
            .as_deref(),
        Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
    );
    held.decide(&catalog, &selector, sources::ReviewDecision::Rejected, 3)
        .expect("reject exact claim");
    assert!(targets_over(&catalog, &held, false)[0].known_mbid.is_none());

    record.confidence = Confidence::Identified;
    held.set(record);
    assert!(targets_over(&catalog, &held, false)[0].known_mbid.is_none());
    held.clear_review(&catalog, &selector)
        .expect("clear rejection");
    assert_eq!(
        targets_over(&catalog, &held, false)[0]
            .known_mbid
            .as_deref(),
        Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
    );
}

#[test]
fn a_label_already_answered_is_not_a_target_again() {
    let catalog = catalog_with_label("Columbia");
    let mut held = Sources::default();
    let entity = EntityRef::of(&catalog, EntityKind::Label, catalog.labels[0].id)
        .expect("the label is in the catalog");
    held.set(SourceRecord {
        key: entity.key,
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_string()),
        fetched_at: 1,
        confidence: Confidence::matched(90),
        facts: Facts::Label(LabelFacts::default()),
    });

    let list = targets_over(&catalog, &held, false);
    assert!(list.is_empty(), "already asked, and answered");

    let again = targets_over(&catalog, &held, true);
    assert_eq!(
        again.len(),
        1,
        "--full asks again even with an identifier on file"
    );
}

#[test]
fn ordinary_label_lookup_reopens_a_cache_for_a_corrected_exact_uuid() {
    let alias = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let canonical = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let corrected = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let mut catalog = catalog_with_label("Columbia");
    let entity = EntityRef::of(&catalog, EntityKind::Label, 0).unwrap();
    let record = SourceRecord {
        key: entity.key,
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(canonical.into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts {
            lookup_mbid: Some(alias.into()),
            ..Default::default()
        }),
    };
    let mut held = Sources {
        records: vec![record],
        ..Default::default()
    };
    for current in [alias.to_ascii_uppercase(), canonical.into()] {
        catalog.labels[0].mbid = Some(current);
        assert!(targets_over(&catalog, &held, false).is_empty());
    }
    catalog.labels[0].mbid = Some(corrected.into());
    let updated = targets_over(&catalog, &held, false);
    assert_eq!(updated.len(), 1);
    assert!(updated[0].url().contains(&format!("/label/{corrected}?")));

    catalog.labels[0].mbid = None;
    let release = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    held.set(release_record(&release.key, "Columbia", Some(corrected)));
    let updated = targets_over(&catalog, &held, false);
    assert_eq!(updated.len(), 1);
    assert!(updated[0].url().contains(&format!("/label/{corrected}?")));
}

#[test]
fn a_full_label_refresh_reuses_an_accepted_identity_without_upgrading_its_score() {
    let catalog = catalog_with_label("Example Records");
    let entity = EntityRef::of(&catalog, EntityKind::Label, 0).unwrap();
    let previous = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let current = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: entity.key.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(previous.into()),
        fetched_at: 1,
        confidence: Confidence::Matched(91),
        facts: Facts::Label(LabelFacts::default()),
    });
    assert!(targets_over(&catalog, &held, true)[0].known_mbid.is_none());
    held.set_review(sources::SourceReview {
        entity: entity.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(previous.into()),
        decision: sources::ReviewDecision::Accepted,
        reviewed_at: 2,
    });
    assert!(targets_over(&catalog, &held, false).is_empty());
    assert_eq!(
        targets_over(&catalog, &held, true)[0].known_mbid.as_deref(),
        Some(previous)
    );

    let mut transport = Canned {
        answers: vec![
            aede_core::json::parse(&format!(r#"{{"id":"{current}","name":"Example Records"}}"#))
                .unwrap(),
        ],
        asked: Vec::new(),
    };
    let path = std::env::temp_dir().join(format!("aede_label_full_{}.json", std::process::id()));
    let asked = crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names: &[],
        again: true,
        dry_run: false,
        size: crate::commands::covers::DEFAULT_SIZE,
        images: false,
        fanart: Default::default(),
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
        langs: vec!["en".into()],
        size_requested: false,
    };
    run(&catalog, &mut transport, &[], &mut held, &path, &asked).unwrap();
    let loaded = sources::load_all(&path).unwrap().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(transport.asked.len(), 1);
    assert!(transport.asked[0].contains(&format!("/label/{previous}?")));
    let record = loaded.get(&entity, sources::MUSICBRAINZ).unwrap();
    assert_eq!(record.source_id.as_deref(), Some(current));
    assert_eq!(record.musicbrainz_lookup_alias(), Some(previous));
    assert_eq!(record.confidence, Confidence::Matched(91));
    let review = loaded.review_for(record).unwrap();
    assert_eq!(review.decision, sources::ReviewDecision::Accepted);
    assert_eq!(review.reviewed_at, 2);
}

#[test]
fn a_catalog_with_no_labels_has_nothing_to_ask_about() {
    let empty = build(vec![], vec!["/music".to_string()], 1, &[]);
    let held = Sources::default();
    let list = targets_over(&empty, &held, false);
    assert!(list.is_empty());
}

#[test]
fn a_name_that_does_not_reach_the_label_leaves_it_out() {
    let catalog = catalog_with_label("Columbia");
    let held = Sources::default();
    let narrowed = targets(
        &catalog,
        &held,
        &["warner".to_string()],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    assert!(narrowed.is_empty(), "\"warner\" names a different label");

    let matching = targets(
        &catalog,
        &held,
        &["columbia".to_string()],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    assert_eq!(matching.len(), 1);
}

#[test]
fn waiting_counts_exactly_what_targets_would_ask_about() {
    let catalog = catalog_with_label("Columbia");
    let held = Sources::default();
    assert_eq!(waiting(&catalog, &held), 1);
}
