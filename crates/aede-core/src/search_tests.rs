use super::*;
use crate::{
    model,
    user::{EntityRef, UserData},
};

#[test]
fn spelling_limit_keeps_the_best_late_match_and_stable_ties() {
    let catalog = model::build(
        (0..60)
            .map(|index| {
                let title = if index == 59 {
                    "Metallica"
                } else {
                    "Metallica live"
                };
                model::tests::track(
                    &format!("/music/{index:02}.flac"),
                    &[("title", title), ("album", "Concert"), ("artist", "Band")],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "alice");
    let rows = spelling_matches(&context, "Matalica", CollectionScope::Tracks);
    assert_eq!(rows.tracks.len(), 50);
    assert_eq!(catalog.track(rows.tracks[0]).unwrap().title, "Metallica");
    let expected: Vec<_> = catalog
        .tracks
        .iter()
        .filter(|track| track.title == "Metallica live")
        .map(|track| track.id)
        .take(49)
        .collect();
    assert_eq!(rows.tracks[1..], expected);
}

#[test]
fn spelling_suggestions_rank_visible_names_without_widening_collection_rules() {
    let mut catalog = model::build(
        ["A Tribute to Metallica", "Metallica", "Metalica"]
            .into_iter()
            .enumerate()
            .map(|(index, artist)| {
                model::tests::track(
                    &format!("/music/{index}/track.flac"),
                    &[
                        ("title", "Battery"),
                        ("album", "Master of Puppets"),
                        ("artist", artist),
                    ],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    catalog.artists[0].aliases.push("Orchestra".into());
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "alice");
    let rows = spelling_matches(&context, "Matalica", CollectionScope::All);
    let names: Vec<_> = rows
        .artists
        .iter()
        .map(|&id| catalog.artist(id).unwrap().name.as_str())
        .collect();
    assert_eq!(names, ["Metalica", "Metallica", "A Tribute to Metallica"]);
    assert!(rows.albums.is_empty() && rows.tracks.is_empty() && rows.collections.is_empty());
    assert_eq!(
        spelling_matches(&context, "Ochestra", CollectionScope::Artists).artists,
        [catalog.artists[0].id]
    );
    assert_eq!(
        spelling_matches(&context, "Pupptes", CollectionScope::Albums)
            .albums
            .len(),
        3
    );
    assert_eq!(
        spelling_matches(&context, "Batetry", CollectionScope::Tracks)
            .tracks
            .len(),
        3
    );
    assert!(
        spelling_matches(&context, "Batetry", CollectionScope::Albums)
            .tracks
            .is_empty()
    );
    assert!(catalogue(&context, "Matalica").artists.is_empty());
    assert!(collection_tracks(&context, "Matalica", CollectionScope::All).is_empty());
}

#[test]
fn symbol_only_search_reaches_catalogue_entities_and_keeps_saved_results() {
    let catalog = model::build(
        ["?", "Live?", "!"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                model::tests::track(
                    &format!("/music/{index}/track.flac"),
                    &[("title", title), ("album", title), ("artist", "Artist")],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let mut data = UserData::default();
    data.save_collection("alice", "?", "played:>=0", 1).unwrap();
    data.save_collection("bob", "?", "played:>=0", 1).unwrap();
    let context = Context::new(&catalog, &data, "alice");
    let matches = catalogue(&context, " ? ");
    let titles = matches
        .tracks
        .iter()
        .map(|&id| catalog.track(id).unwrap().title.as_str())
        .collect::<Vec<_>>();
    assert_eq!(titles, ["?", "Live?"]);
    assert_eq!(matches.albums.len(), 2);
    assert_eq!(matches.collections.len(), 1);
    assert_eq!(data.collections[matches.collections[0]].owner, "alice");
    let names = catalog.search("?", 100);
    assert!(names.iter().any(|hit| hit.name == "?"));
    assert!(!names.iter().any(|hit| hit.name == "!"));
    let recordings = musical(&context, "?", CollectionScope::Recordings);
    assert!(recordings.iter().any(|hit| hit.title == "?"));
    assert!(!recordings.iter().any(|hit| hit.title == "!"));
    let saved = collection_expression("?", CollectionScope::Tracks).unwrap();
    assert_eq!(
        query::run(&query::parse(&saved).unwrap(), &context),
        matches.tracks
    );
    assert!(catalogue(&context, "  ").tracks.is_empty());
    assert!(collection_expression("  ", CollectionScope::Tracks).is_none());
}

#[test]
fn m2_collections_audit_global_artist_search_keeps_local_and_projected_names() {
    use crate::sources::{self, ArtistFacts, Confidence, Facts, SourceRecord, Sources};

    let mut catalog = model::build(
        [
            ("Blue Album", "The Blue Players"),
            ("Alias Album", "Blue Ensemble"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (album, artist))| {
            model::tests::track(
                &format!("/music/{index}/opening.flac"),
                &[("title", "Opening"), ("album", album), ("artist", artist)],
                1000,
            )
        })
        .collect(),
        vec!["/music".into()],
        42,
        &[model::identity::Chosen {
            spelling: text::normalize("Blue Ensemble"),
            filed_as: text::normalize("The Blue Players"),
        }],
    );
    assert_eq!(catalog.artists.len(), 1);
    assert_eq!(catalog.releases.len(), 2);
    // A readable catalogue may retain an older filing name independently of
    // the current display override. It remains a search identity too.
    catalog.artists[0].sort_name = "Catalogue Filing".into();
    let artist = &catalog.artists[0];
    assert_eq!(artist.aliases, ["blue ensemble"]);
    let original = (
        artist.name.clone(),
        artist.sort_name.clone(),
        artist.aliases.clone(),
    );
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: artist.key.clone(),
        source: sources::ARTIST_DISPLAY.into(),
        source_id: None,
        confidence: Confidence::Identified,
        fetched_at: 1,
        facts: Facts::Artist(ArtistFacts {
            sort_name: Some("Zed Players".into()),
            aliases: vec!["Quiet Stage".into()],
            ..Default::default()
        }),
    });
    let data = UserData::default();
    let expected_tracks: Vec<_> = catalog.tracks.iter().map(|track| track.id).collect();
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for projected in [false, true] {
        let context = Context::new(&catalog, &data, "alice");
        let context = if projected {
            context.with_sources(&sources)
        } else {
            context
        };
        for value in [
            "The Blue Players",
            "Catalogue Filing",
            "Blue Ensemble",
            "Zed Players",
            "Quiet Stage",
            "Unrelated",
        ] {
            let expression = collection_expression(value, CollectionScope::Artists).unwrap();
            actual.push((
                projected,
                value,
                catalogue(&context, value).artists,
                query::run(&query::parse(&expression).unwrap(), &context),
            ));
            let matches = matches!(
                value,
                "The Blue Players" | "Catalogue Filing" | "Blue Ensemble"
            ) || (projected && matches!(value, "Zed Players" | "Quiet Stage"));
            expected.push((
                projected,
                value,
                if matches { vec![artist.id] } else { Vec::new() },
                if matches {
                    expected_tracks.clone()
                } else {
                    Vec::new()
                },
            ));
        }
    }
    assert_eq!(actual, expected);
    assert_eq!(
        (&artist.name, &artist.sort_name, &artist.aliases),
        (&original.0, &original.1, &original.2)
    );
}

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
fn music_search_keeps_case_distinct_local_recording_references_separate() {
    let catalog = model::build(
        ["/music/Track.flac", "/music/track.flac"]
            .into_iter()
            .map(|path| model::tests::track(path, &[("title", "Recording")], 1000))
            .collect(),
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "listener");
    for path in ["/music/Track.flac", "/music/track.flac"] {
        let selector = format!("local:{path}");
        let hits = musical(&context, &selector, CollectionScope::Recordings);
        assert_eq!(hits.len(), 1, "{selector}");
        assert_eq!(hits[0].reference.key, selector);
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

#[test]
fn a_work_known_without_a_performance_is_searchable_but_has_no_playable_tracks() {
    use crate::sources::{
        Confidence, Facts, SourceRecord, Sources, TrackFacts, WorkLink, WorkParentLink,
    };

    let catalog = model::build(
        vec![model::tests::track(
            "/music/host.flac",
            &[("title", "An unrelated performance"), ("album", "Edition")],
            1000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    let data = UserData::default();
    let mut sources = Sources::default();
    let mut record = SourceRecord {
        key: EntityRef::of(&catalog, EntityKind::Track, 0).unwrap().key,
        source: "manual".into(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Track(TrackFacts {
            works: vec![WorkLink {
                mbid: "movement-1".into(),
                title: "Retained movement".into(),
                credit_only: true,
                parents: vec![WorkParentLink {
                    mbid: "suite-1".into(),
                    title: "Retained suite".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
    };
    sources.set(record.clone());
    let context = Context::new(&catalog, &data, "listener").with_sources(&sources);
    for (title, id) in [
        ("Retained movement", "movement-1"),
        ("Retained suite", "suite-1"),
    ] {
        for selector in [title, id] {
            let hits = musical(&context, selector, CollectionScope::Works);
            assert_eq!(hits.len(), 1, "{selector}");
            assert_eq!(
                hits[0].reference,
                EntityRef::new(model::EntityKind::Work, id)
            );
            assert!(hits[0].release.is_none());
            assert!(collection_tracks(&context, selector, CollectionScope::Works).is_empty());
        }
    }

    record.confidence = Confidence::Matched(70);
    sources.set(record);
    let context = Context::new(&catalog, &data, "listener").with_sources(&sources);
    assert!(musical(&context, "Retained", CollectionScope::Works).is_empty());
}
