use super::*;
use crate::model::{AudioFile, Recording, Track};
use crate::sources::{CreditLink, Facts, SourceRecord, TrackFacts, WorkLink, WorkParentLink};

fn catalog() -> Catalog {
    Catalog {
        files: (0..2)
            .map(|id| AudioFile {
                id,
                path: format!("/music/{id}.flac"),
                ..Default::default()
            })
            .collect(),
        tracks: (0..2)
            .map(|id| Track {
                id,
                file_id: id,
                recording_id: 0,
                mbid: Some("recording-1".into()),
                ..Default::default()
            })
            .collect(),
        recordings: vec![Recording {
            id: 0,
            mbid: Some("recording-1".into()),
            track_ids: vec![0, 1],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn source(id: u32, confidence: Confidence, fetched_at: u64, name: &str) -> SourceRecord {
    SourceRecord {
        key: format!("/music/{id}.flac"),
        source: "musicbrainz".into(),
        source_id: Some("recording-1".into()),
        confidence,
        fetched_at,
        facts: Facts::Track(TrackFacts {
            recording: Some("recording-1".into()),
            credits: vec![CreditLink {
                relation_id: Some("credit-1".into()),
                role_id: None,
                role: "producer".into(),
                direction: None,
                artist_mbid: "artist-1".into(),
                artist_name: name.into(),
                credited_as: None,
                attributes: vec![],
                began: None,
                ended: None,
                over: None,
                order: None,
            }],
            works: vec![WorkLink {
                mbid: "work-1".into(),
                title: name.into(),
                parents: vec![WorkParentLink {
                    mbid: "parent-1".into(),
                    title: name.into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            relationships_complete: true,
            ..Default::default()
        }),
    }
}

#[test]
fn unnumbered_memberships_keep_each_period_and_merge_reciprocal_observations() {
    use crate::model::Artist;
    use crate::sources::{ArtistFacts, MUSICBRAINZ, Membership};

    let catalog = Catalog {
        artists: ["The Band", "The Player"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Artist {
                id: index as _,
                key: name.to_ascii_lowercase(),
                name: name.into(),
                mbid: Some(format!("artist-{index}")),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let member = Membership {
        relation_id: None,
        role_id: None,
        direction: Some("backward".into()),
        mbid: "artist-1".into(),
        name: "The Player".into(),
        credited_as: None,
        side: Side::Player,
        kind: "member of band".into(),
        attributes: vec!["guitar".into(), "vocals".into()],
        began: Some("1968".into()),
        ended: Some("1979".into()),
        over: Some(true),
    };
    let rows = |index: usize, members| SourceRecord {
        key: catalog.artists[index].key.clone(),
        source: MUSICBRAINZ.into(),
        source_id: catalog.artists[index].mbid.clone(),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            members,
            ..Default::default()
        }),
    };
    let mut sources = Sources {
        records: vec![
            rows(
                0,
                vec![
                    member.clone(),
                    Membership {
                        began: Some("1997".into()),
                        ended: None,
                        over: Some(false),
                        ..member.clone()
                    },
                ],
            ),
            rows(
                1,
                vec![Membership {
                    mbid: "artist-0".into(),
                    name: "The Band".into(),
                    direction: Some("forward".into()),
                    attributes: vec!["vocals".into(), "guitar".into()],
                    side: Side::Group,
                    ..member
                }],
            ),
        ],
        ..Default::default()
    };
    let projected = edges(&catalog, &sources);
    sources.records.reverse();
    assert_eq!(edges(&catalog, &sources), projected);
    assert_eq!(projected.len(), 2);
    for (period, weight) in [("1968", 2), ("1997", 1)] {
        let edge = projected
            .iter()
            .find(|edge| edge.began.as_deref() == Some(period))
            .unwrap();
        assert_eq!(edge.weight, weight);
        if weight == 2 {
            assert_eq!(edge.direction.as_deref(), Some("forward"));
        }
        assert_eq!(select(&projected, &edge.reference.id()).unwrap(), *edge);
        assert!(edge.reference.provider_source_id().is_none());
        assert_eq!(
            crate::catalog_export::edge_json(edge, None).get("source_id"),
            Some(&crate::json::Json::Null)
        );
    }
}

#[test]
fn unnumbered_memberships_distinguish_ended_states_without_changing_unambiguous_selectors() {
    use crate::model::Artist;
    use crate::sources::{ArtistFacts, MUSICBRAINZ, Membership};

    let catalog = Catalog {
        artists: ["Band", "Player"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Artist {
                id: index as _,
                key: name.to_ascii_lowercase(),
                name: name.into(),
                mbid: Some(format!("artist-{index}")),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let ongoing = Membership {
        relation_id: None,
        role_id: None,
        direction: Some("backward".into()),
        mbid: "artist-1".into(),
        name: "Player".into(),
        credited_as: None,
        side: Side::Player,
        kind: "member of band".into(),
        attributes: Vec::new(),
        began: None,
        ended: None,
        over: Some(false),
    };
    let rows = |index: usize, members| SourceRecord {
        key: catalog.artists[index].key.clone(),
        source: MUSICBRAINZ.into(),
        source_id: catalog.artists[index].mbid.clone(),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            members,
            ..Default::default()
        }),
    };
    let reciprocal = Membership {
        mbid: "artist-0".into(),
        name: "Band".into(),
        direction: Some("forward".into()),
        side: Side::Group,
        ..ongoing.clone()
    };
    let mut held = Sources {
        records: vec![
            rows(0, vec![ongoing.clone()]),
            rows(1, vec![reciprocal.clone()]),
        ],
        ..Default::default()
    };
    let grouped = edges(&catalog, &held);
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0].weight, 2);
    assert_eq!(grouped[0].reference.source_id, None);
    let legacy_selector = grouped[0].reference.id();

    held.records[0] = rows(
        0,
        vec![
            ongoing.clone(),
            Membership {
                over: Some(true),
                ..ongoing.clone()
            },
        ],
    );
    let split = edges(&catalog, &held);
    assert_eq!(split.len(), 2);
    assert!(select(&split, &legacy_selector).is_err());
    for (over, weight) in [(Some(false), 2), (Some(true), 1)] {
        let edge = split.iter().find(|edge| edge.over == over).unwrap();
        assert_eq!(edge.weight, weight);
        assert_eq!(edge.reference.provider_source_id(), None);
        assert_eq!(select(&split, &edge.reference.id()).unwrap(), *edge);
    }
    held.records.reverse();
    let selectors = |rows: &[GraphEdge]| {
        rows.iter()
            .map(|edge| (edge.reference.id(), edge.over, edge.weight))
            .collect::<Vec<_>>()
    };
    assert_eq!(selectors(&edges(&catalog, &held)), selectors(&split));

    let mut numbered = held.clone();
    for record in &mut numbered.records {
        let Facts::Artist(facts) = &mut record.facts else {
            unreachable!();
        };
        for member in &mut facts.members {
            member.relation_id = Some("membership-1".into());
        }
    }
    let group = edges(&catalog, &numbered);
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].weight, 3);
    assert_eq!(
        group[0].reference.provider_source_id(),
        Some("membership-1")
    );

    held.records = vec![
        rows(
            0,
            vec![
                ongoing.clone(),
                Membership {
                    over: Some(true),
                    ..ongoing.clone()
                },
                Membership {
                    over: None,
                    ..ongoing
                },
            ],
        ),
        rows(1, vec![reciprocal]),
    ];
    let split_with_unknown = edges(&catalog, &held);
    assert_eq!(split_with_unknown.len(), 3);
    assert_eq!(
        select(&split_with_unknown, &legacy_selector).unwrap().over,
        None
    );
}

#[test]
fn repeated_relationships_keep_trusted_evidence_and_count_every_observation() {
    let catalog = catalog();
    let rows = [
        source(0, Confidence::matched(90), 20, "Alpha Untrusted"),
        source(1, Confidence::Identified, 10, "Zed Trusted"),
    ];
    for records in [rows.to_vec(), rows.into_iter().rev().collect()] {
        let sources = Sources {
            records,
            ..Default::default()
        };
        let projected = edges(&catalog, &sources);
        assert_eq!(projected.len(), 3);
        assert!(projected.iter().all(|edge| edge.trusted));
        assert!(projected.iter().all(|edge| edge.weight == 2));
        assert!(projected.iter().all(|edge| edge.fetched_at == Some(10)));
        assert_eq!(sources.records.len(), 2, "the original claims are retained");
    }
}

#[test]
fn repeated_trusted_relationships_display_the_most_recent_snapshot() {
    let catalog = catalog();
    let rows = [
        source(0, Confidence::Identified, 10, "Alpha Old"),
        source(1, Confidence::Identified, 20, "Zed New"),
    ];
    let first = edges(
        &catalog,
        &Sources {
            records: rows.to_vec(),
            ..Default::default()
        },
    );
    let reversed = edges(
        &catalog,
        &Sources {
            records: rows.into_iter().rev().collect(),
            ..Default::default()
        },
    );
    assert_eq!(first, reversed);
    assert!(first.iter().all(|edge| edge.fetched_at == Some(20)));
    assert!(first.iter().all(|edge| edge.weight == 2));
}

#[test]
fn m1_audit_repeated_musicbrainz_relationship_uuid_casing_counts_one_graph_edge() {
    let catalog = catalog();
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for provenance in [
        crate::sources::MUSICBRAINZ,
        crate::acoustid::SOURCE,
        "other",
    ] {
        for id in [uuid, "legacy-relation"] {
            let records = (0..2)
                .map(|index| {
                    let mut record = source(
                        index,
                        Confidence::Identified,
                        u64::from(index),
                        "Example Producer",
                    );
                    record.source = provenance.into();
                    let Facts::Track(facts) = &mut record.facts else {
                        panic!("track facts")
                    };
                    facts.credits[0].relation_id = Some(if index == 0 {
                        id.into()
                    } else {
                        id.to_ascii_uppercase()
                    });
                    record
                })
                .collect();
            let sources = Sources {
                records,
                ..Default::default()
            };
            let credits = edges(&catalog, &sources)
                .into_iter()
                .filter(|edge| edge.reference.kind == "credit:producer")
                .collect::<Vec<_>>();
            let same = provenance == crate::sources::MUSICBRAINZ && id == uuid;
            assert_eq!(
                credits.len(),
                if same { 1 } else { 2 },
                "{provenance}: {id}"
            );
            assert_eq!(credits.iter().map(|edge| edge.weight).sum::<u32>(), 2);
            if same {
                assert_eq!(credits[0].weight, 2);
            }
            let mut simultaneous = sources.clone();
            for record in &mut simultaneous.records {
                record.fetched_at = 10;
            }
            let first = edges(&catalog, &simultaneous);
            simultaneous.records.reverse();
            assert_eq!(
                edges(&catalog, &simultaneous),
                first,
                "{provenance}: {id}: stable snapshot"
            );
        }
    }
}

#[test]
fn credit_exclusions_and_context_survive_musicbrainz_relationship_uuid_casing() {
    let catalog = catalog();
    for provenance in [
        crate::sources::MUSICBRAINZ,
        crate::acoustid::SOURCE,
        crate::fanarttv::SOURCE,
        crate::coverart::SOURCE,
        "manual",
        "other",
    ] {
        for id in ["abcdefab-cdef-4abc-8def-abcdefabcdef", "legacy-credit"] {
            let equivalent =
                provenance == crate::sources::MUSICBRAINZ && crate::musicbrainz::valid_id(id);
            let mut record = source(0, Confidence::Identified, 10, "A Producer");
            record.source = provenance.into();
            let Facts::Track(facts) = &mut record.facts else {
                panic!("track facts")
            };
            facts.credits[0].relation_id = Some(id.into());
            let mut held = Sources {
                records: vec![record],
                ..Default::default()
            };
            let original = credit_reference(&catalog, &held.credit_links(&catalog)[0]).unwrap();
            let mut personal = crate::user::UserData::default();
            personal
                .relation_entry_in(&catalog, crate::user::LOCAL_USER, &original, 11)
                .unwrap()
                .note = Some("Retained credit context".into());
            held.exclude_credit_in(&catalog, original.clone(), 12);
            let mut held = crate::sources::from_json(&crate::sources::to_json(&held)).unwrap();
            let mut changed = held.records[0].clone();
            let Facts::Track(facts) = &mut changed.facts else {
                panic!("track facts")
            };
            facts.credits[0].relation_id = Some(id.to_uppercase());
            held.set(changed);
            let link = &held.credit_links(&catalog)[0];
            let current = credit_reference(&catalog, link).unwrap();
            assert_eq!(link.excluded, equivalent, "{provenance}: {id}");
            assert_eq!(link.trusted, !equivalent);
            assert_eq!(
                personal
                    .find_relation_in(&catalog, crate::user::LOCAL_USER, &current)
                    .is_some(),
                equivalent
            );
            assert!(
                personal
                    .find_relation_in(&catalog, "another-owner", &current)
                    .is_none()
            );
            let mut unrelated = vec![original.clone(); 5];
            unrelated[0].source_id = Some("99999999-9999-4999-8999-999999999999".into());
            unrelated[1].source = EntityRef::new(EntityKind::Artist, "mbid:another-artist");
            unrelated[2].target = EntityRef::new(EntityKind::Recording, "mbid:another-recording");
            unrelated[3].kind = "credit:composer".into();
            unrelated[4].provenance = format!("{provenance}:other");
            for unrelated in unrelated {
                assert!(!same_credit_relation(&catalog, &original, &unrelated));
            }
            assert_eq!(
                crate::credit_edit::exclude(&catalog, &mut held, &current.id(), false).is_ok(),
                equivalent
            );
            assert_eq!(held.credit_exclusions.is_empty(), equivalent);
            assert_eq!(personal.relation_annotations.len(), 1);
        }
    }
}

#[test]
fn a_credit_exclusion_survives_an_external_artist_becoming_local() {
    let mut catalog = catalog();
    let mut sources = Sources {
        records: vec![source(0, Confidence::Identified, 10, "A Producer")],
        ..Default::default()
    };
    let reference = credit_reference(&catalog, &sources.credit_links(&catalog)[0]).unwrap();
    sources.exclude_credit(reference.clone(), 11);
    catalog.artists.push(crate::model::Artist {
        id: 0,
        key: "a producer".into(),
        name: "A Producer".into(),
        mbid: Some("artist-1".into()),
        ..Default::default()
    });
    let link = &sources.credit_links(&catalog)[0];
    assert!(link.excluded);
    assert!(!link.trusted);
    assert_eq!(
        credit_reference(&catalog, link).unwrap().source.key,
        "a producer"
    );
    assert_eq!(
        EntityRef::new(EntityKind::Artist, "mbid:artist-1").resolve(&catalog),
        Some(0)
    );
    catalog.artists.clear();
    assert!(sources.credit_links(&catalog)[0].excluded);
}

#[test]
fn legacy_named_exclusions_match_only_the_same_external_artist_and_can_be_undone() {
    let mut catalog = catalog();
    catalog.artists.push(crate::model::Artist {
        id: 0,
        key: "a producer".into(),
        name: "A Producer".into(),
        mbid: Some("artist-1".into()),
        ..Default::default()
    });
    let mut sources = Sources {
        records: vec![source(0, Confidence::Identified, 10, "A Producer")],
        ..Default::default()
    };
    let reference = credit_reference(&catalog, &sources.credit_links(&catalog)[0]).unwrap();
    let mut legacy = reference.clone();
    legacy.source = EntityRef::new(EntityKind::Artist, "a producer");
    sources.exclude_credit(legacy, 11);
    assert!(sources.credit_links(&catalog)[0].excluded);
    let mut other_artist = reference.clone();
    other_artist.source = EntityRef::new(EntityKind::Artist, "mbid:artist-2");
    assert!(!same_credit_relation(
        &catalog,
        &sources.credit_exclusions[0].relation,
        &other_artist
    ));
    assert!(sources.restore_credit_in(&catalog, &reference));
    assert!(sources.credit_links(&catalog)[0].trusted);
}

#[test]
fn a_new_exclusion_keeps_the_artist_identity_after_local_tags_disappear() {
    let mut catalog = catalog();
    catalog.artists.push(crate::model::Artist {
        id: 0,
        key: "a producer".into(),
        name: "A Producer".into(),
        mbid: Some("artist-1".into()),
        ..Default::default()
    });
    let mut sources = Sources {
        records: vec![source(0, Confidence::Identified, 10, "A Producer")],
        ..Default::default()
    };
    let reference = credit_reference(&catalog, &sources.credit_links(&catalog)[0]).unwrap();
    assert_eq!(reference.source.key, "a producer");
    sources.exclude_credit_in(&catalog, reference, 11);
    assert_eq!(
        sources.credit_exclusions[0].relation.source.key,
        "mbid:artist-1"
    );
    catalog.artists.clear();
    let link = &sources.credit_links(&catalog)[0];
    assert!(link.excluded);
    let external = credit_reference(&catalog, link).unwrap();
    assert!(sources.restore_credit_in(&catalog, &external));
    assert!(sources.credit_links(&catalog)[0].trusted);
}

#[test]
fn a_nonunique_artist_identifier_does_not_hide_new_credit_context_or_exclusions() {
    let files = [
        ("A Producer", "artist-1"),
        ("A. P. Producer", "artist-1"),
        ("A Producer", "artist-2"),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, (name, mbid))| {
        let mut tags = crate::tags::RawTags::default();
        for (key, value) in [
            ("artist", name),
            ("musicbrainz_artistid", mbid),
            ("title", "One Recording"),
            ("musicbrainz_recordingid", "recording-1"),
        ] {
            tags.insert(key, value);
        }
        crate::model::ScannedFile {
            path: format!("/music/{id}.flac"),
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
    let catalog = crate::model::build(files, vec!["/music".into()], 1, &[]);
    assert_eq!(
        catalog
            .artists
            .iter()
            .filter(|artist| artist.mbid.as_deref() == Some("artist-1"))
            .count(),
        2,
        "a shared homonymous spelling cannot establish automatic aliases"
    );
    assert_eq!(
        EntityRef::new(EntityKind::Artist, "mbid:artist-1").resolve(&catalog),
        None,
        "an ambiguous identifier must not select either local artist"
    );
    let mut sources = Sources {
        records: vec![source(0, Confidence::Identified, 10, "A Producer")],
        ..Default::default()
    };
    let reference = credit_reference(&catalog, &sources.credit_links(&catalog)[0]).unwrap();
    let mut user = crate::user::UserData::default();
    user.relation_entry_in(&catalog, crate::user::LOCAL_USER, &reference, 11)
        .unwrap()
        .note = Some("retain the selected credit context".into());
    let context_visible = user
        .find_relation_in(&catalog, crate::user::LOCAL_USER, &reference)
        .is_some_and(|annotation| {
            annotation.note.as_deref() == Some("retain the selected credit context")
        });
    let context_removed = user
        .remove_relation_in(&catalog, crate::user::LOCAL_USER, &reference)
        .unwrap();
    sources.exclude_credit_in(&catalog, reference.clone(), 12);
    let excluded = sources.credit_links(&catalog)[0].excluded;
    let restored = sources.restore_credit_in(&catalog, &reference);
    assert_eq!(
        [context_visible, context_removed, excluded, restored],
        [true; 4],
        "new context and exclusion decisions must remain usable through the selected credit"
    );
    assert!(user.relation_annotations.is_empty());
    assert!(sources.credit_exclusions.is_empty());
    assert!(sources.credit_links(&catalog)[0].trusted);
}

#[test]
fn m1_audit_manual_artist_uuid_casing_uses_the_local_credit_endpoint() {
    let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let mut catalog = catalog();
    catalog.artists.push(crate::model::Artist {
        name: "Example Musician".into(),
        key: "example musician".into(),
        mbid: Some(mbid.to_ascii_uppercase()),
        ..Default::default()
    });
    let mut sources = Sources::default();
    let id = crate::credit_edit::add(
        &catalog,
        &mut sources,
        "recording:recording-1",
        "Example Musician",
        mbid,
        "producer",
        None,
    )
    .unwrap();
    let edge = select(&edges(&catalog, &sources), &id).unwrap();
    assert_eq!(edge.reference.source.resolve(&catalog), Some(0));
    assert_eq!(edge.reference.source.key, "example musician");
}

#[test]
fn m1_audit_external_credit_endpoints_keep_context_exclusions_and_graph_identity() {
    let catalog = catalog();
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for work_scope in [false, true] {
        for id in [uuid, "legacy-endpoint"] {
            let mut original = source(0, Confidence::Identified, 10, "Example Producer");
            let Facts::Track(facts) = &mut original.facts else {
                panic!("track facts")
            };
            facts.works.clear();
            if work_scope {
                facts.works.push(WorkLink {
                    mbid: id.into(),
                    title: "Example Work".into(),
                    credits: std::mem::take(&mut facts.credits),
                    ..Default::default()
                });
            } else {
                facts.credits[0].artist_mbid = id.into();
            }
            let mut held = Sources {
                records: vec![original.clone()],
                ..Default::default()
            };
            let reference = credit_reference(&catalog, &held.credit_links(&catalog)[0]).unwrap();
            let mut user = crate::user::UserData::default();
            user.relation_entry_in(&catalog, crate::user::LOCAL_USER, &reference, 11)
                .unwrap()
                .note = Some("Retained source credit context".into());
            held.exclude_credit_in(&catalog, reference, 12);
            let mut changed = original.clone();
            changed.fetched_at = 20;
            let Facts::Track(facts) = &mut changed.facts else {
                panic!("track facts")
            };
            if work_scope {
                facts.works[0].mbid = id.to_ascii_uppercase();
            } else {
                facts.credits[0].artist_mbid = id.to_ascii_uppercase();
            }
            held.set(changed);
            let link = &held.credit_links(&catalog)[0];
            let current = credit_reference(&catalog, link).unwrap();
            let equivalent = id == uuid;
            assert_eq!(link.excluded, equivalent, "work={work_scope}, {id}");
            assert_eq!(
                user.find_relation_in(&catalog, crate::user::LOCAL_USER, &current)
                    .is_some(),
                equivalent
            );
            original.key = "/music/1.flac".into();
            held.set(original);
            let credits = edges(&catalog, &held)
                .into_iter()
                .filter(|edge| edge.reference.kind == "credit:producer")
                .collect::<Vec<_>>();
            assert_eq!(
                credits.len(),
                if equivalent { 1 } else { 2 },
                "work={work_scope}, {id}"
            );
            assert_eq!(credits.iter().map(|edge| edge.weight).sum::<u32>(), 2);
        }
    }
}
