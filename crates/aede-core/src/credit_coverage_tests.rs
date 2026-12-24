//! Behavioural tests for credit coverage, separate from production logic.

use super::*;
use crate::model::{AudioFile, Recording, Release, ReleaseGroup, Track};
use crate::sources::{
    Confidence, CreditLink, ReleaseFacts, ReviewDecision, SourceRecord, SourceReview, TrackFacts,
    WorkLink,
};

fn catalog() -> Catalog {
    Catalog {
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/first.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/reissue.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 2,
                path: "/music/unknown.flac".into(),
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                file_id: 0,
                recording_id: 0,
                mbid: Some("11111111-1111-4111-8111-111111111111".into()),
                ..Default::default()
            },
            Track {
                id: 1,
                file_id: 1,
                recording_id: 0,
                mbid: Some("11111111-1111-4111-8111-111111111111".into()),
                ..Default::default()
            },
            Track {
                id: 2,
                file_id: 2,
                recording_id: 1,
                ..Default::default()
            },
        ],
        recordings: vec![
            Recording {
                id: 0,
                mbid: Some("11111111-1111-4111-8111-111111111111".into()),
                track_ids: vec![0, 1],
                ..Default::default()
            },
            Recording {
                id: 1,
                track_ids: vec![2],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn credit() -> CreditLink {
    CreditLink {
        relation_id: None,
        role_id: None,
        role: "composer".into(),
        direction: None,
        artist_mbid: "artist-1".into(),
        artist_name: "Writer".into(),
        credited_as: None,
        attributes: vec![],
        began: None,
        ended: None,
        over: None,
        order: None,
    }
}

#[test]
fn credit_audits_use_the_same_review_identity_as_source_navigation() {
    let id = "abcdef01-2345-4678-9abc-abcdef012345";
    for (decision, expected, confidence) in [
        (
            ReviewDecision::Rejected,
            CreditStatus::Untrusted,
            Confidence::Identified,
        ),
        (
            ReviewDecision::Accepted,
            CreditStatus::Credited,
            Confidence::matched(80),
        ),
    ] {
        let mut recordings_catalog = catalog();
        recordings_catalog.recordings[0].mbid = Some(id.into());
        let mut recording = source(
            "/music/first.flac",
            TrackFacts {
                recording: Some(id.into()),
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        );
        recording.source_id = Some(id.into());
        recording.confidence = confidence;
        let mut editions_catalog = edition_catalog();
        editions_catalog.release_groups[0].mbid = id.into();
        editions_catalog.releases[0].release_group_mbid = Some(id.into());
        let mut edition = edition_source(
            &editions_catalog,
            0,
            ReleaseFacts {
                edition_mbid: editions_catalog.releases[0].mbid.clone(),
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        );
        edition.source_id = Some(id.into());
        edition.confidence = confidence;
        for (catalog, record, is_edition) in [
            (&recordings_catalog, recording, false),
            (&editions_catalog, edition, true),
        ] {
            let mut held = Sources::default();
            held.set(record.clone());
            held.set_review(SourceReview {
                entity: record.entity(),
                source: MUSICBRAINZ.into(),
                source_id: Some(id.to_uppercase()),
                decision,
                reviewed_at: 2,
            });
            let held = crate::sources::from_json(&crate::sources::to_json(&held)).unwrap();
            assert_eq!(
                held.is_trusted(catalog, &record),
                decision == ReviewDecision::Accepted
            );
            let actual = if is_edition {
                editions(catalog, &held)[0].status
            } else {
                recordings(catalog, &held)[0].status
            };
            assert_eq!(actual, expected, "edition={is_edition}, {decision:?}");
        }
    }
}

#[test]
fn release_coverage_counts_distinct_recordings_instead_of_track_placements() {
    let mut catalog = catalog();
    catalog.releases.push(Release {
        id: 0,
        track_ids: vec![0, 1, 2],
        ..Default::default()
    });
    let coverage = release_recordings(&catalog, &Sources::default(), 0).unwrap();
    assert_eq!(coverage.total, 2);
    assert_eq!(coverage.waiting, 1);
    assert_eq!(coverage.unidentified, 1);
    assert_eq!(coverage.credited, 0);
    assert!(release_recordings(&catalog, &Sources::default(), 99).is_none());
}

fn source(path: &str, facts: TrackFacts) -> SourceRecord {
    SourceRecord {
        key: path.into(),
        source: MUSICBRAINZ.into(),
        source_id: Some("11111111-1111-4111-8111-111111111111".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Track(facts),
    }
}

#[test]
fn distinguishes_unidentified_waiting_incomplete_and_queried_empty() {
    let catalog = catalog();
    let mut held = Sources::default();
    assert_eq!(recordings(&catalog, &held)[0].status, CreditStatus::Waiting);
    assert_eq!(
        recordings(&catalog, &held)[1].status,
        CreditStatus::Unidentified
    );

    held.set(source("/music/first.flac", TrackFacts::default()));
    assert_eq!(recordings(&catalog, &held)[0].status, CreditStatus::Waiting);

    held.set(source(
        "/music/first.flac",
        TrackFacts {
            relationships_complete: true,
            ..Default::default()
        },
    ));
    assert_eq!(recordings(&catalog, &held)[0].status, CreditStatus::Empty);
}

#[test]
fn contradictory_recording_snapshots_do_not_complete_coverage_or_hide_a_valid_placement() {
    let canonical = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    let mut catalog = catalog();
    catalog.recordings[0].mbid = Some(canonical.into());
    for track in catalog
        .tracks
        .iter_mut()
        .filter(|track| track.recording_id == 0)
    {
        track.mbid = Some(canonical.into());
    }
    for decision in [
        None,
        Some(ReviewDecision::Accepted),
        Some(ReviewDecision::Rejected),
    ] {
        let mut bad = source(
            "/music/first.flac",
            TrackFacts {
                recording: Some(other.into()),
                credits: ["composer", "producer", "engineer"]
                    .into_iter()
                    .map(|role| {
                        let mut link = credit();
                        link.role = role.into();
                        link
                    })
                    .collect(),
                relationships_complete: true,
                ..Default::default()
            },
        );
        bad.source_id = Some(canonical.into());
        let mut held = Sources::default();
        held.set(bad.clone());
        if let Some(decision) = decision {
            held.set_review(SourceReview {
                entity: bad.entity(),
                source: MUSICBRAINZ.into(),
                source_id: Some(canonical.into()),
                decision,
                reviewed_at: 2,
            });
        }
        let mut loaded = crate::sources::from_json(&crate::sources::to_json(&held)).unwrap();
        let before = crate::sources::to_json(&loaded);
        let row = recordings(&catalog, &loaded)[0];
        assert_eq!(
            row.status,
            CreditStatus::Waiting,
            "contradictory selectors cannot establish a completed lookup, even after review"
        );
        assert_eq!(row.recording_credits, 0);
        assert_eq!(row.work_credits, 0);
        assert_eq!(crate::sources::to_json(&loaded), before);

        let mut valid = source(
            "/music/reissue.flac",
            TrackFacts {
                recording: Some(canonical.into()),
                credits: vec![credit()],
                relationships_complete: true,
                ..Default::default()
            },
        );
        valid.source_id = Some(canonical.into());
        loaded.set(valid);
        let row = recordings(&catalog, &loaded)[0];
        assert_eq!(row.status, CreditStatus::Credited);
        assert_eq!(
            row.recording_credits, 1,
            "a contradictory richer snapshot must not replace valid credits on another placement"
        );
        assert_eq!(
            loaded.review_for(&bad).map(|review| review.decision),
            decision
        );
    }
}

#[test]
fn a_legacy_recording_fact_without_source_id_keeps_its_identity_and_explicit_decisions() {
    let canonical = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    let mut catalog = catalog();
    catalog.recordings[0].mbid = Some(canonical.into());
    for claimed in [canonical, other] {
        for decision in [
            None,
            Some(ReviewDecision::Accepted),
            Some(ReviewDecision::Rejected),
        ] {
            let mut legacy = source(
                "/music/first.flac",
                TrackFacts {
                    recording: Some(claimed.into()),
                    credits: vec![credit()],
                    relationships_complete: true,
                    ..Default::default()
                },
            );
            legacy.source_id = None;
            let mut held = Sources::default();
            held.set(legacy.clone());
            if let Some(decision) = decision {
                held.set_review(SourceReview {
                    entity: legacy.entity(),
                    source: MUSICBRAINZ.into(),
                    source_id: None,
                    decision,
                    reviewed_at: 2,
                });
            }
            let mut document = crate::sources::to_json(&held);
            let crate::json::Json::Obj(fields) = &mut document else {
                panic!("source document object");
            };
            fields.remove("recording_review_ids_explicit");
            let loaded = crate::sources::from_json(&document).unwrap();
            if decision.is_some() {
                assert_eq!(loaded.reviews[0].source_id.as_deref(), Some(claimed));
            }
            let trusted = match decision {
                Some(ReviewDecision::Accepted) => true,
                Some(ReviewDecision::Rejected) => false,
                None => claimed == canonical,
            };
            let snapshot = &loaded.records[0];
            assert_eq!(
                loaded.is_trusted(&catalog, snapshot),
                trusted,
                "the retained recording fact remains an identity even without a source ID"
            );
            let row = recordings(&catalog, &loaded)[0];
            let completed = trusted && claimed == canonical;
            assert_eq!(
                row.status,
                if completed {
                    CreditStatus::Credited
                } else if trusted {
                    CreditStatus::Waiting
                } else {
                    CreditStatus::Untrusted
                }
            );
            assert_eq!(row.recording_credits, usize::from(completed));
            assert_eq!(
                loaded
                    .credit_links(&catalog)
                    .iter()
                    .filter(|link| link.trusted)
                    .count(),
                usize::from(trusted)
            );
        }
    }
}

#[test]
fn recording_coverage_completes_an_exact_or_verified_lookup_independently_of_acceptance() {
    let local = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let mut catalog = catalog();
    catalog.recordings[0].mbid = Some(local.into());
    for (answer, captured, status) in [
        (local.to_ascii_uppercase(), None, CreditStatus::Credited),
        (canonical.into(), None, CreditStatus::Waiting),
        (
            canonical.into(),
            Some(local.to_ascii_uppercase()),
            CreditStatus::Credited,
        ),
    ] {
        let mut record = source(
            "/music/first.flac",
            TrackFacts {
                recording: Some(answer.clone()),
                relationships_for: captured,
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        );
        record.source_id = Some(answer.clone());
        let mut held = Sources::default();
        held.set_review(SourceReview {
            entity: record.entity(),
            source: MUSICBRAINZ.into(),
            source_id: Some(answer),
            decision: ReviewDecision::Accepted,
            reviewed_at: 2,
        });
        held.set(record);
        assert!(held.credit_links(&catalog)[0].trusted);
        let coverage = recording(&catalog, &held, 0).unwrap();
        assert_eq!(coverage.status, status);
        assert_eq!(
            coverage.recording_credits,
            usize::from(status == CreditStatus::Credited)
        );
    }
}

#[test]
fn counts_direct_and_work_credits_once_across_reissues() {
    let catalog = catalog();
    let mut held = Sources::default();
    let facts = TrackFacts {
        credits: vec![credit()],
        works: vec![WorkLink {
            mbid: "work-1".into(),
            credits: vec![credit()],
            ..Default::default()
        }],
        relationships_complete: true,
        ..Default::default()
    };
    held.set(source("/music/first.flac", facts.clone()));
    held.set(source("/music/reissue.flac", facts));
    let rows = recordings(&catalog, &held);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].status, CreditStatus::Credited);
    assert_eq!(rows[0].recording_credits, 1);
    assert_eq!(rows[0].work_credits, 1);
}

#[test]
fn rejects_conflicted_evidence_but_accepts_trusted_other_placement() {
    let catalog = catalog();
    let mut held = Sources::default();
    let mut conflicting = source(
        "/music/first.flac",
        TrackFacts {
            credits: vec![credit()],
            relationships_complete: true,
            ..Default::default()
        },
    );
    conflicting.source_id = Some("other-recording".into());
    held.set(conflicting);
    assert_eq!(
        recordings(&catalog, &held)[0].status,
        CreditStatus::Untrusted
    );
    held.set(source(
        "/music/reissue.flac",
        TrackFacts {
            relationships_complete: true,
            ..Default::default()
        },
    ));
    assert_eq!(recordings(&catalog, &held)[0].status, CreditStatus::Empty);
}

fn edition_catalog() -> Catalog {
    let mut catalog = catalog();
    catalog.release_groups.push(ReleaseGroup {
        id: 0,
        mbid: "group-1".into(),
        ..Default::default()
    });
    catalog.releases = [
        Some("22222222-2222-4222-8222-222222222222"),
        Some("33333333-3333-4333-8333-333333333333"),
        None,
        Some(" "),
    ]
    .into_iter()
    .enumerate()
    .map(|(id, mbid)| Release {
        id: id as Id,
        title: format!("Edition {id}"),
        folder: format!("/music/edition-{id}"),
        mbid: mbid.map(str::to_string),
        release_group_id: Some(0),
        track_ids: if id < 3 { vec![id as Id] } else { vec![] },
        ..Default::default()
    })
    .collect();
    catalog
}

fn edition_source(catalog: &Catalog, release_id: Id, facts: ReleaseFacts) -> SourceRecord {
    SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Release, release_id)
            .unwrap()
            .key,
        source: MUSICBRAINZ.into(),
        source_id: Some("group-1".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(facts),
    }
}

#[test]
fn a_unique_former_disc_answer_remains_visible_and_current_evidence_takes_priority() {
    let catalog = edition_catalog();
    let current = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let facts = || ReleaseFacts {
        edition_mbid: catalog.releases[0].mbid.clone(),
        relationships_complete: true,
        credits: vec![credit()],
        ..Default::default()
    };
    let mut disc_one = edition_source(&catalog, 0, facts());
    disc_one.key = format!("{}/CD 1", current.key);
    let legacy = disc_one.entity();
    assert_eq!(legacy.resolve(&catalog), Some(0));
    let mut held = Sources::default();
    held.set(disc_one);
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Credited);
    assert_eq!(
        edition(&catalog, &held, 0).unwrap().status,
        CreditStatus::Credited
    );
    assert_eq!(held.edition_credit_links_for(&catalog, &current).len(), 1);
    assert_eq!(held.edition_credit_links_for(&catalog, &legacy).len(), 1);

    let mut disc_two = edition_source(&catalog, 0, facts());
    disc_two.key = format!("{}/CD 2", current.key);
    held.set(disc_two);
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Waiting);
    assert!(held.edition_credit_links(&catalog).is_empty());

    let record = edition_source(&catalog, 0, facts());
    held.set_review(SourceReview {
        entity: record.entity(),
        source: record.source.clone(),
        source_id: record.source_id.clone(),
        decision: ReviewDecision::Rejected,
        reviewed_at: 20,
    });
    held.set(record);
    assert_eq!(
        edition(&catalog, &held, 0).unwrap().status,
        CreditStatus::Untrusted
    );
    let shown = held.edition_credit_links_for(&catalog, &current);
    assert_eq!(shown.len(), 1);
    assert!(!shown[0].trusted);
}

#[test]
fn a_tagged_release_group_still_bounds_trust_without_a_group_row() {
    let mut catalog = edition_catalog();
    catalog.releases[0].release_group_mbid = Some("group-local".into());
    catalog.releases[0].release_group_id = None;
    let record = edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: catalog.releases[0].mbid.clone(),
            relationships_complete: true,
            credits: vec![credit()],
            ..Default::default()
        },
    );
    let mut held = Sources::default();
    held.set(record);
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Untrusted);
    assert!(!held.edition_credit_links(&catalog)[0].trusted);

    catalog.releases[0].release_group_mbid = Some("group-1".into());
    assert_eq!(
        edition(&catalog, &held, 0).unwrap().status,
        CreditStatus::Credited
    );
}

