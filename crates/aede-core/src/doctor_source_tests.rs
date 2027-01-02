//! Tests for [`super`], split out of `doctor.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model::EntityKind;
use crate::sources::{
    ArtistFacts, Confidence, Facts, LabelFacts, ReleaseFacts, ReviewDecision, SourceRecord,
    Sources, TrackFacts,
};
use crate::user::EntityRef;

/// A one-album catalog whose tags say what is given.
fn catalog_with(label: &str, date: &str) -> Catalog {
    use crate::model::builder::{ScannedFile, build};
    use crate::tags::RawTags;
    let mut tags = RawTags::default();
    tags.insert("artist", "Miles Davis");
    tags.insert("albumartist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    tags.insert("title", "So What");
    tags.insert("tracknumber", "1");
    tags.insert("label", label);
    tags.insert("date", date);
    build(
        vec![ScannedFile {
            path: "/music/Miles/Kind of Blue/01.flac".to_string(),
            size: 10,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    )
}

fn said(catalog: &Catalog, facts: ReleaseFacts) -> Sources {
    let entity = EntityRef::of(catalog, EntityKind::Release, 0).expect("a release");
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: entity.key,
        source: "musicbrainz".to_string(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(facts),
    });
    sources
}

#[test]
fn a_source_contradicting_a_tag_is_reported_and_not_resolved() {
    let catalog = catalog_with("Columbia", "1959");
    let sources = said(
        &catalog,
        ReleaseFacts {
            label: Some("Blue Note".to_string()),
            ..Default::default()
        },
    );
    let issues = diagnose(&catalog, &sources);
    let found: Vec<&Issue> = issues
        .iter()
        .filter(|i| i.kind == IssueKind::SourceDisagrees)
        .collect();
    assert_eq!(found.len(), 1, "issues: {issues:?}");

    // Both sides are named, because which of the two is right is not
    // something this program can decide.
    assert!(found[0].detail.contains("Blue Note"), "{}", found[0].detail);
    assert!(found[0].detail.contains("Columbia"), "{}", found[0].detail);
    assert!(
        found[0].detail.contains("musicbrainz"),
        "and who says so: {}",
        found[0].detail
    );
    // Information, not a defect: a tag may be wrong and so may a source.
    assert_eq!(found[0].severity(), Severity::Info);
}

#[test]
fn any_retained_edition_label_can_agree_with_a_source() {
    let mut catalog = catalog_with("Columbia", "1959");
    catalog.labels.push(model::Label {
        id: 1,
        name: "CBS / Sony".into(),
        key: "cbs sony".into(),
        mbid: None,
    });
    catalog.releases[0].label_ids.push(1);

    for (name, disagreement) in [("CBS / Sony", false), ("CBS", true), ("Blue Note", true)] {
        let sources = said(
            &catalog,
            ReleaseFacts {
                label: Some(name.into()),
                ..Default::default()
            },
        );
        let issues = diagnose(&catalog, &sources);
        let issue = issues
            .iter()
            .find(|issue| issue.kind == IssueKind::SourceDisagrees);
        assert_eq!(issue.is_some(), disagreement, "{name}: {issues:?}");
        if let Some(issue) = issue {
            assert!(
                issue.detail.contains("Columbia, CBS / Sony"),
                "{}",
                issue.detail
            );
        }
    }
}

#[test]
fn release_type_evidence_comes_from_a_tagged_track_in_its_own_edition() {
    use crate::data_image::{Entry, Metadata};
    use crate::model::{ScannedFile, build};
    use crate::release_types::{ReleaseCategory, categories_for_releases};
    use crate::tags::RawTags;

    let base = catalog_with("Columbia", "1959");
    let first = RawTags {
        fields: base.files[0].tags.clone(),
        ..Default::default()
    };
    let mut second = first.clone();
    second.fields.insert("tracknumber".into(), vec!["2".into()]);
    second.insert("releasetype", "EP");
    let source_file = |path: &str, tags| ScannedFile {
        path: path.into(),
        size: 10,
        mtime: 1,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let first_path = "/music/edition/first.flac";
    let second_path = "/music/edition/second.flac";
    let image_path = "/music/edition/disc.iso";
    let image = RawTags {
        fields: std::collections::BTreeMap::from([("releasetype".into(), vec!["Album".into()])]),
        data_image: Some(Metadata {
            filesystem: "iso9660".into(),
            entries: [first.clone(), second.clone()]
                .into_iter()
                .enumerate()
                .map(|(i, tags)| Entry {
                    path: format!("{}.flac", i + 1),
                    size: 5,
                    tags,
                    cue: None,
                    chapter: None,
                })
                .collect(),
        }),
        ..Default::default()
    };

    for (files, evidence_path) in [
        (
            vec![
                source_file(first_path, first),
                source_file(second_path, second),
            ],
            second_path,
        ),
        (vec![source_file(image_path, image)], image_path),
    ] {
        let catalog = build(files, base.roots.clone(), 1, &[]);
        assert_eq!(catalog.releases.len(), 1);
        for (primary, disagreement) in [("Album", true), ("EP", false)] {
            let sources = said(
                &catalog,
                ReleaseFacts {
                    primary_type: Some(primary.into()),
                    ..Default::default()
                },
            );
            let issues = diagnose(&catalog, &sources);
            let issue = issues
                .iter()
                .find(|issue| issue.kind == IssueKind::SourceDisagrees);
            assert_eq!(issue.is_some(), disagreement, "{primary}: {issues:?}");
            if let Some(issue) = issue {
                assert!(issue.detail.contains("the tags say \"EP\""));
                assert_eq!(issue.files, [evidence_path]);
            }
        }
        let categories = categories_for_releases(&catalog, &Sources::default(), &[0]);
        assert_eq!(categories[&0], ReleaseCategory::Ep);
    }
}

#[test]
fn m1_coverage_audit_incomplete_credit_advice_distinguishes_local_identity_from_trust() {
    use crate::model::builder::{ScannedFile, build};
    use crate::sources::SourceReview;
    use crate::tags::RawTags;

    let recording = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let mut advice = Vec::new();
    for provider in [crate::sources::MUSICBRAINZ, crate::acoustid::SOURCE] {
        for local in [None, Some("not-a-recording-id"), Some(recording)] {
            for accepted in [false, true] {
                let base = catalog_with("Columbia", "1959");
                let file = &base.files[0];
                let mut tags = RawTags {
                    fields: file.tags.clone(),
                    properties: file.properties.clone(),
                    ..Default::default()
                };
                if let Some(local) = local {
                    tags.insert("musicbrainz_recordingid", local);
                }
                let catalog = build(
                    vec![ScannedFile {
                        path: file.path.clone(),
                        size: file.size,
                        mtime: file.mtime,
                        tags,
                        folder_cover: None,
                        sidecar: None,
                        integrity: None,
                        fingerprint: None,
                    }],
                    base.roots,
                    1,
                    &[],
                );
                let entity = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
                let mut held = Sources::default();
                held.set(SourceRecord {
                    key: entity.key.clone(),
                    source: provider.into(),
                    source_id: Some(recording.into()),
                    fetched_at: 1,
                    confidence: Confidence::matched(96),
                    facts: Facts::Track(TrackFacts {
                        recording: Some(recording.into()),
                        relationships_complete: false,
                        ..Default::default()
                    }),
                });
                if accepted {
                    held.set_review(SourceReview {
                        entity: entity.clone(),
                        source: provider.into(),
                        source_id: Some(recording.into()),
                        decision: ReviewDecision::Accepted,
                        reviewed_at: 2,
                    });
                }
                let local_usable = local == Some(recording);
                assert_eq!(
                    crate::credit_coverage::targeted_credits(&catalog, &entity).is_some(),
                    local_usable,
                    "a source observation cannot create a local credit lookup selector"
                );
                assert_eq!(
                    crate::credit_coverage::recordings(&catalog, &held)[0].status,
                    if local_usable {
                        crate::credit_coverage::CreditStatus::Waiting
                    } else {
                        crate::credit_coverage::CreditStatus::Unidentified
                    }
                );
                let before_sources = crate::sources::to_json(&held);
                let before_catalog = crate::store::to_json(&catalog);
                let issues = diagnose(&catalog, &held);
                let incomplete: Vec<_> = issues
                    .iter()
                    .filter(|issue| issue.kind == IssueKind::IncompleteSourceCredits)
                    .collect();
                assert_eq!(
                    incomplete.len(),
                    usize::from(accepted),
                    "{provider}, local={local:?}"
                );
                if let Some(issue) = incomplete.first() {
                    assert_eq!(issue.files, [catalog.files[0].path.clone()]);
                    advice.push((provider, local, issue.detail.clone()));
                }
                assert_eq!(crate::sources::to_json(&held), before_sources);
                assert_eq!(crate::store::to_json(&catalog), before_catalog);
            }
        }
    }
    assert!(
        advice
            .iter()
            .all(|(_, _, detail)| detail.contains("aede credits")
                && !detail.contains("aede fetch --credits")),
        "doctor must retain the incomplete evidence diagnostic while directing the reader to distinguish unidentified recordings from fetchable waiting lookups: {advice:?}"
    );
}

#[test]
fn an_approximate_identity_is_reviewed_before_incomplete_credits_are_trusted() {
    let catalog = catalog_with("Columbia", "1959");
    let entity = EntityRef::of(&catalog, EntityKind::Track, 0).expect("a track");
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: entity.key,
        source: "musicbrainz".to_string(),
        source_id: Some("possible-recording".to_string()),
        fetched_at: 1,
        confidence: Confidence::matched(96),
        facts: Facts::Track(TrackFacts {
            recording: Some("possible-recording".to_string()),
            relationships_complete: false,
            ..Default::default()
        }),
    });

    let issues = diagnose(&catalog, &sources);
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::SourceNeedsReview)
    );
    assert!(
        !issues
            .iter()
            .any(|issue| issue.kind == IssueKind::IncompleteSourceCredits),
        "untrusted evidence must not claim that a graph relationship is incomplete"
    );

    let id = sources.review_items(&catalog)[0].id.clone();
    sources
        .decide(&catalog, &id, ReviewDecision::Accepted, 2)
        .expect("accepted");
    let issues = diagnose(&catalog, &sources);
    assert!(
        !issues
            .iter()
            .any(|issue| issue.kind == IssueKind::SourceNeedsReview)
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::IncompleteSourceCredits)
    );
}

