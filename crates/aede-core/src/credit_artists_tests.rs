use super::*;
use crate::model::{Artist, EntityKind};

#[test]
fn m1_resolution_audit_verified_artist_aliases_remain_local_after_canonical_retag() {
    use crate::model;
    use crate::sources::{ArtistFacts, Confidence, SourceRecord, SourceReview, TrackFacts};

    let alias = "aaaaaaaa-1111-4111-8111-111111111111";
    let canonical = "bbbbbbbb-2222-4222-8222-222222222222";
    let unrelated = "cccccccc-3333-4333-8333-333333333333";
    let recording = "dddddddd-4444-4444-8444-444444444444";
    let make_catalog = |tag: &str, collision| {
        let files = vec![model::tests::track(
            "/music/a.flac",
            &[
                ("artist", "Example Player"),
                ("title", "Example Song"),
                ("musicbrainz_artistid", tag),
                ("musicbrainz_recordingid", recording),
            ],
            60_000,
        )];
        let mut catalog = model::build(files, vec!["/music".into()], 1, &[]);
        if collision {
            // Older catalogues can retain separate local rows for this identity.
            catalog.artists.push(Artist {
                id: catalog.artists.len() as crate::model::Id,
                name: "Another Player".into(),
                key: "another player".into(),
                mbid: Some(alias.into()),
                ..Default::default()
            });
        }
        catalog
    };
    let credit = |mbid: &str| CreditLink {
        relation_id: None,
        role_id: None,
        role: "producer".into(),
        direction: None,
        artist_mbid: mbid.into(),
        artist_name: "Example Player".into(),
        credited_as: None,
        attributes: vec![],
        began: None,
        ended: None,
        over: None,
        order: None,
    };
    for (mode, confidence, decision, captured, trusted) in [
        (
            "identified",
            Confidence::Identified,
            None,
            Some(alias),
            true,
        ),
        (
            "accepted",
            Confidence::Matched(90),
            Some(ReviewDecision::Accepted),
            Some(alias),
            true,
        ),
        ("pending", Confidence::Matched(90), None, Some(alias), false),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            Some(alias),
            false,
        ),
        ("no alias", Confidence::Identified, None, None, false),
        (
            "legacy alias",
            Confidence::Identified,
            None,
            Some("legacy-artist"),
            false,
        ),
    ] {
        for collision in [false, true] {
            for tag in [alias, canonical, unrelated] {
                let catalog = make_catalog(tag, collision);
                let artist = catalog
                    .artists
                    .iter()
                    .find(|artist| artist.key == "example player")
                    .unwrap();
                let entity =
                    crate::user::EntityRef::of(&catalog, EntityKind::Artist, artist.id).unwrap();
                let identity = SourceRecord {
                    key: entity.key.clone(),
                    source: MUSICBRAINZ.into(),
                    source_id: Some(canonical.into()),
                    fetched_at: 1,
                    confidence,
                    facts: Facts::Artist(ArtistFacts {
                        lookup_mbid: captured.map(str::to_string),
                        ..Default::default()
                    }),
                };
                let held = Sources {
                    records: vec![
                        identity,
                        SourceRecord {
                            key: "/music/a.flac".into(),
                            source: MUSICBRAINZ.into(),
                            source_id: Some(recording.into()),
                            fetched_at: 1,
                            confidence: Confidence::Identified,
                            facts: Facts::Track(TrackFacts {
                                recording: Some(recording.into()),
                                credits: vec![credit(alias)],
                                ..Default::default()
                            }),
                        },
                    ],
                    reviews: decision
                        .map(|decision| SourceReview {
                            entity,
                            source: MUSICBRAINZ.into(),
                            source_id: Some(canonical.into()),
                            decision,
                            reviewed_at: 2,
                        })
                        .into_iter()
                        .collect(),
                    ..Default::default()
                };
                let held = crate::sources::from_json(&crate::sources::to_json(&held)).unwrap();
                let before = held.clone();
                let index = CreditArtists::new(&catalog, &held);
                let verified =
                    captured == Some(alias) && trusted && (tag == alias || tag == canonical);
                let alias_destination = if collision {
                    if tag == alias || verified {
                        None
                    } else {
                        catalog
                            .artists
                            .iter()
                            .find(|artist| artist.key == "another player")
                            .map(|artist| artist.id)
                    }
                } else {
                    (tag == alias || verified).then_some(artist.id)
                };
                let canonical_destination = (tag == canonical || verified).then_some(artist.id);
                assert_eq!(
                    index.exact(alias),
                    alias_destination,
                    "mode={mode}, tag={tag}, collision={collision}: a verified alias remains the same person after retagging"
                );
                assert_eq!(index.credit(&credit(alias)), alias_destination);
                assert_eq!(index.exact(&alias.to_ascii_uppercase()), alias_destination);
                assert_eq!(index.exact(canonical), canonical_destination);
                assert_eq!(
                    index.exact(unrelated),
                    (tag == unrelated).then_some(artist.id)
                );
                assert_eq!(
                    index.credit(&credit(unrelated)),
                    (tag == unrelated).then_some(artist.id)
                );
                assert_eq!(index.exact("legacy-artist"), None);
                assert_eq!(index.exact("LEGACY-ARTIST"), None);
                let external = crate::contributors::sourced(&catalog, &held);
                assert_eq!(
                    external.iter().any(|artist| same_id(&artist.mbid, alias)),
                    !collision && tag != alias && !verified,
                    "mode={mode}, tag={tag}, collision={collision}: an already verified local artist cannot become a duplicate contributor"
                );
                assert_eq!(
                    held, before,
                    "resolution does not rewrite retained evidence"
                );
            }
        }
    }
}

