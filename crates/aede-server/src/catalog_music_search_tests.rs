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