#[test]
fn a_completed_recording_on_another_placement_clears_the_incomplete_credit_diagnostic() {
    use crate::model::{ScannedFile, build};
    use crate::sources::{MUSICBRAINZ, SourceReview};
    use crate::tags::RawTags;

    let local = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let catalog = build(
        ["first", "reissue"]
            .into_iter()
            .map(|album| {
                let mut tags = RawTags::default();
                for (key, value) in [
                    ("artist", "Example Artist"),
                    ("albumartist", "Example Artist"),
                    ("album", album),
                    ("title", "Example Recording"),
                    ("musicbrainz_trackid", local),
                ] {
                    tags.insert(key, value);
                }
                ScannedFile {
                    path: format!("/music/{album}/track.flac"),
                    size: 10,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    );
    assert_eq!(catalog.recordings.len(), 1);
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: catalog.files[0].path.clone(),
        source: MUSICBRAINZ.into(),
        source_id: Some(local.into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Track(TrackFacts {
            recording: Some(local.into()),
            ..Default::default()
        }),
    });
    assert!(
        diagnose(&catalog, &sources)
            .iter()
            .any(|issue| { issue.kind == IssueKind::IncompleteSourceCredits })
    );
    sources.set(SourceRecord {
        key: catalog.files[1].path.clone(),
        ..sources.records[0].clone()
    });
    let issues = diagnose(&catalog, &sources);
    let issue = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::IncompleteSourceCredits)
        .unwrap();
    assert!(issue.detail.starts_with("1 recording is"));
    assert_eq!(
        issue.files,
        ["/music/first/track.flac", "/music/reissue/track.flac"]
    );

    for (id, recording, complete, confidence, review, incomplete) in [
        (local, local, true, Confidence::Identified, None, false),
        (
            canonical,
            canonical,
            true,
            Confidence::Identified,
            None,
            false,
        ),
        (canonical, local, true, Confidence::Identified, None, true),
        (local, local, false, Confidence::Identified, None, true),
        (local, local, true, Confidence::matched(95), None, true),
        (
            local,
            local,
            true,
            Confidence::matched(95),
            Some(ReviewDecision::Accepted),
            false,
        ),
        (
            local,
            local,
            true,
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            true,
        ),
    ] {
        let mut held = sources.clone();
        let record = SourceRecord {
            key: catalog.files[1].path.clone(),
            source: MUSICBRAINZ.into(),
            source_id: Some(id.into()),
            fetched_at: 2,
            confidence,
            facts: Facts::Track(TrackFacts {
                recording: Some(recording.into()),
                relationships_for: Some(local.into()),
                relationships_complete: complete,
                ..Default::default()
            }),
        };
        if let Some(decision) = review {
            held.set_review(SourceReview {
                entity: record.entity(),
                source: MUSICBRAINZ.into(),
                source_id: record.source_id.clone(),
                decision,
                reviewed_at: 3,
            });
        }
        held.set(record);
        let snapshot = crate::sources::to_json(&held);
        let mut held = crate::sources::from_json(&snapshot).expect("readable cache");
        for reverse in [false, true] {
            if reverse {
                held.records.reverse();
            }
            let issues = diagnose(&catalog, &held);
            assert_eq!(
                issues
                    .iter()
                    .any(|issue| issue.kind == IssueKind::IncompleteSourceCredits),
                incomplete,
                "id={id}, recording={recording}, complete={complete}, confidence={confidence:?}, review={review:?}, reverse={reverse}"
            );
        }
    }
}

#[test]
fn an_exact_identity_conflict_points_to_the_review_command() {
    let mut catalog = catalog_with("Columbia", "1959");
    catalog.labels[0].mbid = Some("local-label".to_string());
    let entity = EntityRef::of(&catalog, EntityKind::Label, 0).expect("a label");
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: entity.key,
        source: "musicbrainz".to_string(),
        source_id: Some("other-label".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts::default()),
    });
    let issues = diagnose(&catalog, &sources);
    let issue = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::SourceIdentityConflict)
        .expect("identity conflict");
    assert!(issue.detail.contains("aede review --accept="));
    assert!(issue.detail.contains("local-label"));
    assert!(issue.detail.contains("other-label"));
}

