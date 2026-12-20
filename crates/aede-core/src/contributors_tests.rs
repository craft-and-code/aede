use super::*;
use crate::model::{Artist, AudioFile, Recording, Release, ReleaseGroup, Track};
use crate::sources::{
    Confidence, CreditLink, Facts, ReleaseFacts, ReviewDecision, SourceRecord, TrackFacts, WorkLink,
};

fn credit(mbid: &str, name: &str) -> CreditLink {
    CreditLink {
        relation_id: Some("relation-1".into()),
        role_id: None,
        role: "producer".into(),
        direction: None,
        artist_mbid: mbid.into(),
        artist_name: name.into(),
        credited_as: Some("Watt".into()),
        attributes: vec![],
        began: None,
        ended: None,
        over: None,
        order: None,
    }
}

fn source(path: &str, artist_mbid: &str, confidence: Confidence) -> SourceRecord {
    SourceRecord {
        key: path.into(),
        source: "musicbrainz".into(),
        source_id: Some("recording-1".into()),
        fetched_at: 2,
        confidence,
        facts: Facts::Track(TrackFacts {
            recording: Some("recording-1".into()),
            credits: vec![credit(artist_mbid, "Andrew Watt")],
            works: vec![WorkLink {
                mbid: "work-1".into(),
                title: "A Song".into(),
                credits: vec![credit(artist_mbid, "Andrew Watt")],
                ..Default::default()
            }],
            relationships_complete: true,
            ..Default::default()
        }),
    }
}

fn catalog() -> Catalog {
    Catalog {
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/one.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/reissue.flac".into(),
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                file_id: 0,
                recording_id: 0,
                mbid: Some("recording-1".into()),
                ..Default::default()
            },
            Track {
                id: 1,
                file_id: 1,
                recording_id: 0,
                mbid: Some("recording-1".into()),
                ..Default::default()
            },
        ],
        recordings: vec![Recording {
            id: 0,
            mbid: Some("recording-1".into()),
            track_ids: vec![0, 1],
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn source_only_artist_is_grouped_by_identity_across_placements_and_scopes() {
    let catalog = catalog();
    let mut sources = Sources::default();
    sources.set(source(
        "/music/one.flac",
        "artist-1",
        Confidence::Identified,
    ));
    sources.set(source(
        "/music/reissue.flac",
        "artist-1",
        Confidence::Identified,
    ));
    let people = sourced(&catalog, &sources);
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].mbid, "artist-1");
    assert_eq!(people[0].recording_ids, vec![0]);
    assert_eq!(people[0].work_mbids, vec!["work-1"]);
    assert!(matches_name(&people[0], "Watt", true));
}

#[test]
fn excluded_recording_work_and_edition_credits_do_not_supply_contributor_navigation() {
    use crate::model::EntityKind;
    use crate::user::EntityRef;

    let mut catalog = catalog();
    catalog.releases.push(Release {
        id: 0,
        key: "edition".into(),
        title: "Local Edition".into(),
        folder: "/music/edition".into(),
        mbid: Some("edition-1".into()),
        ..Default::default()
    });
    let mut sources = Sources::default();
    sources.set(source(
        "/music/one.flac",
        "artist-1",
        Confidence::Identified,
    ));
    sources.set(SourceRecord {
        key: EntityRef::of(&catalog, EntityKind::Release, 0).unwrap().key,
        source: "musicbrainz".into(),
        source_id: Some("edition-1".into()),
        fetched_at: 4,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            edition_mbid: Some("edition-1".into()),
            relationships_complete: true,
            credits: vec![credit("artist-1", "Andrew Watt")],
            ..Default::default()
        }),
    });
    let edges: Vec<_> = crate::graph::edges(&catalog, &sources)
        .into_iter()
        .filter(|edge| edge.reference.kind == "credit:producer")
        .collect();
    assert_eq!(edges.len(), 3);
    let edition = edges
        .iter()
        .find(|edge| edge.reference.target.kind == EntityKind::Release)
        .unwrap();
    sources.exclude_credit(edition.reference.clone(), 5);
    let person = sourced_by_mbid(&catalog, &sources, "artist-1").unwrap();
    assert!(person.release_ids.is_empty());
    assert_eq!(person.recording_ids, [0]);
    let work = edges
        .iter()
        .find(|edge| edge.reference.target.kind == EntityKind::Work)
        .unwrap();
    sources.exclude_credit(work.reference.clone(), 6);
    let person = sourced_by_mbid(&catalog, &sources, "artist-1").unwrap();
    assert!(person.work_mbids.is_empty());
    assert_eq!(person.recording_ids, [0]);
    let recording = edges
        .iter()
        .find(|edge| edge.reference.target.kind == EntityKind::Recording)
        .unwrap();
    sources.exclude_credit(recording.reference.clone(), 7);
    assert!(sourced(&catalog, &sources).is_empty());
    assert!(sourced_by_mbid(&catalog, &sources, "artist-1").is_none());
    assert_eq!(
        sources
            .credit_links(&catalog)
            .iter()
            .filter(|link| link.excluded)
            .count(),
        2
    );
    assert!(sources.edition_credit_links(&catalog)[0].excluded);
    assert!(sources.restore_credit(&recording.reference));
    assert_eq!(sourced(&catalog, &sources)[0].recording_ids, [0]);
}

