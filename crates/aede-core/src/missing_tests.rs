use super::*;
use crate::model::builder::{ScannedFile, build};
use crate::sources::{ArtistFacts, Confidence, SourceRecord, Sources};
use crate::tags::RawTags;

#[test]
fn missing_comparison_respects_uuid_case_for_owned_redirected_and_set_aside_groups() {
    use crate::model::EntityKind;
    use crate::sources::ReleaseFacts;
    use crate::user::{EntityRef, SetAside};
    let canonical = "abcdef01-2345-4678-9abc-abcdef012345";
    let alias = "fedcba98-7654-4321-8fed-cba987654321";
    let other = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    for (local, known, redirected, expected_missing) in [
        (
            canonical.to_uppercase(),
            canonical.to_string(),
            false,
            false,
        ),
        (
            canonical.to_string(),
            canonical.to_uppercase(),
            false,
            false,
        ),
        (alias.to_uppercase(), canonical.to_string(), true, false),
        (canonical.to_uppercase(), alias.to_uppercase(), true, false),
        (other.to_string(), canonical.to_string(), true, true),
        (alias.to_string(), canonical.to_string(), false, true),
    ] {
        let catalog = shelf(&[("Local title", Some(&local))]);
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: "example artist".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                discography: vec![KnownRelease {
                    mbid: known.clone(),
                    title: "Provider title".into(),
                    first_released: None,
                    primary_type: Some("Album".into()),
                    secondary_types: vec![],
                }],
                ..Default::default()
            }),
        });
        if redirected {
            held.set(SourceRecord {
                key: EntityRef::of(&catalog, EntityKind::Release, 0).unwrap().key,
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(canonical.into()),
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Release(ReleaseFacts {
                    lookup_mbid: Some(alias.into()),
                    ..Default::default()
                }),
            });
        }
        let loaded = sources::from_json(&sources::to_json(&held)).unwrap();
        assert_eq!(
            absent(&catalog, &loaded, &[], false).len(),
            usize::from(expected_missing),
            "local={local}, known={known}, redirect={redirected}"
        );
        let aside = vec![SetAside {
            release_group: known.to_uppercase(),
            title: "Provider title".into(),
            owner: crate::user::LOCAL_USER.into(),
            created_at: 1,
        }];
        assert!(absent(&catalog, &loaded, &aside, false).is_empty());
        let all = absent(&catalog, &loaded, &aside, true);
        assert_eq!(all.len(), usize::from(expected_missing));
        if expected_missing {
            assert!(all[0].set_aside);
        }
        assert_eq!(
            catalog.releases[0].release_group_mbid.as_deref(),
            Some(local.as_str())
        );
        assert_eq!(sources::to_json(&loaded), sources::to_json(&held));
    }
}

fn shelf(albums: &[(&str, Option<&str>)]) -> Catalog {
    shelf_for(
        &albums
            .iter()
            .map(|(title, group)| ("Example Artist", *title, *group))
            .collect::<Vec<_>>(),
    )
}