#[test]
fn malformed_musicbrainz_identifiers_cannot_wait_for_or_complete_credit_lookups() {
    for invalid in [
        "not-a-uuid",
        "https://musicbrainz.org/recording/11111111-1111-4111-8111-111111111111",
        "../release/11111111-1111-4111-8111-111111111111",
        "11111111-1111-4111-8111-11111111111g",
    ] {
        let mut catalog = edition_catalog();
        catalog.recordings[0].mbid = Some(invalid.into());
        catalog.releases[0].mbid = Some(invalid.into());
        let mut held = Sources::default();
        let mut record = source(
            "/music/first.flac",
            TrackFacts {
                recording: Some(invalid.into()),
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        );
        record.source_id = Some(invalid.into());
        held.set(record);
        held.set(edition_source(
            &catalog,
            0,
            ReleaseFacts {
                edition_mbid: Some(invalid.into()),
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        ));
        for evidence in [&Sources::default(), &held] {
            let recording = recordings(&catalog, evidence)[0];
            let edition = editions(&catalog, evidence)[0];
            assert_eq!(recording.status, CreditStatus::Unidentified, "{invalid}");
            assert_eq!(edition.status, CreditStatus::Unidentified, "{invalid}");
            assert_eq!(recording.recording_credits, 0);
            assert_eq!(edition.edition_credits, 0);
        }
        for kind in [EntityKind::Track, EntityKind::Release] {
            let entity = EntityRef::of(&catalog, kind, 0).unwrap();
            assert!(targeted_credits(&catalog, &entity).is_none());
        }
    }
}

#[test]
fn manual_edition_corrections_remain_counted_with_malformed_local_identifiers() {
    let mut catalog = edition_catalog();
    catalog.releases[0].mbid = Some("old-local-identifier".into());
    let mut held = Sources::default();
    let mut manual = edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: catalog.releases[0].mbid.clone(),
            credits: vec![credit()],
            ..Default::default()
        },
    );
    manual.source = "manual".into();
    manual.source_id = None;
    held.set(manual);
    let row = editions(&catalog, &held)[0];
    assert_eq!(row.status, CreditStatus::Unidentified);
    assert_eq!(row.edition_credits, 0);
    assert_eq!(row.manual_credits, 1);
    assert_eq!(held.edition_credit_links(&catalog).len(), 1);
}