#[test]
fn symbolic_credit_spellings_support_exact_and_partial_search() {
    let catalog = catalog();
    let mut observation = source("/music/one.flac", "artist-1", Confidence::Identified);
    let Facts::Track(facts) = &mut observation.facts else {
        panic!("track facts");
    };
    facts.credits[0].artist_name = "!!!".into();
    facts.credits[0].credited_as = Some("???".into());
    facts.works.clear();
    let sources = Sources {
        records: vec![observation],
        ..Default::default()
    };
    let people = sourced(&catalog, &sources);
    assert!(matches_name(&people[0], " !!! ", true));
    assert!(matches_name(&people[0], "???", true));
    assert!(matches_name(&people[0], "!!", false));
    assert!(!matches_name(&people[0], "!!", true));
    assert!(!matches_name(&people[0], "...", false));
    assert!(!matches_name(&people[0], " ", false));
}

#[test]
fn m1_audit_contributor_uuid_casing_keeps_one_identity_and_every_recording() {
    let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = mbid.to_ascii_uppercase();
    let mut catalog = catalog();
    catalog.tracks[1].recording_id = 1;
    catalog.tracks[1].mbid = Some("recording-2".into());
    catalog.recordings[0].track_ids = vec![0];
    catalog.recordings.push(Recording {
        id: 1,
        mbid: Some("recording-2".into()),
        track_ids: vec![1],
        ..Default::default()
    });
    let records = [mbid, &upper]
        .into_iter()
        .enumerate()
        .map(|(index, id)| {
            let mut record = source(&catalog.files[index].path, id, Confidence::Identified);
            record.source_id = Some(format!("recording-{}", index + 1));
            let Facts::Track(facts) = &mut record.facts else {
                panic!("track facts")
            };
            facts.recording = record.source_id.clone();
            facts.works.clear();
            record
        })
        .collect();
    let sources = Sources {
        records,
        ..Default::default()
    };
    let people = sourced(&catalog, &sources);
    assert_eq!(
        people.len(),
        1,
        "UUID spelling does not split a contributor"
    );
    assert_eq!(people[0].recording_ids, [0, 1]);
    for selector in [mbid, &upper] {
        assert_eq!(
            sourced_by_mbid(&catalog, &sources, selector)
                .unwrap()
                .recording_ids,
            [0, 1]
        );
    }
    catalog.artists.push(Artist {
        mbid: Some(upper),
        ..Default::default()
    });
    assert!(
        sourced(&catalog, &sources).is_empty(),
        "the now-local identity is not source-only"
    );
}

#[test]
fn m1_audit_contributor_work_ids_deduplicate_uuid_case_without_losing_credit_evidence() {
    let catalog = catalog();
    for work in ["abcdefab-cdef-4abc-8def-abcdefabcdef", "legacy-work"] {
        let upper = work.to_ascii_uppercase();
        let records = [work, &upper]
            .into_iter()
            .enumerate()
            .map(|(index, id)| {
                let mut record = source(
                    &catalog.files[index].path,
                    "12345678-1234-4234-8234-123456789abc",
                    Confidence::Identified,
                );
                let Facts::Track(facts) = &mut record.facts else {
                    panic!("track facts")
                };
                facts.credits[0].role = if index == 0 { "producer" } else { "engineer" }.into();
                facts.works[0].mbid = id.into();
                facts.works[0].credits[0].role = "composer".into();
                record
            })
            .collect();
        let held = Sources {
            records,
            ..Default::default()
        };
        let before = crate::sources::to_json(&held);
        let people = sourced(&catalog, &held);
        assert_eq!(people.len(), 1);
        assert_eq!(
            people[0].work_mbids.len(),
            if crate::musicbrainz::valid_id(work) {
                1
            } else {
                2
            }
        );
        assert!(
            people[0]
                .work_mbids
                .iter()
                .all(|id| id == work || id == &upper)
        );
        let roles = held
            .credit_links(&catalog)
            .into_iter()
            .map(|link| link.credit.role)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            roles,
            ["composer", "engineer", "producer"]
                .into_iter()
                .map(str::to_string)
                .collect()
        );
        assert_eq!(crate::sources::to_json(&held), before);
    }
}