#[test]
fn two_trusted_sources_contradicting_each_other_are_reported() {
    let catalog = catalog_with("Columbia", "1959");
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).expect("a release");
    let mut sources = Sources::default();
    for (source, label) in [("musicbrainz", "Columbia"), ("discogs", "CBS")] {
        sources.set(SourceRecord {
            key: entity.key.clone(),
            source: source.to_string(),
            source_id: None,
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Release(ReleaseFacts {
                label: Some(label.to_string()),
                ..Default::default()
            }),
        });
    }
    let issues = diagnose(&catalog, &sources);
    let issue = issues
        .iter()
        .find(|issue| issue.kind == IssueKind::SourcesDisagree)
        .expect("source-to-source disagreement");
    assert!(issue.detail.contains("Columbia"));
    assert!(issue.detail.contains("CBS"));
}

#[test]
fn release_disagreements_use_the_current_or_sole_legacy_answer_per_provider() {
    let catalog = catalog_with("Columbia", "1959");
    let edition = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let legacy_key = format!("{}/Disc 1", edition.key);
    assert_eq!(
        EntityRef::new(EntityKind::Release, &legacy_key).resolve(&catalog),
        Some(0)
    );
    let claim = |key: &str, source: &str, label: &str| SourceRecord {
        key: key.into(),
        source: source.into(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            label: Some(label.into()),
            ..Default::default()
        }),
    };
    let disagreements = |sources: &Sources| {
        diagnose(&catalog, sources)
            .into_iter()
            .filter(|issue| {
                matches!(
                    issue.kind,
                    IssueKind::SourceDisagrees | IssueKind::SourcesDisagree
                )
            })
            .collect::<Vec<_>>()
    };
    let mut sources = Sources::default();
    sources.set(claim(&legacy_key, "musicbrainz", "CBS"));
    sources.set(claim(&edition.key, "discogs", "Columbia"));
    let issues = disagreements(&sources);
    assert_eq!(issues.len(), 2, "{issues:?}");
    for kind in [IssueKind::SourceDisagrees, IssueKind::SourcesDisagree] {
        let issue = issues.iter().find(|issue| issue.kind == kind).unwrap();
        assert!(issue.detail.contains("CBS") && issue.detail.contains("Columbia"));
        assert_eq!(issue.files, ["/music/Miles/Kind of Blue/01.flac"]);
    }

    // Two former folders cannot decide which snapshot speaks for the edition.
    let other_legacy_key = format!("{}/Disc 2", edition.key);
    sources.set(claim(&other_legacy_key, "musicbrainz", "Blue Note"));
    assert!(disagreements(&sources).is_empty());

    sources.set(claim(&edition.key, "musicbrainz", "Columbia"));
    assert!(disagreements(&sources).is_empty());

    // A current answer remains authoritative regardless of insertion order.
    let mut reordered = Sources::default();
    reordered.set(claim(&edition.key, "musicbrainz", "Columbia"));
    reordered.set(claim(&legacy_key, "musicbrainz", "CBS"));
    reordered.set(claim(&edition.key, "discogs", "Columbia"));
    assert!(disagreements(&reordered).is_empty());

    // A pending current answer cannot revive a superseded trusted observation.
    let mut pending = claim(&edition.key, "musicbrainz", "Blue Note");
    pending.confidence = Confidence::matched(90);
    reordered.set(pending);
    assert!(disagreements(&reordered).is_empty());
}