#[test]
fn unusable_recording_identifiers_are_unidentified_even_with_completed_evidence() {
    let mut catalog = catalog();
    let mut held = Sources::default();
    held.set(source(
        "/music/first.flac",
        TrackFacts {
            relationships_complete: true,
            credits: vec![credit()],
            ..Default::default()
        },
    ));
    for mbid in [None, Some(""), Some(" \t ")] {
        catalog.recordings[0].mbid = mbid.map(str::to_string);
        let row = recordings(&catalog, &held)[0];
        assert_eq!(row.status, CreditStatus::Unidentified, "{mbid:?}");
        assert_eq!(row.recording_credits, 0);
        assert_eq!(row.work_credits, 0);
    }
}

#[test]
fn edition_coverage_requires_a_completed_exact_lookup_and_a_usable_local_id() {
    let catalog = edition_catalog();
    let mut held = Sources::default();
    let rows = editions(&catalog, &held);
    assert_eq!(rows[0].status, CreditStatus::Waiting);
    assert_eq!(rows[2].status, CreditStatus::Unidentified);
    assert_eq!(rows[3].status, CreditStatus::Unidentified);
    for (id, edition_mbid) in [(2, None), (3, Some(" "))] {
        held.set(edition_source(
            &catalog,
            id,
            ReleaseFacts {
                edition_mbid: edition_mbid.map(str::to_string),
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        ));
        let row = editions(&catalog, &held)[id as usize];
        assert_eq!(row.status, CreditStatus::Unidentified);
        assert_eq!(row.edition_credits, 0);
    }
    for edition_id in [None, Some(""), Some(" "), Some("other-edition")] {
        held.set(edition_source(
            &catalog,
            0,
            ReleaseFacts {
                edition_mbid: edition_id.map(str::to_string),
                relationships_complete: true,
                credits: vec![credit()],
                ..Default::default()
            },
        ));
        assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Waiting);
    }
    held.set(edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: Some("22222222-2222-4222-8222-222222222222".into()),
            ..Default::default()
        },
    ));
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Waiting);
    held.set(edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: Some("22222222-2222-4222-8222-222222222222".into()),
            relationships_complete: true,
            ..Default::default()
        },
    ));
    let mut unknown = edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: Some("33333333-3333-4333-8333-333333333333".into()),
            relationships_complete: true,
            credits: vec![credit()],
            ..Default::default()
        },
    );
    unknown.key = "unknown-local-edition".into();
    held.set(unknown);
    let rows = editions(&catalog, &held);
    assert_eq!(rows[0].status, CreditStatus::Empty);
    assert_eq!(rows[0].edition_credits, 0);
    assert_eq!(rows[1].status, CreditStatus::Waiting);
}