fn shelf_for(albums: &[(&str, &str, Option<&str>)]) -> Catalog {
    let root = std::env::temp_dir().join("aede_missing_identity_fixture");
    let files = albums
        .iter()
        .enumerate()
        .map(|(index, (artist, title, group))| {
            let mut tags = RawTags::default();
            tags.insert("artist", *artist);
            tags.insert("albumartist", *artist);
            tags.insert("album", *title);
            tags.insert("title", "A track");
            if let Some(group) = group {
                tags.insert("musicbrainz_releasegroupid", *group);
            }
            ScannedFile {
                path: root
                    .join(format!("album-{index}/01.flac"))
                    .to_string_lossy()
                    .into_owned(),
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
    build(files, vec![root.to_string_lossy().into_owned()], 1, &[])
}

#[test]
fn a_verified_group_alias_does_not_make_an_owned_album_missing_after_reload() {
    use crate::model::EntityKind;
    use crate::sources::{ReleaseFacts, ReviewDecision, SourceReview};
    use crate::user::EntityRef;
    let alias = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let other = "33333333-3333-4333-8333-333333333333";
    for (local, known, source, edition, captured, confidence, equivalent) in [
        (
            alias,
            canonical,
            sources::MUSICBRAINZ,
            None,
            Some(alias),
            Confidence::Identified,
            true,
        ),
        (
            canonical,
            alias,
            sources::MUSICBRAINZ,
            None,
            Some(alias),
            Confidence::Identified,
            true,
        ),
        (
            alias,
            canonical,
            sources::MUSICBRAINZ,
            Some(other),
            Some(alias),
            Confidence::Identified,
            true,
        ),
        (
            other,
            canonical,
            sources::MUSICBRAINZ,
            None,
            Some(alias),
            Confidence::Identified,
            false,
        ),
        (
            alias,
            canonical,
            sources::MUSICBRAINZ,
            None,
            None,
            Confidence::Identified,
            false,
        ),
        (
            alias,
            canonical,
            sources::MUSICBRAINZ,
            None,
            Some("not-an-mbid"),
            Confidence::Identified,
            false,
        ),
        (
            alias,
            canonical,
            sources::MUSICBRAINZ,
            Some(canonical),
            Some(alias),
            Confidence::Identified,
            false,
        ),
        (
            alias,
            canonical,
            "other",
            None,
            Some(alias),
            Confidence::Identified,
            false,
        ),
        (
            alias,
            canonical,
            sources::MUSICBRAINZ,
            None,
            Some(alias),
            Confidence::Matched(95),
            true,
        ),
    ] {
        for decision in [
            None,
            Some(ReviewDecision::Accepted),
            Some(ReviewDecision::Rejected),
        ] {
            let catalog = shelf(&[("Local Album Title", Some(local))]);
            let release = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
            let mut held = Sources::default();
            held.set(SourceRecord {
                key: "example artist".into(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Artist(ArtistFacts {
                    discography: vec![KnownRelease {
                        mbid: known.into(),
                        title: "Official Album Title".into(),
                        primary_type: Some("Album".into()),
                        first_released: None,
                        secondary_types: vec![],
                    }],
                    ..Default::default()
                }),
            });
            held.set(SourceRecord {
                key: release.key.clone(),
                source: source.into(),
                source_id: Some(canonical.into()),
                fetched_at: 2,
                confidence,
                facts: Facts::Release(ReleaseFacts {
                    lookup_mbid: captured.map(str::to_string),
                    edition_mbid: edition.map(str::to_string),
                    ..Default::default()
                }),
            });
            if let Some(decision) = decision {
                held.set_review(SourceReview {
                    entity: release.clone(),
                    source: source.into(),
                    source_id: Some(canonical.into()),
                    decision,
                    reviewed_at: 3,
                });
            }
            let loaded = sources::from_json(&sources::to_json(&held)).unwrap();
            let trusted = match decision {
                Some(ReviewDecision::Accepted) => true,
                Some(ReviewDecision::Rejected) => false,
                None => confidence.is_certain(),
            };
            let expected_missing = usize::from(!(equivalent && trusted));
            let before = sources::to_json(&loaded);
            for everything in [false, true] {
                assert_eq!(
                    absent(&catalog, &loaded, &[], everything).len(),
                    expected_missing,
                    "{local}, {known}, {source}, {edition:?}, {captured:?}, {confidence:?}, {decision:?}"
                );
            }
            let artist = catalog
                .artists
                .iter()
                .find(|artist| artist.key == "example artist")
                .unwrap();
            assert_eq!(
                absent_for(&catalog, &loaded, &[], artist.id),
                expected_missing
            );
            assert_eq!(
                sources::to_json(&loaded),
                before,
                "a cache read must not rewrite source evidence"
            );

            // A claim no longer attached to any local release cannot manufacture ownership.
            let mut detached = loaded.clone();
            detached
                .records
                .iter_mut()
                .find(|record| record.entity() == release)
                .unwrap()
                .key = "unavailable release".into();
            assert_eq!(absent(&catalog, &detached, &[], false).len(), 1);
        }
    }
}

#[test]
fn owned_group_identifiers_apply_across_artist_shelves_but_titles_do_not() {
    let joint = "11111111-1111-4111-8111-111111111111";
    let own = "22222222-2222-4222-8222-222222222222";
    for (foreign_group, known_group, expected_missing) in [
        (Some(joint), joint, false),
        (None, joint, true),
        (Some(""), "", true),
    ] {
        let mut catalog = shelf_for(&[
            ("First Artist", "Joint Session", foreign_group),
            ("Example Artist", "Another Album", Some(own)),
        ]);
        if foreign_group == Some("") {
            // Blank tag values normally normalize to None. An empty API value
            // must not establish an exact identity either.
            catalog
                .releases
                .iter_mut()
                .find(|release| release.title == "Joint Session")
                .unwrap()
                .release_group_mbid = Some(String::new());
        }
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: "example artist".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                discography: vec![KnownRelease {
                    mbid: known_group.into(),
                    title: if known_group.is_empty() {
                        "Unknown identity"
                    } else {
                        "Joint Session"
                    }
                    .into(),
                    first_released: None,
                    primary_type: Some("Album".into()),
                    secondary_types: vec![],
                }],
                ..Default::default()
            }),
        });
        assert_eq!(
            absent(&catalog, &held, &[], false).len(),
            usize::from(expected_missing),
            "{foreign_group:?}, {known_group}"
        );

        // Global identity recognition does not create a shelf for a guest.
        let foreign_artist = catalog
            .artists
            .iter()
            .find(|artist| artist.key == "first artist")
            .unwrap()
            .id;
        for release in &mut catalog.releases {
            release.album_artist_id = Some(foreign_artist);
        }
        assert!(absent(&catalog, &held, &[], false).is_empty());
    }
}