#[test]
fn detached_release_answers_are_still_compared_with_each_other() {
    let catalog = catalog_with("Columbia", "1959");
    let key = "another artist|another album|/offline/album";
    let entity = EntityRef::new(EntityKind::Release, key);
    assert!(entity.resolve(&catalog).is_none());
    let mut sources = Sources::default();
    for (provider, label) in [("musicbrainz", "CBS"), ("discogs", "Blue Note")] {
        sources.set(SourceRecord {
            key: key.into(),
            source: provider.into(),
            source_id: None,
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Release(ReleaseFacts {
                label: Some(label.into()),
                ..Default::default()
            }),
        });
    }
    let found: Vec<_> = diagnose(&catalog, &sources)
        .into_iter()
        .filter(|issue| issue.kind == IssueKind::SourcesDisagree)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].detail.contains(key));
    assert!(found[0].files.is_empty());
}

#[test]
fn recording_disagreements_compare_identifiers_instead_of_names() {
    let catalog = catalog_with("Columbia", "1959");
    let entity = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    for (left, right, differs) in [
        (
            Some("abcdefab-cdef-4abc-8def-abcdefabcdef"),
            Some("ABCDEFAB-CDEF-4ABC-8DEF-ABCDEFABCDEF"),
            false,
        ),
        (Some("legacy-a"), Some("legacy-a"), false),
        (Some("legacy-a"), Some("LEGACY-A"), true),
        (Some("legacy-a"), Some("legacy a"), true),
        (Some("legacy-a"), Some(" "), false),
        (Some("legacy-a"), None, false),
    ] {
        let mut sources = Sources::default();
        for (provider, recording) in [("musicbrainz", left), ("other", right)] {
            sources.set(SourceRecord {
                key: entity.key.clone(),
                source: provider.into(),
                source_id: None,
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Track(TrackFacts {
                    recording: recording.map(str::to_string),
                    ..Default::default()
                }),
            });
        }
        assert_eq!(
            diagnose(&catalog, &sources)
                .iter()
                .any(|issue| issue.kind == IssueKind::SourcesDisagree
                    && issue.detail.contains("says recording")),
            differs,
            "{left:?}, {right:?}"
        );
    }
}