#[test]
fn recording_and_work_credits_do_not_fill_an_edition_or_its_reissue() {
    let catalog = edition_catalog();
    let mut held = Sources::default();
    held.set(source(
        "/music/first.flac",
        TrackFacts {
            relationships_complete: true,
            credits: vec![credit()],
            works: vec![WorkLink {
                mbid: "work-1".into(),
                credits: vec![credit()],
                ..Default::default()
            }],
            ..Default::default()
        },
    ));
    held.set(edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: Some("22222222-2222-4222-8222-222222222222".into()),
            relationships_complete: true,
            credits: vec![credit()],
            ..Default::default()
        },
    ));
    let rows = editions(&catalog, &held);
    assert_eq!(rows[0].status, CreditStatus::Credited);
    assert_eq!(rows[0].edition_credits, 1);
    assert_eq!(rows[1].status, CreditStatus::Waiting);
    assert_eq!(rows[1].edition_credits, 0);
    let recording = recordings(&catalog, &held)[0];
    assert_eq!(recording.recording_credits, 1);
    assert_eq!(recording.work_credits, 1);
}

#[test]
fn edition_reviews_remain_bound_to_the_exact_claim_without_widening_its_scope() {
    let catalog = edition_catalog();
    let mut held = Sources::default();
    let mut record = edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: Some("22222222-2222-4222-8222-222222222222".into()),
            relationships_complete: true,
            credits: vec![credit()],
            ..Default::default()
        },
    );
    record.confidence = Confidence::matched(80);
    held.set(record.clone());
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Untrusted);
    for (decision, status) in [
        (ReviewDecision::Rejected, CreditStatus::Untrusted),
        (ReviewDecision::Accepted, CreditStatus::Credited),
    ] {
        held.set_review(SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision,
            reviewed_at: 2,
        });
        assert_eq!(editions(&catalog, &held)[0].status, status);
    }
    record.source_id = Some("other-group".into());
    held.set(record.clone());
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Untrusted);
    held.set_review(SourceReview {
        entity: record.entity(),
        source: record.source.clone(),
        source_id: record.source_id.clone(),
        decision: ReviewDecision::Accepted,
        reviewed_at: 3,
    });
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Credited);
    let Facts::Release(facts) = &mut record.facts else {
        panic!("release");
    };
    facts.edition_mbid = Some("33333333-3333-4333-8333-333333333333".into());
    held.set(record);
    assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Waiting);
    assert_eq!(editions(&catalog, &held)[1].status, CreditStatus::Waiting);
}

