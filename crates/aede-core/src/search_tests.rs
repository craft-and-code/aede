use super::*;
use crate::{
    model,
    user::{EntityRef, UserData},
};
#[test]
fn literal_search_reuses_graph_fields_aliases_and_exact_owner_annotations() {
    let mut catalog = model::build(
        vec![
            model::tests::track(
                "/music/ensemble/first/one.flac",
                &[
                    ("title", "First light"),
                    ("artist", "The ensemble"),
                    ("albumartist", "The ensemble"),
                    ("album", "Horizons"),
                    ("genre", "Chamber jazz"),
                    ("label", "Example records"),
                ],
                42000,
            ),
            model::tests::track(
                "/music/ensemble/second/two.flac",
                &[
                    ("title", "Second light"),
                    ("artist", "The ensemble"),
                    ("albumartist", "The ensemble"),
                    ("album", "Dawn"),
                ],
                43000,
            ),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    catalog.artists[0].aliases.push("An alternate name".into());
    let mut data = UserData::default();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    data.entry("first", &track, 1)
        .tags
        .insert("private label".into());
    data.save_collection("first", "Private needle", "title:first", 1)
        .unwrap();
    let first = Context::new(&catalog, &data, "first");
    let second = Context::new(&catalog, &data, "second");
    assert_eq!(catalogue(&first, "Chamber jazz").tracks, vec![0]);
    assert_eq!(catalogue(&first, "Example records").albums.len(), 1);
    assert_eq!(catalogue(&first, "alternate name").artists, vec![0]);
    assert_eq!(catalogue(&first, "private label").tracks, vec![0]);
    assert!(catalogue(&second, "private label").tracks.is_empty());
    assert_eq!(catalogue(&first, "needle").collections.len(), 1);
    assert!(catalogue(&second, "needle").collections.is_empty());
    assert!(catalogue(&first, "artist:ensemble").tracks.is_empty());
    assert!(catalogue(&first, "   ").tracks.is_empty());
}

#[test]
fn collection_scopes_expand_complete_albums_without_repeating_tracks() {
    let catalog = model::build(
        [
            ("01", "Signal", "Night"),
            ("02", "Interlude", "Night"),
            ("03", "Morning", "Dawn"),
        ]
        .into_iter()
        .map(|(number, title, album)| {
            model::tests::track(
                &format!("/music/signal/{album}/{number}.flac"),
                &[
                    ("title", title),
                    ("album", album),
                    ("artist", "Signal Ensemble"),
                    ("albumartist", "Signal Ensemble"),
                ],
                42_000,
            )
        })
        .collect(),
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "listener");
    let titles = |value, scope| {
        let rule = collection_expression(value, scope).unwrap();
        let expression = query::parse(&rule).unwrap();
        query::run(&expression, &context)
            .into_iter()
            .map(|id| catalog.track(id).unwrap().title.as_str())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        titles("Interlude", CollectionScope::Tracks),
        BTreeSet::from(["Interlude"])
    );
    assert_eq!(
        titles("Interlude", CollectionScope::Albums),
        BTreeSet::from(["Interlude", "Signal"])
    );
    assert!(titles("Interlude", CollectionScope::Artists).is_empty());
    assert_eq!(titles("Signal Ensemble", CollectionScope::Artists).len(), 3);
    assert_eq!(titles("Signal", CollectionScope::All).len(), 3);
}

#[test]
fn music_collections_share_exact_identity_matching_without_inventing_local_works() {
    let catalog = model::build(
        [
            ("one", "An identified work", "work-1"),
            ("two", "An identified work", "work-1"),
            ("three", "An identified work", ""),
        ]
        .into_iter()
        .map(|(title, work, mbid)| {
            model::tests::track(
                &format!("/music/edition/{title}.flac"),
                &[
                    ("title", title),
                    ("album", "An edition"),
                    ("artist", "An ensemble"),
                    ("grouping", work),
                    ("musicbrainz_workid", mbid),
                    ("musicbrainz_releasegroupid", "group-1"),
                    ("isrc", "EXABC2600001"),
                ],
                1000,
            )
        })
        .collect(),
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "listener");
    for (query, scope, count) in [
        ("An identified work", CollectionScope::Works, 2),
        ("WORK-1", CollectionScope::Works, 2),
        ("EXABC2600001", CollectionScope::Recordings, 3),
        ("An edition", CollectionScope::ReleaseGroups, 3),
        ("title:one", CollectionScope::Recordings, 0),
    ] {
        let expression = collection_expression(query, scope).unwrap();
        let tracks = query::run(&query::parse(&expression).unwrap(), &context);
        assert_eq!(tracks.len(), count, "{query}");
        let expected: BTreeSet<_> = musical(&context, query, scope)
            .into_iter()
            .flat_map(|hit| hit.track_ids)
            .collect();
        assert_eq!(tracks.into_iter().collect::<BTreeSet<_>>(), expected);
    }
}

#[test]
fn music_work_results_and_collections_admit_only_trusted_sourced_links_and_parents() {
    use crate::sources::{
        Confidence, Facts, MUSICBRAINZ, SourceRecord, Sources, TrackFacts, WorkLink, WorkParentLink,
    };
    let catalog = model::build(
        vec![model::tests::track(
            "/music/edition/one.flac",
            &[
                ("title", "A movement"),
                ("album", "Edition"),
                ("artist", "Ensemble"),
                ("musicbrainz_recordingid", "recording-1"),
            ],
            1000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let reference = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut sources = Sources::default();
    let mut record = SourceRecord {
        key: reference.key,
        source: MUSICBRAINZ.into(),
        source_id: Some("recording-1".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Track(TrackFacts {
            recording: Some("recording-1".into()),
            works: vec![WorkLink {
                mbid: "work-1".into(),
                title: "Movement work".into(),
                parents: vec![WorkParentLink {
                    mbid: "parent-1".into(),
                    title: "Complete suite".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
    };
    sources.set(record.clone());
    let context = Context::new(&catalog, &data, "listener").with_sources(&sources);
    for title in ["Movement work", "Complete suite"] {
        let hits = musical(&context, title, CollectionScope::Works);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].release.is_some());
        assert_eq!(
            collection_tracks(&context, title, CollectionScope::Works),
            vec![0]
        );
    }
    record.confidence = Confidence::Matched(70);
    sources.set(record);
    let uncertain = Context::new(&catalog, &data, "listener").with_sources(&sources);
    assert!(musical(&uncertain, "Complete suite", CollectionScope::Works).is_empty());
    assert!(collection_tracks(&uncertain, "Movement work", CollectionScope::Works).is_empty());
}