#[test]
fn artist_claims_under_an_mbid_alias_are_compared_with_the_local_name() {
    let mut catalog = catalog_with("Columbia", "1959");
    let uuid = "acdd7f1e-cb5e-44cf-ac24-9745f65c8882";
    let entity = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    catalog.artists[0].mbid = Some(uuid.into());
    let claim = |key: String, source: &str, area: &str| SourceRecord {
        key,
        source: source.into(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            area: Some(area.into()),
            ..Default::default()
        }),
    };
    let alias = format!("mbid:{}", uuid.to_ascii_uppercase());
    assert_eq!(
        EntityRef::new(EntityKind::Artist, alias.as_str()).resolve(&catalog),
        Some(0)
    );
    for (provider, expected) in [("manual", 1), ("musicbrainz", 0)] {
        let mut sources = Sources::default();
        sources.set(claim(entity.key.clone(), "musicbrainz", "France"));
        sources.set(claim(alias.clone(), provider, "Belgium"));
        let found: Vec<_> = diagnose(&catalog, &sources)
            .into_iter()
            .filter(|issue| issue.kind == IssueKind::SourcesDisagree)
            .collect();
        assert_eq!(found.len(), expected, "{provider}: {found:?}");
        if let Some(issue) = found.first() {
            assert!(issue.detail.contains("France") && issue.detail.contains("Belgium"));
            assert_eq!(issue.files, ["/music/Miles/Kind of Blue/01.flac"]);
        }
    }
}