#[test]
fn manual_edition_corrections_are_visible_without_fabricating_a_completed_lookup() {
    let catalog = edition_catalog();
    let mut held = Sources::default();
    for id in [0, 2] {
        let mut manual = edition_source(
            &catalog,
            id,
            ReleaseFacts {
                credits: vec![credit()],
                ..Default::default()
            },
        );
        manual.source = "manual".into();
        manual.source_id = None;
        held.set(manual);
    }
    let rows = editions(&catalog, &held);
    assert_eq!(rows[0].status, CreditStatus::Waiting);
    assert_eq!(rows[0].manual_credits, 1);
    assert_eq!(rows[2].status, CreditStatus::Unidentified);
    assert_eq!(rows[2].manual_credits, 1);
    assert_eq!(rows[0].edition_credits, 0);
    assert_eq!(rows[1].manual_credits, 0);
    for (decision, expected) in [(ReviewDecision::Rejected, 0), (ReviewDecision::Accepted, 1)] {
        held.set_review(SourceReview {
            entity: EntityRef::of(&catalog, EntityKind::Release, 0).unwrap(),
            source: "manual".into(),
            source_id: None,
            decision,
            reviewed_at: 2,
        });
        assert_eq!(editions(&catalog, &held)[0].manual_credits, expected);
        assert_eq!(editions(&catalog, &held)[0].status, CreditStatus::Waiting);
    }
    let mut scoped = edition_source(
        &catalog,
        0,
        ReleaseFacts {
            edition_mbid: Some("33333333-3333-4333-8333-333333333333".into()),
            credits: vec![credit()],
            ..Default::default()
        },
    );
    scoped.source = "manual".into();
    scoped.source_id = None;
    held.set(scoped);
    assert_eq!(editions(&catalog, &held)[0].manual_credits, 0);
}

