//! Language refreshes use verified provider fixtures; negative variants remove links explicitly.
use super::*;
use aede_core::json::{Json, parse};
use aede_core::model::EntityKind;
use aede_core::sources::{ArtistFacts, Confidence, LabelFacts, Prose, Sources};
use std::collections::VecDeque;

const ENTITY: &str = include_str!("../../tests/fixtures/wikipedia/nirvana-entity.json");
const FRENCH: &str = include_str!("../../tests/fixtures/wikipedia/nirvana-fr.json");
const ENGLISH: &str = include_str!("../../tests/fixtures/wikipedia/nirvana-en.json");

struct Answers {
    documents: VecDeque<Result<Json, Refusal>>,
    requested: Vec<String>,
}
impl Ask for Answers {
    fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, super::super::fetch::Refusal> {
        Err(super::super::fetch::Refusal::Failed(
            "summary fixtures never download images".into(),
        ))
    }
    fn get_json(&mut self, url: &str) -> Result<Json, super::super::fetch::Refusal> {
        self.requested.push(url.into());
        self.documents
            .pop_front()
            .unwrap_or_else(|| Err(Refusal::Failed("fixture transport failure".into())))
    }
}
fn transport(documents: &[&str]) -> Answers {
    Answers {
        documents: documents
            .iter()
            .map(|doc| Ok(parse(doc).unwrap()))
            .collect(),
        requested: Vec::new(),
    }
}
fn entity(kind: EntityKind) -> EntityRef {
    EntityRef {
        kind,
        key: "language fixture".into(),
    }
}
fn facts(kind: EntityKind, wikidata: Option<String>, summary: Option<Prose>) -> Facts {
    match kind {
        EntityKind::Artist => Facts::Artist(ArtistFacts {
            wikidata,
            summary,
            ..Default::default()
        }),
        EntityKind::Label => Facts::Label(LabelFacts {
            wikidata,
            summary,
            ..Default::default()
        }),
        _ => unreachable!(),
    }
}
fn summary(layer: &Sources, kind: EntityKind) -> Option<&Prose> {
    match &layer.get(&entity(kind), wikipedia::SOURCE)?.facts {
        Facts::Artist(facts) => facts.summary.as_ref(),
        Facts::Label(facts) => facts.summary.as_ref(),
        _ => None,
    }
}
fn initial(kind: EntityKind, language: Option<&str>) -> Sources {
    let mut layer = Sources::default();
    layer.set(SourceRecord {
        key: entity(kind).key,
        source: sources::MUSICBRAINZ.into(),
        source_id: Some("11111111-1111-4111-8111-111111111111".into()),
        confidence: Confidence::Identified,
        fetched_at: 1,
        facts: facts(
            kind,
            Some("https://www.wikidata.org/wiki/Q11649".into()),
            None,
        ),
    });
    if let Some(language) = language {
        let doc = parse(if language == "fr" { FRENCH } else { ENGLISH }).unwrap();
        let article = wikipedia::article(&parse(ENTITY).unwrap(), "Q11649", &[language]).unwrap();
        layer.set(SourceRecord {
            key: entity(kind).key,
            source: wikipedia::SOURCE.into(),
            source_id: Some("Q11649".into()),
            confidence: Confidence::Identified,
            fetched_at: 1,
            facts: facts(kind, None, wikipedia::prose(&doc, &article)),
        });
    }
    layer
}
fn exercise(
    layer: &mut Sources,
    kind: EntityKind,
    langs: &[String],
    responses: &mut Answers,
) -> std::path::PathBuf {
    let name = std::thread::current().name().unwrap().replace("::", "_");
    let dir = std::env::temp_dir().join(format!("aede_summary_language_{name}_{kind:?}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = sources::sources_path(&dir);
    sources::save(layer, &path).unwrap();
    let mut asked = super::tests::asked(false);
    asked.langs = langs.to_vec();
    run(responses, &[], langs, layer, &path, &asked, None).unwrap();
    *layer = sources::load_all(&path).unwrap().unwrap();
    dir
}

#[test]
fn summary_link_and_prose_fetch_follow_the_resolved_artist_in_the_selected_folder() {
    use aede_core::model::builder::{ScannedFile, build};
    use aede_core::tags::RawTags;

    let dir = super::super::canonical(&std::env::temp_dir()).join(format!(
        "aede_summary_resolved_artist_{}",
        std::process::id()
    ));
    let shelf = dir.join("shelf");
    let data = dir.join("data");
    std::fs::create_dir_all(&shelf).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    let mut tags = RawTags::default();
    tags.insert("artist", "Nirvana");
    tags.insert("albumartist", "Nirvana");
    tags.insert("album", "Nevermind");
    tags.insert("title", "Come as You Are");
    tags.insert("musicbrainz_artistid", id);
    tags.insert("musicbrainz_albumartistid", id);
    let catalog = build(
        vec![ScannedFile {
            path: shelf.join("01.flac").to_string_lossy().into_owned(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![shelf.to_string_lossy().into_owned()],
        1,
        &[],
    );
    let scope =
        super::super::fetch::Scope::of(&catalog, &[shelf.to_string_lossy().into_owned()]).unwrap();
    let mut layer = initial(EntityKind::Artist, None);
    let legacy = EntityRef::parse_token(&format!("artist:mbid:{id}")).unwrap();
    layer.records[0].key = legacy.key.clone();
    layer.records[0].facts = facts(EntityKind::Artist, None, None);
    let review = sources::SourceReview {
        entity: legacy.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(id.into()),
        decision: sources::ReviewDecision::Accepted,
        reviewed_at: 2,
    };
    layer.set_review(review.clone());

    let artist_response = format!(
        r#"{{"id":"{id}","name":"Nirvana","relations":[{{"type":"wikidata","url":{{"resource":"https://www.wikidata.org/wiki/Q11649"}}}}]}}"#
    );
    let mut responses = transport(&[&artist_response, ENTITY, ENGLISH]);
    let names = ["Nirvana".into()];
    let asked = super::super::fetch::Asked {
        scope: &scope,
        names: &names,
        ..super::tests::asked(false)
    };
    let path = sources::sources_path(&data);
    run(
        &mut responses,
        &[],
        &["en".into()],
        &mut layer,
        &path,
        &asked,
        Some(&catalog),
    )
    .unwrap();
    assert_eq!(responses.requested.len(), 3);
    assert!(layer.get(&legacy, wikipedia::SOURCE).is_some());
    assert_eq!(layer.reviews, [review]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_old_artist_key_cannot_trigger_another_summary_or_bypass_a_current_rejection() {
    let id = "11111111-1111-4111-8111-111111111111";
    let current = entity(EntityKind::Artist);
    let catalog = aede_core::model::Catalog {
        artists: vec![aede_core::model::Artist {
            key: current.key.clone(),
            name: "Language fixture".into(),
            mbid: Some(id.into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let langs = ["en".into()];
    let scope = &super::super::fetch::EVERYTHING;
    let mut held = initial(EntityKind::Artist, None);
    let mut legacy = held.records[0].clone();
    legacy.key = format!("mbid:{id}");
    legacy.facts = facts(EntityKind::Artist, None, None);
    held.set(legacy.clone());

    let dir = super::super::canonical(&std::env::temp_dir())
        .join(format!("aede_summary_current_key_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = sources::sources_path(&dir);
    let mut responses = transport(&[ENTITY, ENGLISH]);
    run(
        &mut responses,
        &[],
        &langs,
        &mut held,
        &path,
        &super::tests::asked(false),
        Some(&catalog),
    )
    .unwrap();
    assert_eq!(responses.requested.len(), 2);
    assert!(responses.requested[0].ends_with("Q11649.json"));
    assert!(summary(&held, EntityKind::Artist).is_some());
    assert_eq!(
        held.get(&legacy.entity(), sources::MUSICBRAINZ),
        Some(&legacy)
    );

    legacy.facts = facts(
        EntityKind::Artist,
        Some("https://www.wikidata.org/wiki/Q11649".into()),
        None,
    );
    held.records = vec![legacy];
    assert_eq!(
        targets(&held, &[], scope, false, Some(&catalog), &langs).len(),
        1
    );
    held.set_review(sources::SourceReview {
        entity: current,
        source: wikipedia::SOURCE.into(),
        source_id: Some("Q11649".into()),
        decision: sources::ReviewDecision::Rejected,
        reviewed_at: 2,
    });
    assert!(targets(&held, &[], scope, false, Some(&catalog), &langs).is_empty());
    assert_eq!(
        targets(&held, &[], scope, true, Some(&catalog), &langs).len(),
        1
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_legacy_artist_bridge_updates_and_reuses_the_current_biography() {
    let id = "11111111-1111-4111-8111-111111111111";
    let current = entity(EntityKind::Artist);
    let catalog = Catalog {
        artists: vec![aede_core::model::Artist {
            key: current.key.clone(),
            name: "Language fixture".into(),
            mbid: Some(id.into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut held = initial(EntityKind::Artist, Some("en"));
    held.records[0].key = format!("mbid:{id}");
    let former = held.records[0].entity();
    let scope = &super::super::fetch::EVERYTHING;
    assert!(targets(&held, &[], scope, false, Some(&catalog), &["en".into()]).is_empty());

    let dir = super::super::canonical(&std::env::temp_dir()).join(format!(
        "aede_summary_current_biography_{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = sources::sources_path(&dir);
    let langs = ["fr".into(), "en".into()];
    let mut responses = transport(&[ENTITY, FRENCH]);
    run(
        &mut responses,
        &[],
        &langs,
        &mut held,
        &path,
        &super::tests::asked(false),
        Some(&catalog),
    )
    .unwrap();
    assert_eq!(responses.requested.len(), 2);
    assert_eq!(summary(&held, EntityKind::Artist).unwrap().lang, "fr");
    assert!(held.get(&former, wikipedia::SOURCE).is_none());
    assert!(targets(&held, &[], scope, false, Some(&catalog), &langs).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unreviewed_biography_does_not_complete_an_exact_lookup() {
    let langs = ["fr".into(), "en".into()];
    for kind in [EntityKind::Artist, EntityKind::Label] {
        for empty in [false, true] {
            let mut layer = initial(kind, Some("fr"));
            let mut cached = layer.get(&entity(kind), wikipedia::SOURCE).unwrap().clone();
            cached.confidence = Confidence::Matched(85);
            if empty {
                cached.facts = match kind {
                    EntityKind::Artist => Facts::Artist(ArtistFacts {
                        summary_languages: langs.to_vec(),
                        ..Default::default()
                    }),
                    EntityKind::Label => Facts::Label(LabelFacts {
                        summary_languages: langs.to_vec(),
                        ..Default::default()
                    }),
                    _ => unreachable!(),
                };
            }
            layer.set(cached);
            let mut responses = transport(&[ENTITY, FRENCH]);
            let dir = exercise(&mut layer, kind, &langs, &mut responses);
            assert_eq!(responses.requested.len(), 2);
            let fetched = layer.get(&entity(kind), wikipedia::SOURCE).unwrap();
            assert_eq!(fetched.confidence, Confidence::Identified);
            assert_eq!(summary(&layer, kind).unwrap().lang, "fr");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn legacy_english_artist_and_label_biographies_are_refetched_in_french_without_full() {
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, Some("en"));
        let mut responses = transport(&[ENTITY, FRENCH]);
        let dir = exercise(
            &mut layer,
            kind,
            &["fr".into(), "en".into()],
            &mut responses,
        );
        assert_eq!(responses.requested.len(), 2);
        assert!(responses.requested[1].starts_with("https://fr.wikipedia.org/"));
        let prose = summary(&layer, kind).unwrap();
        assert_eq!(prose.lang, "fr");
        assert_eq!(prose.licence, wikipedia::LICENCE);
        assert!(prose.url.starts_with("https://fr.wikipedia.org/"));
        let mut unchanged = transport(&[]);
        let again = exercise(
            &mut layer,
            kind,
            &["fr".into(), "en".into()],
            &mut unchanged,
        );
        assert!(unchanged.requested.is_empty());
        std::fs::remove_dir_all(&again).unwrap();
        assert_eq!(again, dir);
    }
}
#[test]
fn a_failed_language_refresh_keeps_the_old_attributed_biography_retryable() {
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, Some("en"));
        let previous = layer.clone();
        let mut failed = transport(&[]);
        let dir = exercise(&mut layer, kind, &["fr".into(), "en".into()], &mut failed);
        assert_eq!(failed.requested.len(), 1);
        assert_eq!(layer, previous);
        let mut retry = transport(&[ENTITY, FRENCH]);
        exercise(&mut layer, kind, &["fr".into(), "en".into()], &mut retry);
        assert_eq!(summary(&layer, kind).unwrap().lang, "fr");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn incomplete_legacy_prose_in_the_preferred_language_is_refetched() {
    let languages = ["fr".into(), "en".into()];
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, Some("fr"));
        let mut incomplete = layer.get(&entity(kind), wikipedia::SOURCE).unwrap().clone();
        let mut prose = summary(&layer, kind).unwrap().clone();
        prose.url = " ".into();
        incomplete.facts = facts(kind, None, Some(prose));
        layer.set(incomplete);

        let mut responses = transport(&[ENTITY, FRENCH]);
        let dir = exercise(&mut layer, kind, &languages, &mut responses);
        assert_eq!(responses.requested.len(), 2);
        let repaired = summary(&layer, kind).unwrap();
        assert_eq!(repaired.lang, "fr");
        assert!(repaired.url.starts_with("https://fr.wikipedia.org/wiki/"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn legacy_biographies_already_in_the_preferred_language_need_no_request() {
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, Some("fr"));
        let previous = layer.clone();
        let mut responses = transport(&[]);
        let dir = exercise(
            &mut layer,
            kind,
            &["fr".into(), "en".into()],
            &mut responses,
        );
        assert!(responses.requested.is_empty());
        assert_eq!(layer, previous);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Deliberately remove French (and optionally all) links from the verified entity response.
fn missing_links(keep_english: bool) -> String {
    let original = parse(ENTITY).unwrap();
    let original = original.get("entities").unwrap().get("Q11649").unwrap();
    let mut links = Json::obj();
    if keep_english {
        links.set(
            "enwiki",
            original
                .get("sitelinks")
                .unwrap()
                .get("enwiki")
                .unwrap()
                .clone(),
        );
    }
    let mut item = Json::obj();
    item.set("id", "Q11649".into());
    item.set("sitelinks", links);
    let mut entities = Json::obj();
    entities.set("Q11649", item);
    let mut root = Json::obj();
    root.set("entities", entities);
    root.to_string_compact()
}

#[test]
fn fallback_and_absence_are_cached_only_for_the_completed_language_preference() {
    for kind in [EntityKind::Artist, EntityKind::Label] {
        for fallback in [true, false] {
            let mut layer = initial(kind, None);
            let response = missing_links(fallback);
            let documents = if fallback {
                vec![response.as_str(), ENGLISH]
            } else {
                vec![response.as_str()]
            };
            let mut answers = transport(&documents);
            let dir = exercise(&mut layer, kind, &["fr".into(), "en".into()], &mut answers);
            assert_eq!(answers.requested.len(), if fallback { 2 } else { 1 });
            assert_eq!(
                summary(&layer, kind).map(|prose| prose.lang.as_str()),
                fallback.then_some("en")
            );
            let previous = layer.clone();
            let mut repeated = transport(&[]);
            exercise(&mut layer, kind, &["fr".into(), "en".into()], &mut repeated);
            assert!(
                repeated.requested.is_empty(),
                "a confirmed fallback or absence is not queried endlessly"
            );
            assert_eq!(layer, previous);
            let mut changed = transport(&[ENTITY, FRENCH]);
            exercise(&mut layer, kind, &["es".into(), "fr".into()], &mut changed);
            assert_eq!(
                changed.requested.len(),
                2,
                "another preference needs its own completed answer"
            );
            assert_eq!(summary(&layer, kind).unwrap().lang, "fr");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn a_preferred_page_without_prose_can_fall_back_to_an_attributed_biography() {
    let languages = ["fr".into(), "en".into()];
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, Some("en"));
        let mut answers = transport(&[
            ENTITY,
            r#"{"lang":"fr","type":"disambiguation","extract":"Page d’homonymie."}"#,
            ENGLISH,
        ]);
        let dir = exercise(&mut layer, kind, &languages, &mut answers);
        assert_eq!(answers.requested.len(), 3);
        assert!(answers.requested[1].starts_with("https://fr.wikipedia.org/"));
        assert!(answers.requested[2].starts_with("https://en.wikipedia.org/"));
        let retained = summary(&layer, kind).unwrap();
        assert_eq!(retained.lang, "en");
        assert_eq!(retained.url, "https://en.wikipedia.org/wiki/Nirvana_(band)");
        assert_eq!(retained.licence, wikipedia::LICENCE);

        let mut retry = transport(&[]);
        exercise(&mut layer, kind, &languages, &mut retry);
        assert!(retry.requested.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_null_extract_on_a_known_summary_can_fall_back_to_the_next_language() {
    let languages = ["fr".into(), "en".into()];
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, None);
        let mut responses = transport(&[
            ENTITY,
            r#"{"lang":"fr","type":"no-extract","extract":null}"#,
            ENGLISH,
        ]);
        let dir = exercise(&mut layer, kind, &languages, &mut responses);
        assert_eq!(responses.requested.len(), 3);
        assert_eq!(summary(&layer, kind).unwrap().lang, "en");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_missing_preferred_article_can_fall_back_to_an_existing_article() {
    let kind = EntityKind::Artist;
    let languages = ["fr".into(), "en".into()];
    let mut layer = initial(kind, None);
    let mut answers = transport(&[ENTITY, ENGLISH]);
    answers.documents.insert(1, Err(Refusal::Missing));
    let dir = exercise(&mut layer, kind, &languages, &mut answers);
    assert_eq!(answers.requested.len(), 3);
    assert_eq!(summary(&layer, kind).unwrap().lang, "en");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn absence_is_cached_only_after_every_linked_language_answers_without_prose() {
    let kind = EntityKind::Artist;
    let languages = ["fr".into(), "en".into()];
    let mut layer = initial(kind, Some("en"));
    let previous = layer.clone();
    let no_extract = r#"{"lang":"fr","type":"no-extract"}"#;
    let mut interrupted = transport(&[ENTITY, no_extract]);
    let dir = exercise(&mut layer, kind, &languages, &mut interrupted);
    assert_eq!(interrupted.requested.len(), 3);
    assert_eq!(layer, previous, "a failed fallback keeps the old biography");

    let mut complete = transport(&[ENTITY, no_extract, r#"{"extract":""}"#]);
    exercise(&mut layer, kind, &languages, &mut complete);
    assert_eq!(complete.requested.len(), 3);
    assert!(summary(&layer, kind).is_none());
    let mut retry = transport(&[]);
    exercise(&mut layer, kind, &languages, &mut retry);
    assert!(retry.requested.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_empty_biographies_do_not_claim_that_french_was_already_requested() {
    for kind in [EntityKind::Artist, EntityKind::Label] {
        let mut layer = initial(kind, Some("en"));
        let mut previous = layer.get(&entity(kind), wikipedia::SOURCE).unwrap().clone();
        previous.facts = facts(kind, None, None);
        layer.set(previous);
        let mut responses = transport(&[ENTITY, FRENCH]);
        let dir = exercise(
            &mut layer,
            kind,
            &["fr".into(), "en".into()],
            &mut responses,
        );
        assert_eq!(responses.requested.len(), 2);
        assert_eq!(summary(&layer, kind).unwrap().lang, "fr");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_response_in_another_language_cannot_complete_the_preferred_article() {
    let kind = EntityKind::Artist;
    let mut layer = initial(kind, Some("en"));
    let previous = layer.clone();
    let mut answers = transport(&[ENTITY, ENGLISH]);
    let dir = exercise(&mut layer, kind, &["fr".into(), "en".into()], &mut answers);
    assert_eq!(answers.requested.len(), 2);
    assert_eq!(
        layer, previous,
        "a wrong-language response must retain the old record and remain retryable"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_language_change_does_not_bypass_an_explicit_biography_rejection() {
    let kind = EntityKind::Artist;
    let mut layer = initial(kind, Some("en"));
    layer.set_review(sources::SourceReview {
        entity: entity(kind),
        source: wikipedia::SOURCE.into(),
        source_id: Some("Q11649".into()),
        decision: sources::ReviewDecision::Rejected,
        reviewed_at: 2,
    });
    let previous = layer.clone();
    let mut responses = transport(&[]);
    let dir = exercise(
        &mut layer,
        kind,
        &["fr".into(), "en".into()],
        &mut responses,
    );
    assert!(responses.requested.is_empty());
    assert_eq!(layer, previous);
    std::fs::remove_dir_all(dir).unwrap();
}