#[test]
fn artists_lifetime_dates_compare_at_their_shared_precision() {
    let catalog = catalog_with("Columbia", "1959");
    let artist = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    for (began, ended, expected) in [
        ("1960-05-17", "1990-08-03", 0),
        ("1961-05-17", "1990-07-03", 2),
    ] {
        let mut sources = Sources::default();
        for (source, began, ended) in [("musicbrainz", "1960", "1990-08"), ("manual", began, ended)]
        {
            sources.set(SourceRecord {
                key: artist.key.clone(),
                source: source.into(),
                source_id: None,
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Artist(ArtistFacts {
                    began: Some(began.into()),
                    ended: Some(ended.into()),
                    ..Default::default()
                }),
            });
        }
        let issues = diagnose(&catalog, &sources);
        assert_eq!(
            issues
                .iter()
                .filter(|issue| issue.kind == IssueKind::SourcesDisagree)
                .count(),
            expected,
            "{issues:?}"
        );
    }
}

#[test]
fn track_source_credits_compare_complete_artist_names() {
    let catalog = catalog_with("Columbia", "1959");
    let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    for (local, expected) in [(&["AC"][..], 1), (&["ac/dc", "Guest"], 0), (&[" "], 0)] {
        let mut sources = Sources::default();
        for (source, artists) in [("musicbrainz", &["AC/DC"][..]), ("manual", local)] {
            sources.set(SourceRecord {
                key: track.key.clone(),
                source: source.into(),
                source_id: None,
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Track(TrackFacts {
                    artists: artists.iter().map(|name| (*name).into()).collect(),
                    ..Default::default()
                }),
            });
        }
        let found: Vec<_> = diagnose(&catalog, &sources)
            .into_iter()
            .filter(|issue| issue.kind == IssueKind::SourcesDisagree)
            .collect();
        assert_eq!(found.len(), expected, "{local:?}: {found:?}");
        if let Some(issue) = found.first() {
            assert!(issue.detail.contains("\"AC/DC\"") && issue.detail.contains("\"AC\""));
        }
    }
}

#[test]
fn different_symbol_labels_remain_disagreements_in_doctor() {
    let catalog = catalog_with("!!!", "1959");
    let mut sources = said(
        &catalog,
        ReleaseFacts {
            label: Some("!!!".into()),
            ..Default::default()
        },
    );
    let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    sources.set(SourceRecord {
        key: entity.key,
        source: "discogs".into(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            label: Some("???".into()),
            ..Default::default()
        }),
    });
    let issues = diagnose(&catalog, &sources);
    for kind in [IssueKind::SourceDisagrees, IssueKind::SourcesDisagree] {
        let mut found = issues.iter().filter(|issue| issue.kind == kind);
        let issue = found.next().expect("the two label names disagree");
        assert!(issue.detail.contains("!!!") && issue.detail.contains("???"));
        assert!(found.next().is_none());
    }
}