#[test]
fn edition_coverage_accepts_exact_fallbacks_without_confusing_group_identifiers() {
    let catalog = Catalog {
        releases: vec![Release {
            id: 0,
            key: "example artist|example album|/music/example".into(),
            title: "Example Album".into(),
            mbid: Some("44444444-4444-4444-8444-444444444444".into()),
            release_group_mbid: Some("group-local".into()),
            release_group_id: Some(0),
            ..Default::default()
        }],
        release_groups: vec![ReleaseGroup {
            id: 0,
            mbid: "group-local".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    for (name, response, expected) in [
        (
            "exact group and edition",
            r#"{"id":"44444444-4444-4444-8444-444444444444","release-group":{"id":"group-local"}}"#,
            CreditStatus::Credited,
        ),
        (
            "exact edition fallback",
            r#"{"id":"44444444-4444-4444-8444-444444444444"}"#,
            CreditStatus::Credited,
        ),
        (
            "different group",
            r#"{"id":"44444444-4444-4444-8444-444444444444","release-group":{"id":"group-other"}}"#,
            CreditStatus::Untrusted,
        ),
        (
            "different edition fallback",
            r#"{"id":"55555555-5555-4555-8555-555555555555"}"#,
            CreditStatus::Waiting,
        ),
    ] {
        let mut answer = crate::json::parse(response).unwrap();
        answer.set("relations", crate::json::parse(r#"[{"type":"producer","target-type":"artist","artist":{"id":"producer-id","name":"Example Producer"}}]"#).unwrap());
        let candidate = crate::musicbrainz::release(&answer).unwrap();
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: entity.key.clone(),
            source: MUSICBRAINZ.into(),
            source_id: Some(candidate.mbid),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Release(candidate.facts),
        });
        let before = crate::sources::to_json(&held);
        let row = editions(&catalog, &held)[0];
        assert_eq!(row.status, expected, "{name}");
        assert_eq!(
            row.edition_credits,
            usize::from(expected == CreditStatus::Credited),
            "{name}"
        );
        assert_eq!(row.manual_credits, 0, "{name}");
        let links = held.edition_credit_links(&catalog);
        assert_eq!(
            links.len(),
            usize::from(expected != CreditStatus::Waiting),
            "{name}"
        );
        if let Some(link) = links.first() {
            assert_eq!(link.trusted, expected == CreditStatus::Credited, "{name}");
        }
        assert_eq!(
            crate::sources::to_json(&held),
            before,
            "{name}: reads retain the claims"
        );
    }
}