#[test]
fn local_or_untrusted_identity_is_not_promoted_as_source_only() {
    let mut catalog = catalog();
    let mut sources = Sources::default();
    sources.set(source(
        "/music/one.flac",
        "artist-1",
        Confidence::Matched(90),
    ));
    assert!(sourced(&catalog, &sources).is_empty());

    sources.set(source(
        "/music/one.flac",
        "artist-1",
        Confidence::Identified,
    ));
    catalog.artists.push(Artist {
        id: 0,
        mbid: Some("artist-1".into()),
        ..Default::default()
    });
    assert!(sourced(&catalog, &sources).is_empty());
}

#[test]
fn m1_audit_default_contributor_lists_preserve_tagged_legacy_and_ambiguous_exclusions() {
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for (tagged, credited, expected) in [
        (vec!["opaque-id".to_string()], "opaque-id", 0),
        (vec!["OPAQUE-ID".into()], "opaque-id", 1),
        (vec![uuid.into(), uuid.to_ascii_uppercase()], uuid, 0),
    ] {
        let mut catalog = catalog();
        catalog.artists = tagged
            .into_iter()
            .enumerate()
            .map(|(id, mbid)| Artist {
                id: id as Id,
                name: format!("Local Artist {id}"),
                key: format!("local artist {id}"),
                mbid: Some(mbid),
                ..Default::default()
            })
            .collect();
        let held = Sources {
            records: vec![source("/music/one.flac", credited, Confidence::Identified)],
            ..Default::default()
        };
        let before = crate::sources::to_json(&held);
        assert_eq!(sourced(&catalog, &held).len(), expected, "{credited}");
        assert!(
            sourced_by_mbid(&catalog, &held, credited).is_some(),
            "explicit external identity remains readable"
        );
        assert_eq!(crate::sources::to_json(&held), before);
    }
}

#[test]
fn accepting_then_rejecting_a_source_claim_controls_contributor_navigation() {
    let catalog = catalog();
    let mut sources = Sources::default();
    sources.set(source(
        "/music/one.flac",
        "artist-1",
        Confidence::Matched(90),
    ));
    let id = sources.review_items(&catalog)[0].id.clone();
    assert!(sourced(&catalog, &sources).is_empty());
    sources
        .decide(&catalog, &id, ReviewDecision::Accepted, 3)
        .unwrap();
    assert_eq!(sourced(&catalog, &sources).len(), 1);
    sources
        .decide(&catalog, &id, ReviewDecision::Rejected, 4)
        .unwrap();
    assert!(sourced(&catalog, &sources).is_empty());
}

#[test]
fn equal_names_with_different_ids_remain_distinct() {
    let catalog = catalog();
    let mut sources = Sources::default();
    sources.set(source(
        "/music/one.flac",
        "artist-1",
        Confidence::Identified,
    ));
    sources.set(source(
        "/music/reissue.flac",
        "artist-2",
        Confidence::Identified,
    ));
    let people = sourced(&catalog, &sources);
    assert_eq!(people.len(), 2);
    assert_eq!(people[0].name, people[1].name);
    assert_ne!(people[0].mbid, people[1].mbid);
}

#[test]
fn equally_recent_edition_names_are_stable_across_source_order() {
    let mut catalog = catalog();
    catalog.release_groups.push(ReleaseGroup {
        id: 0,
        mbid: "group-1".into(),
        ..Default::default()
    });
    for id in 0..2 {
        catalog.releases.push(Release {
            id,
            key: format!("edition-{id}"),
            title: format!("Edition {id}"),
            folder: format!("/music/edition-{id}"),
            mbid: Some(format!("edition-{id}")),
            release_group_id: Some(0),
            ..Default::default()
        });
    }
    let editions: Vec<_> = ["Zed Name", "Alpha Name"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| SourceRecord {
            key: crate::user::EntityRef::of(&catalog, crate::model::EntityKind::Release, id as u32)
                .unwrap()
                .key,
            source: "musicbrainz".into(),
            source_id: Some("group-1".into()),
            fetched_at: 2,
            confidence: Confidence::Identified,
            facts: Facts::Release(ReleaseFacts {
                edition_mbid: Some(format!("edition-{id}")),
                credits: vec![credit("artist-1", name)],
                relationships_complete: true,
                ..Default::default()
            }),
        })
        .collect();
    let first = sourced(
        &catalog,
        &Sources {
            records: editions.clone(),
            ..Default::default()
        },
    );
    let reversed = sourced(
        &catalog,
        &Sources {
            records: editions.into_iter().rev().collect(),
            ..Default::default()
        },
    );
    assert_eq!(first, reversed);
    assert_eq!(first[0].name, "Alpha Name");
}