#[test]
fn m1_audit_contextual_initials_refuse_different_people_across_local_credit_roles() {
    let first = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let rival = "12345678-1234-4234-8234-123456789abc";
    let upper = first.to_ascii_uppercase();
    let catalog = Catalog {
        artists: vec![Artist {
            name: "R. Example".into(),
            key: "r example".into(),
            ..Default::default()
        }],
        credits: ["composer", "producer"]
            .into_iter()
            .map(|role| Credit {
                artist_id: 0,
                entity_kind: EntityKind::Track,
                entity_id: 0,
                role: role.into(),
                credited_as: None,
                attributes: vec![],
                began: None,
                ended: None,
                order: None,
                source: "tags".into(),
                source_id: None,
            })
            .collect(),
        ..Default::default()
    };
    let index = CreditArtists::new(&catalog, &Sources::default());
    for (second, ambiguous) in [(rival, true), (&*upper, false)] {
        let external: Vec<_> = [
            (first, "Randy Example", "composer"),
            (second, "Robert Example", "producer"),
        ]
        .into_iter()
        .map(|(mbid, name, role)| CreditLink {
            relation_id: None,
            role_id: None,
            role: role.into(),
            direction: None,
            artist_mbid: mbid.into(),
            artist_name: name.into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            over: None,
            order: None,
        })
        .collect();
        let links = index.contextual(catalog.credits.iter(), external.iter());
        if ambiguous {
            assert!(
                links.is_empty(),
                "distinct people in separate roles cannot both become one named artist: {links:?}"
            );
        } else {
            assert_eq!(
                links.len(),
                1,
                "UUID case variants remain one matching identity"
            );
            assert_eq!(links.get(first), Some(&0));
        }
    }
}

#[test]
fn m1_audit_contextual_links_honor_rejections_without_the_rejected_artist_receipt() {
    let rejected = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let other = "12345678-1234-4234-8234-123456789abc";
    let catalog = Catalog {
        artists: vec![Artist {
            name: "R. Example".into(),
            key: "r example".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let local = Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "composer".into(),
        credited_as: None,
        attributes: vec![],
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    };
    let external = CreditLink {
        relation_id: None,
        role_id: None,
        role: "composer".into(),
        direction: None,
        artist_mbid: rejected.into(),
        artist_name: "Randy Example".into(),
        credited_as: None,
        attributes: vec![],
        began: None,
        ended: None,
        over: None,
        order: None,
    };
    let alternative = CreditLink {
        artist_mbid: other.into(),
        artist_name: "Robert Example".into(),
        ..external.clone()
    };
    for current in [None, Some(other)] {
        for provider in [MUSICBRAINZ, "other"] {
            let mut held = Sources::default();
            if let Some(id) = current {
                held.set(crate::sources::SourceRecord {
                    key: "r example".into(),
                    source: MUSICBRAINZ.into(),
                    source_id: Some(id.into()),
                    fetched_at: 1,
                    confidence: crate::sources::Confidence::Matched(90),
                    facts: Facts::Artist(crate::sources::ArtistFacts::default()),
                });
            }
            held.reviews.push(crate::sources::SourceReview {
                entity: crate::user::EntityRef::new(EntityKind::Artist, "r example"),
                source: provider.into(),
                source_id: Some(rejected.to_ascii_uppercase()),
                decision: ReviewDecision::Rejected,
                reviewed_at: 2,
            });
            let index = CreditArtists::new(&catalog, &held);
            let links = index.contextual(std::iter::once(&local), std::iter::once(&external));
            assert_eq!(
                links.is_empty(),
                provider == MUSICBRAINZ,
                "current={current:?}, review provider={provider}: {links:?}"
            );
            let links = index.contextual(
                std::iter::once(&local),
                [&external, &alternative].into_iter(),
            );
            if provider == MUSICBRAINZ {
                assert_eq!(links, BTreeMap::from([(other.into(), 0)]));
            } else {
                assert!(
                    links.is_empty(),
                    "another provider cannot settle the ambiguity"
                );
            }
            assert!(
                held.reviews
                    .iter()
                    .any(|review| review.decision == ReviewDecision::Rejected)
            );
        }
    }
}
