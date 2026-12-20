use super::*;

fn items(catalog: &Catalog, sources: &Sources, kind: &str, query: &str) -> Vec<Value> {
    let data = aede_core::user::UserData::default();
    let context = aede_core::query::Context::new(catalog, &data, "listener").with_sources(sources);
    super::items(&context, kind, query)
}

fn catalog() -> Catalog {
    crate::test_support::sample_state()
        .catalog
        .blocking_read()
        .as_ref()
        .unwrap()
        .clone()
}

#[test]
fn musical_search_reuses_the_cover_edition_of_each_exact_entity() {
    let catalog = catalog();
    let expected = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    for (kind, query) in [
        ("works", "Hells Bells"),
        ("recordings", "Hells Bells"),
        ("release_groups", "Back in Black"),
    ] {
        let result = items(&catalog, &Sources::default(), kind, query);
        assert_eq!(result.len(), 1, "{kind}");
        assert_eq!(result[0]["release"], expected, "{kind}");
    }
}

#[test]
fn missing_or_unrelated_editions_never_supply_an_entity_cover() {
    let mut catalog = catalog();
    catalog.tracks[0].release_id = None;
    catalog.release_groups[0].release_ids.clear();
    for (kind, query) in [
        ("works", "Hells Bells"),
        ("recordings", "Hells Bells"),
        ("release_groups", "Back in Black"),
    ] {
        let result = items(&catalog, &Sources::default(), kind, query);
        assert!(result[0]["release"].is_null(), "{kind}");
    }
}

#[test]
fn a_known_cover_is_preferred_and_a_removed_edition_is_not_referenced() {
    let mut catalog = catalog();
    let mut edition = catalog.releases[0].clone();
    edition.id = 1;
    edition.title = "Another edition".into();
    edition.folder = "/fictional/edition-two".into();
    edition.cover_path = Some("/fictional/edition-two/cover.jpg".into());
    catalog.releases.push(edition);
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.release_id = Some(1);
    catalog.tracks.push(track);
    catalog.recordings[0].track_ids.push(1);
    catalog.release_groups[0].release_ids.push(1);
    let expected = EntityRef::of(&catalog, EntityKind::Release, 1)
        .unwrap()
        .to_token();
    for (kind, query) in [
        ("works", "Hells Bells"),
        ("recordings", "Hells Bells"),
        ("release_groups", "Back in Black"),
    ] {
        assert_eq!(
            items(&catalog, &Sources::default(), kind, query)[0]["release"],
            expected,
            "{kind}"
        );
    }
    catalog.releases.pop();
    let expected = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    assert_eq!(
        items(&catalog, &Sources::default(), "recordings", "Hells Bells")[0]["release"],
        expected
    );
}

#[test]
fn work_search_combines_uuid_spellings_and_preserves_every_matching_performance() {
    use super::super::identity_test_support as fixture;
    use aede_core::{
        model::Work,
        search::{CollectionScope, collection_expression},
    };

    let mut catalog = fixture::library();
    let uppercase = fixture::WORK.to_ascii_uppercase();
    let mut sources =
        fixture::contributions(&catalog, [fixture::PERSON; 2], [fixture::WORK, &uppercase]);
    for record in &mut sources.records {
        if let Facts::Track(facts) = &mut record.facts {
            facts.works[0].title = if record.fetched_at == 1 {
                "Title from the booklet".into()
            } else {
                "Alternative work title".into()
            };
        }
    }
    catalog.works.push(Work {
        id: 0,
        mbid: uppercase.clone(),
        title: "Local title".into(),
        recording_ids: vec![catalog.tracks[0].recording_id],
        ..Default::default()
    });
    let data = aede_core::user::UserData::default();
    let context =
        aede_core::query::Context::new(&catalog, &data, "listener").with_sources(&sources);
    for query in [
        "Title from the booklet",
        "Alternative work title",
        &uppercase,
    ] {
        let rows = super::items(&context, "works", query);
        assert_eq!(rows.len(), 1, "{query}: {rows:?}");
        assert_eq!(rows[0]["reference"], format!("work:{}", fixture::WORK));
        assert_eq!(rows[0]["title"], "Local title");
        let rule = collection_expression(query, CollectionScope::Works).unwrap();
        let selected = aede_core::query::run(&aede_core::query::parse(&rule).unwrap(), &context);
        assert_eq!(selected, vec![0, 1], "{query}");
    }
}

#[test]
fn ambiguous_release_groups_do_not_offer_links_that_cannot_open() {
    let mut catalog = catalog();
    let id = "fedcba98-7654-4321-8abc-fedcba987654";
    let mut group = catalog.release_groups[0].clone();
    group.id = 1;
    group.mbid = id.into();
    catalog.release_groups.push(group.clone());
    group.id = 2;
    group.mbid = id.to_ascii_uppercase();
    catalog.release_groups.push(group);
    let sources = Sources::default();
    let rows = items(&catalog, &sources, "release_groups", "Back in Black");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["reference"], "release_group:group-1");
    assert!(items(&catalog, &sources, "release_groups", id).is_empty());
}

#[test]
fn ambiguous_work_search_requires_the_same_complete_evidence_as_its_card() {
    use super::super::identity_test_support as fixture;

    let uppercase = fixture::WORK.to_ascii_uppercase();
    let catalog = fixture::legacy_work_catalog(fixture::WORK, &uppercase);
    let full = fixture::contributions(&catalog, [fixture::PERSON; 2], [fixture::WORK, &uppercase]);
    let mut partial = full.clone();
    partial.records.retain(|record| record.fetched_at != 2);
    assert!(items(&catalog, &partial, "works", fixture::WORK).is_empty());
    let rows = items(&catalog, &full, "works", fixture::WORK);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["reference"], format!("work:{}", fixture::WORK));
}