#[test]
fn a_year_against_a_full_date_is_not_reported() {
    // The false alarm that would otherwise land on nearly every album of a
    // library the first time anything is fetched.
    let catalog = catalog_with("Columbia", "1959");
    let sources = said(
        &catalog,
        ReleaseFacts {
            first_released: Some("1959-08-17".to_string()),
            label: Some("Columbia".to_string()),
            ..Default::default()
        },
    );
    let issues = diagnose(&catalog, &sources);
    assert!(
        !issues.iter().any(|i| i.kind == IssueKind::SourceDisagrees),
        "agreement at two precisions is agreement: {issues:?}"
    );
}

#[test]
fn compact_release_dates_compare_at_their_shared_precision() {
    for (tag, external, disagrees) in [
        ("195908", "1959-08-17", false),
        ("19590817", "1959-08-17", false),
        ("1959-08-17", "195908", false),
        ("19590817", "1959-08-18", true),
        ("195908", "1959-09-17", true),
        ("195917", "1959-12-17", true),
    ] {
        let catalog = catalog_with("Columbia", tag);
        let sources = said(
            &catalog,
            ReleaseFacts {
                first_released: Some(external.into()),
                ..Default::default()
            },
        );
        let issues = diagnose(&catalog, &sources);
        let issue = issues
            .iter()
            .find(|issue| issue.kind == IssueKind::SourceDisagrees);
        assert_eq!(issue.is_some(), disagrees, "{tag} / {external}: {issues:?}");
        if let Some(issue) = issue {
            assert!(issue.detail.contains(&format!("the tags say \"{tag}\"")));
        }
    }
}

#[test]
fn a_release_date_disagreement_points_to_the_file_with_that_date() {
    use crate::model::{ScannedFile, build};
    use crate::tags::RawTags;

    let base = catalog_with("Columbia", "1959");
    let first = "/music/edition/first.flac";
    let dated = "/music/edition/second.flac";
    let files = [(first, "1", "1962"), (dated, "2", "1959")]
        .into_iter()
        .map(|(path, index, date)| {
            let mut tags = RawTags {
                fields: base.files[0].tags.clone(),
                ..Default::default()
            };
            tags.fields.insert("date".into(), vec![date.into()]);
            tags.fields.insert("tracknumber".into(), vec![index.into()]);
            ScannedFile {
                path: path.into(),
                size: 10,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let mut catalog = build(files, base.roots.clone(), 1, &[]);
    let sources = said(
        &catalog,
        ReleaseFacts {
            first_released: Some("1962".into()),
            ..Default::default()
        },
    );
    assert_eq!(catalog.releases[0].date.as_deref(), Some("1959"));
    let diagnostics = |catalog: &Catalog| {
        diagnose(catalog, &sources)
            .into_iter()
            .find(|issue| issue.kind == IssueKind::SourceDisagrees)
            .unwrap()
    };
    assert_eq!(diagnostics(&catalog).files, [dated]);

    catalog.releases[0].date = Some("1958".into());
    assert!(diagnostics(&catalog).files.is_empty());
}

#[test]
fn a_field_the_tags_are_silent_about_is_not_a_disagreement() {
    // The source adds something rather than contradicting anything, and a
    // report that could not tell the two apart would be unreadable.
    let catalog = catalog_with("Columbia", "1959");
    let sources = said(
        &catalog,
        ReleaseFacts {
            primary_type: Some("Album".to_string()),
            ..Default::default()
        },
    );
    let issues = diagnose(&catalog, &sources);
    assert!(
        !issues.iter().any(|i| i.kind == IssueKind::SourceDisagrees),
        "no RELEASETYPE tag to disagree with: {issues:?}"
    );
}

#[test]
fn nothing_is_said_about_a_release_this_catalog_does_not_hold() {
    // A record waiting for its album to be scanned is not a defect, and
    // `doctor` reporting it would make an empty library look broken.
    let catalog = catalog_with("Columbia", "1959");
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: "somebody|an album nobody scanned|/elsewhere".to_string(),
        source: "musicbrainz".to_string(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            label: Some("Blue Note".to_string()),
            ..Default::default()
        }),
    });
    let issues = diagnose(&catalog, &sources);
    assert!(
        !issues.iter().any(|i| i.kind == IssueKind::SourceDisagrees),
        "issues: {issues:?}"
    );
}