#[test]
fn explicit_group_identity_precedes_title_fallback_without_losing_a_tagged_shelf() {
    let owned = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    for (albums, known_group, known_title, expected_missing) in [
        (
            vec![("Local spelling", Some(owned))],
            owned,
            "Official spelling",
            false,
        ),
        (
            vec![("Shared Title", Some(owned))],
            other,
            "Shared Title",
            true,
        ),
        (
            vec![("  SHARED  title", None)],
            other,
            "Shared Title",
            false,
        ),
        (
            vec![("Owned title", Some(owned))],
            other,
            "Another title",
            true,
        ),
        (
            vec![("Shared Title", Some(owned)), ("Another title", None)],
            other,
            "Shared Title",
            true,
        ),
        (
            vec![("Owned title", Some(owned)), ("Shared Title", None)],
            other,
            "Shared Title",
            false,
        ),
    ] {
        let catalog = shelf(&albums);
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: "example artist".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                discography: vec![KnownRelease {
                    mbid: known_group.into(),
                    title: known_title.into(),
                    first_released: Some("2000".into()),
                    primary_type: Some("Album".into()),
                    secondary_types: vec![],
                }],
                discography_fetched_at: Some(1),
                ..Default::default()
            }),
        });
        let before = sources::to_json(&held);
        for everything in [false, true] {
            let missing = absent(&catalog, &held, &[], everything);
            assert_eq!(
                missing.len(),
                usize::from(expected_missing),
                "{albums:?}, {known_group}"
            );
            if expected_missing {
                assert_eq!(missing[0].known.mbid, known_group);
            }
        }
        let artist_id = catalog
            .artists
            .iter()
            .find(|artist| artist.key == "example artist")
            .unwrap()
            .id;
        assert_eq!(
            absent_for(&catalog, &held, &[], artist_id),
            usize::from(expected_missing)
        );
        assert_eq!(sources::to_json(&held), before);
    }
}

