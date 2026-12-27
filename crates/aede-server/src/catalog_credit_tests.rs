use super::*;
use crate::test_support::{encoded, json_response, start_server, test_runtime};
use aede_core::sources::{ReviewDecision, SourceRecord, SourceReview};
use aede_core::user::{LOCAL_USER, UserData};

const RECORDING: &str = "11111111-1111-4111-8111-111111111111";
const PERFORMER: &str = "22222222-2222-4222-8222-222222222222";

fn m1_credit_identity_fixture(local_mbid: &str, credited_mbid: &str) -> (Catalog, Sources) {
    let catalog = Catalog {
        artists: vec![aede_core::model::Artist {
            name: "Example Producer".into(),
            key: "example producer".into(),
            mbid: Some(local_mbid.into()),
            ..Default::default()
        }],
        files: vec![aede_core::model::AudioFile {
            path: "/music/example.flac".into(),
            ..Default::default()
        }],
        tracks: vec![aede_core::model::Track::default()],
        recordings: vec![aede_core::model::Recording {
            track_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    let mut held = Sources::default();
    aede_core::credit_edit::add(
        &catalog,
        &mut held,
        &scope,
        "Example Producer",
        credited_mbid,
        "producer",
        None,
    )
    .unwrap();
    (catalog, held)
}

#[test]
fn external_credits_keep_distinct_direction_and_ended_state() {
    let (catalog, held) = m1_credit_identity_fixture(PERFORMER, PERFORMER);
    let Facts::Track(facts) = &held.records[0].facts else {
        panic!("track facts")
    };
    let observations = [
        ("forward", None, 1),
        ("forward", Some(false), 2),
        ("forward", Some(true), 3),
        ("backward", Some(true), 4),
        ("forward", Some(true), 5),
    ]
    .map(|(direction, over, time)| {
        let mut credit = facts.credits[0].clone();
        credit.direction = Some(direction.into());
        credit.over = over;
        (credit, time)
    });
    let rows = credits::external_rows(
        &catalog,
        &held,
        EntityKind::Track,
        Some(0),
        observations
            .iter()
            .map(|(credit, time)| (credit, sources::MUSICBRAINZ, *time, None)),
    );
    assert_eq!(rows.len(), 4);
    let projected: BTreeSet<_> = rows
        .iter()
        .map(|row| {
            (
                row["direction"].as_str().unwrap(),
                row.get("over").unwrap().as_bool(),
                row["fetched_at"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        projected,
        BTreeSet::from([
            ("forward", None, 1),
            ("forward", Some(false), 2),
            ("backward", Some(true), 4),
            ("forward", Some(true), 5),
        ])
    );
}

#[test]
fn external_credits_merge_musicbrainz_uuid_casing_and_keep_the_latest_evidence() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    let (catalog, held) = m1_credit_identity_fixture(PERFORMER, lower);
    let Facts::Track(facts) = &held.records[0].facts else {
        panic!("track facts")
    };
    let observations = [(&upper[..], 5), (lower, 2)].map(|(id, time)| {
        let mut credit = facts.credits[0].clone();
        credit.artist_mbid = id.into();
        credit.role_id = Some(id.into());
        credit.relation_id = Some(id.into());
        credit.attributes = vec![aede_core::model::CreditAttribute {
            id: Some(id.into()),
            name: "guest".into(),
            value: None,
            credited_as: None,
        }];
        let work = sources::WorkLink {
            mbid: id.into(),
            title: "Composition".into(),
            ..Default::default()
        };
        (credit, work, time)
    });
    let project = |source| {
        credits::external_rows(
            &catalog,
            &held,
            EntityKind::Track,
            Some(0),
            observations
                .iter()
                .map(|(credit, work, time)| (credit, source, *time, Some(work))),
        )
    };
    let rows = project(sources::MUSICBRAINZ);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["fetched_at"], 5);
    assert_eq!(rows[0]["artist_mbid"].as_str(), Some(upper.as_str()));
    assert_eq!(rows[0]["work"]["mbid"].as_str(), Some(upper.as_str()));
    assert_eq!(project("manual").len(), 2);

    // Equal timestamps must choose the same original spelling in either order.
    let tied = |order: [usize; 2]| {
        credits::external_rows(
            &catalog,
            &held,
            EntityKind::Track,
            Some(0),
            order.into_iter().map(|index| {
                let (credit, work, _) = &observations[index];
                (credit, sources::MUSICBRAINZ, 5, Some(work))
            }),
        )
    };
    assert_eq!(tied([0, 1]), rows);
    assert_eq!(tied([1, 0]), rows);
}

#[test]
fn m1_audit_server_credit_uuid_casing_keeps_exact_artist_roles_and_cards() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let (catalog, held) = m1_credit_identity_fixture(&lower.to_ascii_uppercase(), lower);
    let Facts::Track(facts) = &held.records[0].facts else {
        panic!("track facts")
    };
    assert_eq!(
        credit_artists::CreditArtists::new(&catalog, &held).credit(&facts.credits[0]),
        Some(0)
    );
    let (tracks, _) = music_links::contribution_roles(&catalog, &held, 0, false);
    assert!(
        tracks
            .get(&0)
            .is_some_and(|roles| roles.contains("producer"))
    );
    let rows = credits::external_rows(
        &catalog,
        &held,
        EntityKind::Track,
        Some(0),
        std::iter::once((&facts.credits[0], "manual", 1, None)),
    );
    assert_eq!(rows[0]["reference"], "artist:example producer");
    let mut ambiguous = catalog.clone();
    ambiguous.artists.push(aede_core::model::Artist {
        id: 1,
        name: "Another Producer".into(),
        key: "another producer".into(),
        mbid: Some(lower.into()),
        ..Default::default()
    });
    let artists = credit_artists::CreditArtists::new(&ambiguous, &held);
    assert_eq!(artists.exact(lower), None);
    assert_eq!(
        artists.credit(&facts.credits[0]),
        None,
        "case variants cannot pick the first local homonym"
    );
}

#[test]
fn m1_audit_verified_artist_redirects_have_the_same_core_and_server_authority() {
    let alias = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    for (mode, confidence, decision, trusted) in [
        ("exact", Confidence::Identified, None, true),
        (
            "accepted",
            Confidence::Matched(90),
            Some(ReviewDecision::Accepted),
            true,
        ),
        ("pending", Confidence::Matched(90), None, false),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
        ),
    ] {
        let (catalog, mut held) = m1_credit_identity_fixture(alias, canonical);
        let identity = SourceRecord {
            key: "example producer".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(canonical.into()),
            fetched_at: 2,
            confidence,
            facts: Facts::Artist(aede_core::sources::ArtistFacts {
                lookup_mbid: Some(alias.into()),
                relationships_complete: true,
                ..Default::default()
            }),
        };
        held.set(identity.clone());
        if let Some(decision) = decision {
            held.set_review(SourceReview {
                entity: identity.entity(),
                source: identity.source.clone(),
                source_id: identity.source_id.clone(),
                decision,
                reviewed_at: 3,
            });
        }
        let expected = trusted.then_some(0);
        assert_eq!(
            credit_artists::CreditArtists::new(&catalog, &held).exact(canonical),
            expected,
            "server baseline: {mode}"
        );
        let graph_artist = aede_core::graph::edges(&catalog, &held)
            .into_iter()
            .find(|edge| edge.reference.kind == "credit:producer")
            .unwrap()
            .reference
            .source;
        assert_eq!(
            graph_artist,
            EntityRef::new(EntityKind::Artist, format!("mbid:{canonical}")),
            "credit scope stays explicit: {mode}"
        );
        let nonlocal = aede_core::contributors::sourced(&catalog, &held)
            .iter()
            .any(|artist| aede_core::musicbrainz::same_id(&artist.mbid, canonical));
        let data = UserData::default();
        let context =
            aede_core::query::Context::new(&catalog, &data, LOCAL_USER).with_sources(&held);
        let selected = aede_core::query::run(
            &aede_core::query::parse("member:=\"artist:example producer\"").unwrap(),
            &context,
        );
        assert_eq!(
            (nonlocal, selected),
            (!trusted, if trusted { vec![0] } else { vec![] }),
            "core authority: {mode}"
        );
        assert_eq!(
            aede_core::query::run(
                &aede_core::query::parse(&format!("producer.mbid:={alias}")).unwrap(),
                &context
            ),
            if trusted { vec![0] } else { vec![] },
            "verified alias query: {mode}"
        );
        assert_eq!(
            aede_core::query::run(
                &aede_core::query::parse(&format!("producer.mbid:={canonical}")).unwrap(),
                &context
            ),
            [0],
            "explicit canonical credit survives the artist review: {mode}"
        );
    }
}

#[test]
fn m1_audit_artist_proof_changes_preserve_explicit_credit_notes_exclusions_and_undo() {
    let alias = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let (catalog, mut retained) = m1_credit_identity_fixture(alias, canonical);
    let reference = aede_core::graph::edges(&catalog, &retained)
        .into_iter()
        .find(|edge| edge.reference.kind == "credit:producer")
        .unwrap()
        .reference;
    let id = reference.id();
    let mut personal = UserData::default();
    personal
        .relation_entry_in(&catalog, LOCAL_USER, &reference, 1)
        .unwrap()
        .note = Some("Retained explicit credit note".into());
    retained.exclude_credit_in(&catalog, reference.clone(), 2);
    for (mode, confidence, decision, trusted) in [
        ("exact", Confidence::Identified, None, true),
        (
            "accepted",
            Confidence::Matched(90),
            Some(ReviewDecision::Accepted),
            true,
        ),
        ("pending", Confidence::Matched(90), None, false),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
        ),
    ] {
        let mut held = retained.clone();
        let identity = SourceRecord {
            key: "example producer".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(canonical.into()),
            fetched_at: 3,
            confidence,
            facts: Facts::Artist(aede_core::sources::ArtistFacts {
                lookup_mbid: Some(alias.into()),
                relationships_complete: true,
                ..Default::default()
            }),
        };
        held.set(identity.clone());
        if let Some(decision) = decision {
            held.set_review(SourceReview {
                entity: identity.entity(),
                source: identity.source.clone(),
                source_id: identity.source_id.clone(),
                decision,
                reviewed_at: 4,
            });
        }
        let edge =
            aede_core::graph::select(&aede_core::graph::edges(&catalog, &held), &id).unwrap();
        assert_eq!(
            edge.reference, reference,
            "the explicit credit keeps its selector: {mode}"
        );
        assert!(edge.excluded && !edge.trusted, "{mode}");
        assert_eq!(
            personal
                .find_relation_in(&catalog, LOCAL_USER, &edge.reference)
                .unwrap()
                .note
                .as_deref(),
            Some("Retained explicit credit note")
        );
        let query = aede_core::query::parse("member:=\"artist:example producer\"").unwrap();
        assert!(
            aede_core::query::run(
                &query,
                &aede_core::query::Context::new(&catalog, &personal, LOCAL_USER)
                    .with_sources(&held)
            )
            .is_empty()
        );
        assert!(
            held.restore_credit_in(&catalog, &edge.reference),
            "undo remains available: {mode}"
        );
        assert_eq!(
            aede_core::query::run(
                &query,
                &aede_core::query::Context::new(&catalog, &personal, LOCAL_USER)
                    .with_sources(&held)
            ),
            if trusted { vec![0] } else { vec![] },
            "derived destination after undo: {mode}"
        );
        assert!(
            personal
                .find_relation_in(&catalog, "another-owner", &edge.reference)
                .is_none()
        );
    }
}

#[test]
fn m1_audit_named_manual_contributors_reach_the_local_artist_role_projection() {
    let mut selected = Vec::new();
    let mut referenced = Vec::new();
    for mbid in [None, Some("abcdefab-cdef-4abc-8def-abcdefabcdef")] {
        for kind in [EntityKind::Recording, EntityKind::Release] {
            let catalog = Catalog {
                artists: vec![aede_core::model::Artist {
                    name: "Example Producer".into(),
                    key: "example producer".into(),
                    mbid: mbid.map(str::to_string),
                    ..Default::default()
                }],
                files: vec![aede_core::model::AudioFile {
                    path: "/music/example.flac".into(),
                    ..Default::default()
                }],
                tracks: vec![aede_core::model::Track {
                    release_id: Some(0),
                    ..Default::default()
                }],
                recordings: vec![aede_core::model::Recording {
                    track_ids: vec![0],
                    ..Default::default()
                }],
                releases: vec![aede_core::model::Release {
                    title: "Example Album".into(),
                    folder: "/music".into(),
                    track_ids: vec![0],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let scope = EntityRef::of(&catalog, kind, 0).unwrap().to_token();
            let mut held = Sources::default();
            aede_core::credit_edit::add(
                &catalog,
                &mut held,
                &scope,
                "Example Producer",
                "",
                "producer",
                None,
            )
            .unwrap();
            let (tracks, editions) = music_links::contribution_roles(&catalog, &held, 0, false);
            let roles = if kind == EntityKind::Recording {
                &tracks
            } else {
                &editions
            };
            selected.push(
                roles
                    .get(&0)
                    .is_some_and(|roles| roles.contains("producer")),
            );
            let credit = match &held.records[0].facts {
                Facts::Track(facts) => &facts.credits[0],
                Facts::Release(facts) => &facts.credits[0],
                _ => panic!("a manual musical credit has track or release facts"),
            };
            let rows = credits::external_rows(
                &catalog,
                &held,
                kind,
                Some(0),
                std::iter::once((credit, "manual", 1, None)),
            );
            referenced.push(rows[0]["reference"] == "artist:example producer");
        }
    }
    assert_eq!((selected, referenced), (vec![true; 4], vec![true; 4]));
}

fn claim(catalog: &Catalog, track: u32, recording: &str, fetched_at: u64) -> SourceRecord {
    let response = aede_core::json::parse(&format!(r#"{{"id":"{recording}","relations":[
      {{"target-type":"artist","type":"instrument","type-id":"instrument-type","id":"keyboard-relation","target-credit":"Guest player","attributes":["keyboard"],"attribute-credits":{{"keyboard":"electric piano"}},"begin":"1991","end":"1992","ordering-key":2,"artist":{{"id":"{PERFORMER}","name":"Player"}}}},
      {{"target-type":"artist","type":"producer","artist":{{"id":"33333333-3333-4333-8333-333333333333","name":"Producer"}}}},
      {{"target-type":"work","type":"performance","work":{{"id":"44444444-4444-4444-8444-444444444444","title":"Composition","relations":[{{"target-type":"artist","type":"composer","artist":{{"id":"55555555-5555-4555-8555-555555555555","name":"Writer"}}}}]}}}}
    ]}}"#)).unwrap();
    SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Track, track)
            .unwrap()
            .key,
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(recording.into()),
        fetched_at,
        confidence: Confidence::Identified,
        facts: Facts::Track(aede_core::musicbrainz::recording(&response).unwrap().facts),
    }
}

#[test]
fn m2_recovery_audit_track_versions_share_work_identity_with_music_cards() {
    const WORK: &str = "fedcba98-7654-4321-8abc-fedcba987654";
    const OTHER_WORK: &str = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    const OTHER_RECORDING: &str = "77777777-7777-4777-8777-777777777777";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (selected, other, retained, title) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.recordings[1].mbid = Some(OTHER_RECORDING.into());
            catalog.works[0].mbid = WORK.to_ascii_uppercase();
            catalog.works[0].recording_ids = vec![0];
            catalog.recordings[0].work_ids = vec![0];
            catalog.works[1].mbid = "unrelated-local-work".into();
            catalog.works[1].title = catalog.works[0].title.clone();
            (
                EntityRef::of(catalog, EntityKind::Track, 0)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Track, 1)
                    .unwrap()
                    .to_token(),
                claim(catalog, 1, OTHER_RECORDING, 10),
                catalog.works[0].title.clone(),
            )
        };
        let path = sources::sources_path(&dir);
        let (address, server) = start_server(state.clone()).await;
        let upper = WORK.to_ascii_uppercase();
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for (case, local, sourced, confidence, decision, linked) in [
            (
                "local upper",
                upper.as_str(),
                WORK,
                Confidence::Identified,
                None,
                true,
            ),
            (
                "source upper",
                WORK,
                upper.as_str(),
                Confidence::Identified,
                None,
                true,
            ),
            (
                "accepted",
                upper.as_str(),
                WORK,
                Confidence::Matched(90),
                Some(ReviewDecision::Accepted),
                true,
            ),
            (
                "pending",
                upper.as_str(),
                WORK,
                Confidence::Matched(90),
                None,
                false,
            ),
            (
                "rejected",
                upper.as_str(),
                WORK,
                Confidence::Identified,
                Some(ReviewDecision::Rejected),
                false,
            ),
            (
                "other identity",
                upper.as_str(),
                OTHER_WORK,
                Confidence::Identified,
                None,
                false,
            ),
            (
                "legacy case",
                "Legacy-Work",
                "legacy-work",
                Confidence::Identified,
                None,
                false,
            ),
            (
                "legacy exact",
                "Legacy-Work",
                "Legacy-Work",
                Confidence::Identified,
                None,
                true,
            ),
        ] {
            state.catalog.write().await.as_mut().unwrap().works[0].mbid = local.into();
            let mut record = retained.clone();
            record.confidence = confidence;
            let Facts::Track(facts) = &mut record.facts else {
                unreachable!()
            };
            facts.works[0].mbid = sourced.into();
            facts.works[0].title = title.clone();
            let mut held = Sources::default();
            if let Some(decision) = decision {
                held.set_review(SourceReview {
                    entity: record.entity(),
                    source: record.source.clone(),
                    source_id: record.source_id.clone(),
                    decision,
                    reviewed_at: 20,
                });
            }
            held.set(record);
            sources::save(&held, &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let work = json_response(
                address,
                &format!("/api/v1/music?ref={}", encoded(&format!("work:{local}"))),
            );
            let group = work["groups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|group| group["kind"] == "recordings")
                .unwrap();
            for (direction, focus, destination) in [
                ("local to source", &selected, &other),
                ("source to local", &other, &selected),
            ] {
                let detail =
                    json_response(address, &format!("/api/v1/track?ref={}", encoded(focus)));
                let relations = json_response(
                    address,
                    &format!("/api/v1/relations?ref={}", encoded(focus)),
                );
                let variants = &detail["track_versions"]["same_work"];
                let references = variants["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["reference"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>();
                let related = relations["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|row| row["reason"] == "same_work")
                    .map(|row| row["reference"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>();
                actual.push((
                    case,
                    direction,
                    variants["total"].as_u64().unwrap(),
                    references,
                    related,
                    group["total"].as_u64().unwrap(),
                ));
                expected.push((
                    case,
                    direction,
                    u64::from(linked),
                    if linked {
                        vec![destination.clone()]
                    } else {
                        Vec::new()
                    },
                    if linked {
                        vec![destination.clone()]
                    } else {
                        Vec::new()
                    },
                    if linked { 2 } else { 1 },
                ));
            }
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "{case}: reads preserve source evidence"
            );
        }
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(actual, expected);
    });
}

#[test]
fn track_projects_trusted_recording_and_work_credits_without_mutating_local_facts() {
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (wanted, other, local_artist, mut held, original_counts) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.recordings[1].mbid = Some("other-recording".into());
            catalog.artists[0].mbid = Some(PERFORMER.into());
            let mut held = Sources::default();
            held.set(claim(catalog, 0, RECORDING, 10));
            let mut other = claim(catalog, 1, "other-recording", 20);
            if let Facts::Track(facts) = &mut other.facts {
                facts.credits.clear();
            }
            held.set(other);
            (
                EntityRef::of(catalog, EntityKind::Track, 0)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Track, 2)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Artist, 0)
                    .unwrap()
                    .to_token(),
                held,
                (catalog.artists.len(), catalog.credits.len()),
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let shared = state.clone();
        let (address, server) = start_server(state).await;
        let url = format!("/api/v1/track?ref={}", encoded(&wanted));
        let detail = json_response(address, &url);
        assert_eq!(detail["credit_status"], "credited");
        let rows = detail["external_credits"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            3,
            "duplicate work observations retain one latest assertion"
        );
        let player = rows.iter().find(|c| c["role"] == "instrument").unwrap();
        assert_eq!(player["reference"], local_artist);
        assert_eq!(player["artist_mbid"], PERFORMER);
        assert_eq!(player["credited_as"], "Guest player");
        assert_eq!(player["attributes"][0]["name"], "keyboard");
        assert_eq!(player["attributes"][0]["credited_as"], "electric piano");
        assert_eq!(player["began"], "1991");
        assert_eq!(player["order"], 2);
        assert_eq!(player["fetched_at"], 10);
        assert_eq!(player["source"], "musicbrainz");
        assert!(player["work"].is_null());
        let writer = rows.iter().find(|c| c["role"] == "composer").unwrap();
        assert!(writer["reference"].is_null());
        assert_eq!(writer["work"]["title"], "Composition");
        assert_eq!(writer["fetched_at"], 20);
        let relations = json_response(
            address,
            &format!("/api/v1/relations?ref={}", encoded(&wanted)),
        );
        let edges = relations["items"].as_array().unwrap();
        assert!(edges.iter().any(|edge| {
            edge["title"] == "Writer"
                && edge["reason"] == "work_credits"
                && edge["evidence"][0]["reference"] == writer["work"]["reference"]
        }));
        assert!(edges.iter().any(|edge| {
            edge["reference"] == local_artist && edge["reason"] == "recording_credits"
        }));
        assert_eq!(
            detail["credits"].as_array().unwrap().len(),
            original_counts.1
        );
        assert_eq!(
            json_response(address, &format!("/api/v1/track?ref={}", encoded(&other)))
                ["external_credits"],
            serde_json::json!([])
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        {
            let catalog = shared.catalog.read().await;
            let catalog = catalog.as_ref().unwrap();
            assert_eq!(
                (catalog.artists.len(), catalog.credits.len()),
                original_counts
            );
        }
        {
            let mut guard = shared.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.artists[1].name = "Producer".into();
            catalog.artists[1].mbid = Some(PERFORMER.into());
        }
        let ambiguous = json_response(address, &url);
        assert!(
            ambiguous["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["reference"].is_null()),
            "a homonym or duplicate artist identifier must not select a local identity"
        );
        {
            let mut guard = shared.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.artists[1].mbid = None;
            catalog.recordings[0].mbid = Some("changed-recording".into());
        }
        let changed = json_response(address, &url);
        assert!(
            changed["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["work"].is_object()),
            "an identity-conflicting observation cannot lend direct recording credits"
        );
        shared.catalog.write().await.as_mut().unwrap().recordings[0].mbid = Some(RECORDING.into());
        let empty = Sources::default();
        sources::save(&empty, &path).unwrap();
        assert_eq!(json_response(address, &url)["credit_status"], "waiting");
        for record in &mut held.records {
            record.confidence = Confidence::Matched(90);
        }
        sources::save(&held, &path).unwrap();
        assert_eq!(json_response(address, &url)["credit_status"], "untrusted");
        assert_eq!(
            json_response(address, &url)["external_credits"],
            serde_json::json!([])
        );
        let record = held
            .records
            .iter()
            .find(|r| r.source_id.as_deref() == Some(RECORDING))
            .unwrap();
        let mut review = SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: ReviewDecision::Accepted,
            reviewed_at: 30,
        };
        held.set_review(review.clone());
        sources::save(&held, &path).unwrap();
        assert_eq!(
            json_response(address, &url)["external_credits"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        review.decision = ReviewDecision::Rejected;
        held.set_review(review.clone());
        sources::save(&held, &path).unwrap();
        assert_eq!(
            json_response(address, &url)["external_credits"],
            serde_json::json!([])
        );
        review.decision = ReviewDecision::Accepted;
        held.set_review(review);
        {
            let guard = shared.catalog.read().await;
            let catalog = guard.as_ref().unwrap();
            let relation = aede_core::graph::edges(catalog, &held)
                .into_iter()
                .find(|edge| edge.reference.kind == "credit:instrument")
                .unwrap()
                .reference;
            held.exclude_credit(relation, 40);
        }
        sources::save(&held, &path).unwrap();
        let detail = json_response(address, &url);
        assert_eq!(detail["external_credits"].as_array().unwrap().len(), 2);
        assert!(detail["external_credits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["role"] != "instrument"));
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[tokio::test]
async fn corrupt_source_metadata_does_not_block_explicit_playback_clock_preparation() {
    use tower::ServiceExt;
    let state = super::tests::fixture().await;
    let dir = state.data_dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(sources::sources_path(&dir), "invalid source document").unwrap();
    assert!(sources::load(&sources::sources_path(&dir)).is_err());
    let wanted = {
        let guard = state.catalog.read().await;
        EntityRef::of(guard.as_ref().unwrap(), EntityKind::Track, 0)
            .unwrap()
            .to_token()
    };
    let app = super::routes().with_state(state);
    let request = |prepare: bool| {
        let mut request = Request::builder().uri(format!("/api/v1/track?ref={}", encoded(&wanted)));
        if prepare {
            request = request.header("x-aede-playback-preparation", "1");
        }
        request.body(axum::body::Body::empty()).unwrap()
    };
    assert_eq!(
        app.clone().oneshot(request(false)).await.unwrap().status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    let response = app.oneshot(request(true)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["reference"], wanted);
    assert!(body.get("external_credits").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn album_projects_only_the_exact_edition_and_keeps_both_dates_distinct() {
    const EDITION: &str = "66666666-6666-4666-8666-666666666666";
    const EDITION_ARTIST: &str = "99999999-9999-4999-8999-999999999999";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (wanted, other, mut held) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            let release = &mut catalog.releases[0];
            release.date = Some("2018-03-14".into());
            release.media = Some("CD".into());
            release.catalog_number = Some("HC-102".into());
            release.barcode = Some("0888072015200".into());
            release.mbid = Some(EDITION.into());
            catalog.recordings[0].mbid = Some(RECORDING.into());
            let wanted = EntityRef::of(catalog, EntityKind::Release, 0).unwrap();
            let other = EntityRef::of(catalog, EntityKind::Release, 1).unwrap();
            let mut held = Sources::default();
            let track = claim(catalog, 0, RECORDING, 10);
            let Facts::Track(facts) = &track.facts else {
                unreachable!()
            };
            let mut producer = facts
                .credits
                .iter()
                .find(|c| c.role == "producer")
                .unwrap()
                .clone();
            producer.artist_name = "Edition producer".into();
            producer.artist_mbid = EDITION_ARTIST.into();
            held.set(SourceRecord {
                key: wanted.key.clone(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(EDITION.into()),
                fetched_at: 20,
                confidence: Confidence::Identified,
                facts: Facts::Release(sources::ReleaseFacts {
                    edition_mbid: Some(EDITION.into()),
                    first_released: Some("1980-07".into()),
                    relationships_complete: true,
                    credits: vec![producer],
                    ..Default::default()
                }),
            });
            held.set(track);
            (wanted.to_token(), other.to_token(), held)
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let (address, server) = start_server(state).await;
        let url = format!("/api/v1/album?ref={}", encoded(&wanted));
        let detail = json_response(address, &url);
        let edition = &detail["edition"];
        assert_eq!(edition["date"], "2018-03-14");
        assert_eq!(
            edition["first_release"],
            serde_json::json!({"date":"1980-07","source":"musicbrainz"})
        );
        assert_eq!(edition["media"], "CD");
        assert_eq!(edition["catalog_number"], "HC-102");
        assert_eq!(edition["barcode"], "0888072015200");
        assert_eq!(edition["release_mbid"], EDITION);
        assert_eq!(edition["credit_status"], "credited");
        assert_eq!(edition["external_credits"].as_array().unwrap().len(), 1);
        assert_eq!(edition["external_credits"][0]["name"], "Edition producer");
        assert!(edition["external_credits"][0]["work"].is_null());
        let contributor = edition["external_credits"][0]["contributor"]["reference"]
            .as_str()
            .unwrap();
        let relations = json_response(
            address,
            &format!("/api/v1/relations?ref={}", encoded(contributor)),
        );
        let items = relations["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["reference"], wanted);
        assert_eq!(items[0]["reason"], "edition_credits");
        assert_eq!(items[0]["detail"], "producer");
        assert_eq!(items[0]["source"], sources::MUSICBRAINZ);
        let appearances = json_response(
            address,
            &format!("/api/v1/music?ref={}&offset=0", encoded(contributor)),
        );
        assert_eq!(appearances["participations"]["total"], 0);
        assert_eq!(appearances["portrait"]["mbid"], EDITION_ARTIST);
        assert!(appearances["portrait"]["attribution"].is_null());
        let foreign = json_response(address, &format!("/api/v1/album?ref={}", encoded(&other)));
        assert_eq!(
            foreign["edition"]["external_credits"],
            serde_json::json!([])
        );
        let record = held
            .records
            .iter()
            .find(|row| row.source_id.as_deref() == Some(EDITION))
            .unwrap();
        held.set_review(SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: ReviewDecision::Rejected,
            reviewed_at: 30,
        });
        sources::save(&held, &path).unwrap();
        let rejected = json_response(address, &url);
        assert!(rejected["edition"]["first_release"].is_null());
        assert_eq!(
            rejected["edition"]["external_credits"],
            serde_json::json!([])
        );
        assert_eq!(rejected["edition"]["credits"], edition["credits"]);
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn contextual_initials_link_all_roles_on_the_exact_track_without_creating_an_alias() {
    use aede_core::model::Credit;
    const WRITER: &str = "55555555-5555-4555-8555-555555555555";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (track, artist, mut held) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.artists[1].name = "R. Example".into();
            catalog.credits.push(Credit {
                artist_id: 1,
                entity_kind: EntityKind::Track,
                entity_id: 0,
                role: "lyricist".into(),
                source: "tags".into(),
                credited_as: None,
                attributes: vec![],
                began: None,
                ended: None,
                order: None,
                source_id: None,
            });
            let mut fact = claim(catalog, 0, RECORDING, 10);
            let Facts::Track(facts) = &mut fact.facts else {
                unreachable!()
            };
            let mut writer = facts.works[0].credits[0].clone();
            writer.artist_name = "Randy Example".into();
            writer.role = "writer".into();
            facts.works[0].credits = vec![writer.clone()];
            writer.role = "instrument".into();
            facts.credits.push(writer);
            let mut held = Sources::default();
            held.set(fact);
            (
                EntityRef::of(catalog, EntityKind::Track, 0)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Artist, 1)
                    .unwrap()
                    .to_token(),
                held,
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let shared = state.clone();
        let (address, server) = start_server(state).await;
        let url = format!("/api/v1/track?ref={}", encoded(&track));
        let detail = json_response(address, &url);
        let writer: Vec<_> = detail["external_credits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["artist_mbid"] == WRITER)
            .collect();
        assert_eq!(writer.len(), 2);
        assert!(writer.iter().all(|row| row["reference"] == artist));
        let artist_page =
            json_response(address, &format!("/api/v1/artist?ref={}", encoded(&artist)));
        let contributions = &artist_page["credit_contributions"]["tracks"];
        assert_eq!(contributions["total"], 1);
        assert_eq!(contributions["items"][0]["reference"], track);
        assert_eq!(
            contributions["items"][0]["roles"],
            serde_json::json!(["instrument", "lyricist", "writer"])
        );
        {
            let guard = shared.catalog.read().await;
            assert!(guard.as_ref().unwrap().artists[1].mbid.is_none());
        }
        let Facts::Track(facts) = &mut held.records[0].facts else {
            unreachable!()
        };
        let mut rival = facts.works[0].credits[0].clone();
        rival.artist_mbid = "77777777-7777-4777-8777-777777777777".into();
        rival.artist_name = "Robert Example".into();
        facts.works[0].credits.push(rival);
        sources::save(&held, &path).unwrap();
        let ambiguous = json_response(address, &url);
        assert!(
            ambiguous["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["artist_mbid"] == WRITER)
                .all(|row| row["reference"].is_null())
        );
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn artist_memberships_keep_distinct_periods_and_track_versions_keep_identity_and_trust() {
    use aede_core::model::{AudioFile, CreditAttribute};
    use aede_core::sources::{ArtistFacts, Membership, Side};
    const LIVE: &str = "77777777-7777-4777-8777-777777777777";
    const GROUP: &str = "88888888-8888-4888-8888-888888888888";
    const EXTERNAL: &str = "99999999-9999-4999-8999-999999999999";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (selected, reissue, live, group, player, mut held) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.recordings[2].mbid = Some(LIVE.into());
            catalog.artists[0].mbid = Some(GROUP.into());
            catalog.artists[1].mbid = Some(PERFORMER.into());
            for artist_id in [0, 1] {
                catalog.credits.push(aede_core::model::Credit {
                    artist_id,
                    entity_kind: EntityKind::Track,
                    entity_id: 0,
                    role: "instrument".into(),
                    credited_as: None,
                    attributes: Vec::new(),
                    began: None,
                    ended: None,
                    order: None,
                    source: "tags".into(),
                    source_id: None,
                });
            }
            aede_core::model::rebuild_relations(catalog);
            catalog.files.push(AudioFile {
                id: 3,
                path: "/music/reissue/01.flac".into(),
                ..Default::default()
            });
            let mut placement = catalog.tracks[0].clone();
            placement.id = 3;
            placement.file_id = 3;
            placement.release_id = Some(1);
            catalog.tracks.push(placement);
            catalog.recordings[0].track_ids.push(3);
            catalog.releases[1].track_ids.push(3);

            let mut held = Sources::default();
            held.set(claim(catalog, 0, RECORDING, 10));
            let mut version = claim(catalog, 2, LIVE, 20);
            let Facts::Track(facts) = &mut version.facts else {
                unreachable!()
            };
            facts.works[0].attributes.push(CreditAttribute {
                id: None,
                name: "live".into(),
                value: None,
                credited_as: None,
            });
            held.set(version);
            held.set(SourceRecord {
                key: catalog.artists[0].key.clone(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(GROUP.into()),
                fetched_at: 20,
                confidence: Confidence::Identified,
                facts: Facts::Artist(ArtistFacts {
                    members: [
                        (PERFORMER, "Player", "1980", Some("1983")),
                        (PERFORMER, "Player", "1997", None),
                        (EXTERNAL, "Visiting player", "2000", None),
                    ]
                    .into_iter()
                    .map(|(mbid, name, began, ended)| Membership {
                        mbid: mbid.into(),
                        name: name.into(),
                        side: Side::Player,
                        kind: "member of band".into(),
                        attributes: vec!["keyboard".into()],
                        began: Some(began.into()),
                        ended: ended.map(str::to_owned),
                        over: Some(ended.is_some()),
                        credited_as: None,
                        relation_id: None,
                        role_id: None,
                        direction: None,
                    })
                    .collect(),
                    ..Default::default()
                }),
            });
            let r = |kind, id| EntityRef::of(catalog, kind, id).unwrap().to_token();
            (
                r(EntityKind::Track, 0),
                r(EntityKind::Track, 3),
                r(EntityKind::Track, 2),
                r(EntityKind::Artist, 0),
                r(EntityKind::Artist, 1),
                held,
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let shared = state.clone();
        let (address, server) = start_server(state).await;
        let artist = json_response(address, &format!("/api/v1/artist?ref={}", encoded(&group)));
        assert_eq!(artist["memberships"]["total"], 3);
        let rows = artist["memberships"]["items"].as_array().unwrap();
        assert!(
            rows[..2]
                .iter()
                .all(|row| row["reference"] == player && row["side"] == "member")
        );
        assert_eq!(rows[0]["ended"], "1983");
        assert_eq!(rows[1]["began"], "1997");
        assert_eq!(rows[1]["over"], false);
        assert!(rows[2]["reference"].is_null());
        let member_ref = rows[2]["contributor"]["reference"].as_str().unwrap();
        assert_eq!(member_ref, format!("artist:mbid:{EXTERNAL}"));
        let profile = json_response(
            address,
            &format!("/api/v1/music?ref={}", encoded(member_ref)),
        );
        assert_eq!(profile["title"], "Visiting player");
        assert_eq!(profile["groups"], serde_json::json!([]));
        let appearances = |reference: &str, offset: usize| {
            json_response(
                address,
                &format!("/api/v1/music?ref={}&offset={offset}", encoded(reference)),
            )
        };
        let local = appearances(&player, 0);
        let items = local["participations"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["kind"], "album");
        assert_eq!(items[1]["kind"], "album");
        assert_eq!(items[2]["kind"], "track");
        assert_eq!(items[2]["reference"], reissue);
        assert_eq!(
            appearances(&player, 2)["participations"]["items"],
            serde_json::json!([items[2]])
        );
        assert_eq!(appearances(member_ref, 0)["participations"]["total"], 0);
        {
            let mut guard = shared.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            for name in ["Visiting player", "Visitor credited under another spelling"] {
                catalog.artists.push(aede_core::model::Artist {
                    id: catalog.artists.len() as u32,
                    name: name.into(),
                    key: aede_core::text::normalize(name),
                    mbid: Some(EXTERNAL.into()),
                    ..Default::default()
                });
            }
            let mut visit = claim(catalog, 0, RECORDING, 21);
            let Facts::Track(facts) = &mut visit.facts else {
                unreachable!()
            };
            let mut credit = facts.credits[0].clone();
            credit.artist_mbid = EXTERNAL.into();
            credit.artist_name = "Visiting player".into();
            credit.relation_id = Some("visiting-player".into());
            facts.credits.push(credit);
            held.set(visit);
        }
        sources::save(&held, &path).unwrap();
        let artist = json_response(address, &format!("/api/v1/artist?ref={}", encoded(&group)));
        let visitor = &artist["memberships"]["items"][2];
        assert!(visitor["reference"].is_null());
        assert_eq!(visitor["contributor"]["reference"], member_ref);
        let visit = appearances(member_ref, 0);
        assert!(visit["artist"].is_null());
        assert_eq!(visit["title"], "Visiting player");
        assert_eq!(visit["participations"]["total"], 2);
        assert_eq!(visit["participations"]["items"][0]["kind"], "album");
        assert_eq!(visit["participations"]["items"][1]["reference"], reissue);
        let relations = |reference: &str| {
            json_response(
                address,
                &format!("/api/v1/relations?ref={}", encoded(reference)),
            )
        };
        let band_links = relations(&group);
        let collaborators = band_links["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["reason"] == "collaborators" && row["reference"] == player)
            .unwrap();
        assert_eq!(collaborators["evidence"][0]["reference"], selected);
        assert!(
            band_links["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "members"
                    && row["reference"] == member_ref
                    && row["source"] == sources::MUSICBRAINZ
                    && row["detail"].as_str().unwrap().contains("2000"))
        );
        assert!(
            relations(member_ref)["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "complete_album")
        );
        let track_links = relations(&selected);
        let member_links = relations(member_ref);
        assert!(member_links["items"].as_array().unwrap().iter().any(|row| {
            row["reason"] == "bands"
                && row["reference"] == group
                && row["source"] == sources::MUSICBRAINZ
                && row["detail"].as_str().unwrap().contains("2000")
        }));
        assert!(
            track_links["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "recording_credits"
                    && row["reference"] == member_ref
                    && row["source"] == sources::MUSICBRAINZ)
        );
        assert!(
            track_links["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "same_recording" && row["reference"] == reissue)
        );
        let url = format!("/api/v1/track?ref={}", encoded(&selected));
        let detail = json_response(address, &url);
        let versions = &detail["track_versions"];
        assert_eq!(versions["same_recording"]["total"], 1);
        assert_eq!(versions["same_recording"]["items"][0]["reference"], reissue);
        assert_eq!(versions["same_work"]["total"], 1);
        assert_eq!(versions["same_work"]["items"][0]["reference"], live);
        assert_eq!(
            versions["same_work"]["items"][0]["qualifiers"],
            serde_json::json!(["live"])
        );
        let rejected = held
            .records
            .iter()
            .find(|row| row.source_id.as_deref() == Some(LIVE))
            .unwrap();
        held.set_review(SourceReview {
            entity: rejected.entity(),
            source: rejected.source.clone(),
            source_id: rejected.source_id.clone(),
            decision: ReviewDecision::Rejected,
            reviewed_at: 30,
        });
        sources::save(&held, &path).unwrap();
        assert_eq!(
            json_response(address, &url)["track_versions"]["same_work"]["total"],
            0
        );
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn music_cards_follow_trusted_parent_works_contributors_and_exact_editions() {
    use aede_core::sources::WorkParentLink;
    const CHILD: &str = "44444444-4444-4444-8444-444444444444";
    const PARENT: &str = "66666666-6666-4666-8666-666666666666";
    const FIRST: &str = "77777777-7777-4777-8777-777777777777";
    const LIVE: &str = "88888888-8888-4888-8888-888888888888";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (mut sources, track, release_group) = {
            let mut guard = state.catalog.write().await;
            let c = guard.as_mut().unwrap();
            c.recordings[0].mbid = Some(RECORDING.into());
            c.recordings[2].mbid = Some(LIVE.into());
            c.recordings[0].isrc = Some("USABC2600001".into());
            c.release_groups[0].release_ids = vec![0, 2];
            let mut sources = Sources::default();
            for (placement, recording, id, order) in [(0, RECORDING, CHILD, 2), (2, LIVE, FIRST, 1)]
            {
                let mut source = claim(c, placement, recording, 10);
                let Facts::Track(facts) = &mut source.facts else {
                    unreachable!()
                };
                facts.works[0].mbid = id.into();
                facts.works[0].parents.push(WorkParentLink {
                    mbid: PARENT.into(),
                    title: "Suite pour ensemble".into(),
                    order: Some(order),
                    ..Default::default()
                });
                sources.set(source);
            }
            (
                sources,
                EntityRef::of(c, EntityKind::Track, 0).unwrap().to_token(),
                EntityRef::of(c, EntityKind::ReleaseGroup, 0)
                    .unwrap()
                    .to_token(),
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&sources, &path).unwrap();
        let (address, server) = start_server(state).await;
        let read = |r: &str| json_response(address, &format!("/api/v1/music?ref={}", encoded(r)));
        let track_detail =
            json_response(address, &format!("/api/v1/track?ref={}", encoded(&track)));
        let performer = track_detail["external_credits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|credit| credit["artist_mbid"] == PERFORMER)
            .unwrap();
        let artist_ref = performer["contributor"]["reference"].as_str().unwrap();
        let person = read(artist_ref);
        assert_eq!(person["title"], "Player");
        assert_eq!(person["roles"], serde_json::json!(["instrument"]));
        assert_eq!(person["groups"][0]["total"], 2);
        assert_eq!(person["groups"][2]["kind"], "editions");
        assert_eq!(person["groups"][2]["total"], 2);
        let appearances = json_response(
            address,
            &format!("/api/v1/music?ref={}&offset=0", encoded(artist_ref)),
        );
        assert_eq!(appearances["participations"]["total"], 2);
        assert_eq!(appearances["participations"]["items"][0]["kind"], "album");
        let recording = read(&format!("recording:{RECORDING}"));
        assert_eq!(recording["isrc"], "USABC2600001");
        assert_eq!(recording["groups"][0]["items"][0]["reference"], track);
        assert_eq!(
            recording["groups"][1]["items"][0]["reference"],
            format!("work:{CHILD}")
        );
        let work = read(&format!("work:{CHILD}"));
        assert_eq!(
            work["groups"][0]["items"][0]["reference"],
            format!("work:{PARENT}")
        );
        assert_eq!(work["external_credits"][0]["role"], "composer");
        let suite = read(&format!("work:{PARENT}"));
        assert_eq!(suite["groups"][1]["total"], 2);
        assert_eq!(
            suite["groups"][1]["items"][0]["reference"],
            format!("work:{FIRST}")
        );
        assert_eq!(
            suite["groups"][1]["items"][1]["reference"],
            format!("work:{CHILD}")
        );
        assert_eq!(read(&release_group)["groups"][0]["total"], 2);
        let record = sources
            .records
            .iter()
            .find(|row| row.source_id.as_deref() == Some(LIVE))
            .unwrap();
        sources.set_review(SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: ReviewDecision::Rejected,
            reviewed_at: 20,
        });
        sources::save(&sources, &path).unwrap();
        assert_eq!(read(&format!("work:{PARENT}"))["groups"][1]["total"], 1);
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}