#[test]
fn m1_strict_audit_trusted_group_identification_recognizes_an_untagged_owned_album() {
    use crate::model::EntityKind;
    use crate::sources::{ReleaseFacts, ReviewDecision, SourceReview};
    use crate::user::EntityRef;

    let group = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    for (name, local, confidence, decision, edition, detached, source, expected) in [
        (
            "identified",
            None,
            Confidence::Identified,
            None,
            false,
            false,
            sources::MUSICBRAINZ,
            [0, 1],
        ),
        (
            "pending",
            None,
            Confidence::Matched(85),
            None,
            false,
            false,
            sources::MUSICBRAINZ,
            [1, 0],
        ),
        (
            "accepted",
            None,
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            false,
            false,
            sources::MUSICBRAINZ,
            [0, 1],
        ),
        (
            "rejected",
            None,
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
            false,
            sources::MUSICBRAINZ,
            [1, 0],
        ),
        (
            "tag conflict",
            Some(other),
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            false,
            false,
            sources::MUSICBRAINZ,
            [1, 1],
        ),
        (
            "edition fallback",
            None,
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            true,
            false,
            sources::MUSICBRAINZ,
            [1, 0],
        ),
        (
            "detached",
            None,
            Confidence::Identified,
            None,
            false,
            true,
            sources::MUSICBRAINZ,
            [1, 0],
        ),
        (
            "foreign provider",
            None,
            Confidence::Identified,
            None,
            false,
            false,
            "other",
            [1, 0],
        ),
        (
            "owned tag stays authoritative",
            Some(group),
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            false,
            false,
            sources::MUSICBRAINZ,
            [0, 0],
        ),
    ] {
        for (variant, (local_title, known_title, source_group)) in [
            ("Local spelling", "Official spelling", group),
            ("Same title", "Same title", other),
        ]
        .into_iter()
        .enumerate()
        {
            let expected = expected[variant];
            let catalog = shelf(&[(local_title, local)]);
            let mut entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
            if detached {
                entity.key = "an album removed from the catalogue".into();
            }
            let mut held = Sources::default();
            held.set(SourceRecord {
                key: "example artist".into(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Artist(ArtistFacts {
                    discography: vec![KnownRelease {
                        mbid: group.into(),
                        title: known_title.into(),
                        first_released: Some("2020".into()),
                        primary_type: Some("Album".into()),
                        secondary_types: vec![],
                    }],
                    discography_fetched_at: Some(1),
                    ..Default::default()
                }),
            });
            held.set(SourceRecord {
                key: entity.key.clone(),
                source: source.into(),
                source_id: Some(source_group.into()),
                fetched_at: 2,
                confidence,
                facts: Facts::Release(ReleaseFacts {
                    edition_mbid: edition.then(|| source_group.into()),
                    ..Default::default()
                }),
            });
            if let Some(decision) = decision {
                held.set_review(SourceReview {
                    entity,
                    source: source.into(),
                    source_id: Some(source_group.into()),
                    decision,
                    reviewed_at: 3,
                });
            }
            let loaded = sources::from_json(&sources::to_json(&held)).unwrap();
            let before = sources::to_json(&loaded);
            for all in [false, true] {
                assert_eq!(
                    absent(&catalog, &loaded, &[], all).len(),
                    expected,
                    "{name}, variant={variant}, all={all}"
                );
            }
            assert_eq!(
                absent_for(&catalog, &loaded, &[], catalog.artists[0].id),
                expected,
                "{name}, variant={variant}"
            );
            assert_eq!(
                catalog.releases[0].release_group_mbid.as_deref(),
                local,
                "{name}: tags remain local truth"
            );
            assert_eq!(
                sources::to_json(&loaded),
                before,
                "{name}: sources remain unchanged"
            );
        }
    }
}

#[test]
fn m1_strict_audit_verified_group_aliases_identify_only_unambiguous_untagged_albums() {
    use crate::model::EntityKind;
    use crate::sources::{ReleaseFacts, ReviewDecision, SourceReview};
    use crate::user::EntityRef;

    let alias = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let other = "33333333-3333-4333-8333-333333333333";
    for (name, confidence, decision, edition, detached, tagged, conflicting, expected) in [
        (
            "identified",
            Confidence::Identified,
            None,
            false,
            false,
            false,
            false,
            0,
        ),
        (
            "accepted",
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            false,
            false,
            false,
            false,
            0,
        ),
        (
            "pending",
            Confidence::Matched(85),
            None,
            false,
            false,
            false,
            false,
            1,
        ),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
            false,
            false,
            false,
            1,
        ),
        (
            "edition",
            Confidence::Identified,
            None,
            true,
            false,
            false,
            false,
            1,
        ),
        (
            "detached",
            Confidence::Identified,
            None,
            false,
            true,
            false,
            false,
            1,
        ),
        (
            "tagged",
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            false,
            false,
            true,
            false,
            1,
        ),
        (
            "conflicting references",
            Confidence::Identified,
            None,
            false,
            false,
            false,
            true,
            1,
        ),
    ] {
        let local = tagged.then_some(other);
        let catalog = shelf(&[("Local spelling", local)]);
        let entity = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        let mut held = Sources::default();
        held.set(SourceRecord {
            key: "example artist".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                discography: vec![KnownRelease {
                    mbid: alias.into(),
                    title: "Official spelling".into(),
                    first_released: Some("2020".into()),
                    primary_type: Some("Album".into()),
                    secondary_types: vec![],
                }],
                discography_fetched_at: Some(1),
                ..Default::default()
            }),
        });
        let record = SourceRecord {
            key: if detached {
                "unavailable album".into()
            } else {
                entity.key.clone()
            },
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(canonical.into()),
            fetched_at: 2,
            confidence,
            facts: Facts::Release(ReleaseFacts {
                lookup_mbid: Some(alias.into()),
                edition_mbid: edition.then(|| canonical.into()),
                edition_lookup_mbid: edition.then(|| alias.into()),
                ..Default::default()
            }),
        };
        held.set(record.clone());
        if let Some(decision) = decision {
            held.set_review(SourceReview {
                entity: record.entity(),
                source: record.source.clone(),
                source_id: record.source_id.clone(),
                decision,
                reviewed_at: 3,
            });
        }
        if conflicting {
            let mut conflict = record;
            conflict.key = format!("{}/Disc 1", entity.key);
            assert_eq!(
                conflict.entity().resolve(&catalog),
                Some(0),
                "a retained reference to the same album"
            );
            conflict.source_id = Some(other.into());
            held.set(conflict);
        }
        for reverse in [false, true] {
            let loaded = sources::from_json(&sources::to_json(&held)).unwrap();
            let before = sources::to_json(&loaded);
            for all in [false, true] {
                assert_eq!(
                    absent(&catalog, &loaded, &[], all).len(),
                    expected,
                    "{name}, all={all}, reverse={reverse}"
                );
            }
            assert_eq!(
                absent_for(&catalog, &loaded, &[], catalog.artists[0].id),
                expected,
                "{name}"
            );
            assert_eq!(catalog.releases[0].release_group_mbid.as_deref(), local);
            assert_eq!(sources::to_json(&loaded), before);
            held.records.reverse();
        }
    }
}
