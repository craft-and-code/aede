use super::super::identity_test_support::{self as fixture, PERSON, WORK};
use super::*;

#[tokio::test]
async fn local_label_and_release_group_links_do_not_require_the_source_store() {
    use crate::{accounts_test_support::Fixture, test_support::encoded};
    use tower::ServiceExt;

    let fixture = Fixture::new();
    std::fs::write(
        sources::sources_path(&fixture.0.data_dir),
        b"invalid stored sources",
    )
    .unwrap();
    let references = {
        let catalog = fixture.0.catalog.read().await;
        let catalog = catalog.as_ref().unwrap();
        [
            EntityKind::Label,
            EntityKind::ReleaseGroup,
            EntityKind::Artist,
        ]
        .map(|kind| reference(catalog, kind, 0).unwrap())
    };
    let app = crate::catalog_commands::routes().with_state(fixture.0.clone());
    for (token, (status, reason)) in references.iter().zip([
        (StatusCode::OK, "label_editions"),
        (StatusCode::OK, "editions"),
        (StatusCode::INTERNAL_SERVER_ERROR, ""),
    ]) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/relations?ref={}", encoded(token)))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{token}");
        let bytes = axum::body::to_bytes(response.into_body(), 8192)
            .await
            .unwrap();
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        if status == StatusCode::OK {
            assert_eq!(page["items"][0]["reason"], reason);
        } else {
            assert_eq!(page["error"]["code"], "sources_unavailable");
        }
    }
}

#[test]
fn m1_audit_source_only_relation_links_keep_case_equivalent_edition_roles() {
    let catalog = fixture::library();
    let upper = PERSON.to_ascii_uppercase();
    let held = fixture::contributions(&catalog, [PERSON, &upper], [WORK, WORK]);
    for selector in [PERSON, upper.as_str()] {
        let value = project(
            &catalog,
            &held,
            &EntityRef::new(EntityKind::Artist, format!("mbid:{selector}")),
        )
        .unwrap();
        let editions = value["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["reason"] == "edition_credits")
            .collect::<Vec<_>>();
        assert_eq!(editions.len(), 1);
        assert_eq!(editions[0]["detail"], "arranger");
    }
    let legacy = fixture::contributions(&catalog, ["legacy-person", "LEGACY-PERSON"], [WORK, WORK]);
    let mut links = Links::default();
    sourced_artist_links(&catalog, &legacy, "legacy-person", &mut links);
    assert!(
        links.items.is_empty(),
        "the edition belongs to a distinct opaque identity"
    );
    sourced_artist_links(&catalog, &legacy, "LEGACY-PERSON", &mut links);
    assert_eq!(
        links.items.len(),
        1,
        "the exact opaque edition identity stays readable"
    );
}

#[test]
fn artist_relations_count_only_navigable_memberships_in_the_preview() {
    let catalog = fixture::library();
    let local = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let mut held = fixture::membership(&catalog, PERSON);
    let sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    let member = facts.members[0].clone();
    facts.members.extend((0..120).map(|i| sources::Membership {
        mbid: format!("legacy-member-{i}"),
        name: format!("Earlier Member {i:03}"),
        ..member.clone()
    }));
    let page = project(&catalog, &held, &local).unwrap();
    let rows = page["items"].as_array().unwrap();
    assert!(rows.iter().any(|row| {
        row["reason"] == "members" && row["reference"] == format!("artist:mbid:{PERSON}")
    }));
    assert_eq!(page["truncated"], false);

    let sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    facts
        .members
        .extend((0..GROUP_LIMIT).map(|i| sources::Membership {
            mbid: format!("aaaaaaaa-1111-4111-8111-{i:012x}"),
            name: format!("Another Member {i:03}"),
            ..member.clone()
        }));
    let page = project(&catalog, &held, &local).unwrap();
    let rows = page["items"].as_array().unwrap();
    assert_eq!(
        rows.iter().filter(|row| row["reason"] == "members").count(),
        GROUP_LIMIT
    );
    assert_eq!(page["truncated"], true);
}

#[test]
fn m1_audit_membership_reverse_links_share_uuid_identity_without_folding_legacy_ids() {
    let catalog = fixture::library();
    let upper = PERSON.to_ascii_uppercase();
    for (stored, selector) in [(PERSON, upper.as_str()), (upper.as_str(), PERSON)] {
        let held = fixture::membership(&catalog, stored);
        let value = project(
            &catalog,
            &held,
            &EntityRef::new(EntityKind::Artist, format!("mbid:{selector}")),
        )
        .unwrap();
        assert_eq!(value["title"], "Source Person");
        let bands = value["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["reason"] == "bands")
            .collect::<Vec<_>>();
        assert_eq!(bands.len(), 1);
        assert_eq!(
            bands[0]["reference"],
            EntityRef::of(&catalog, EntityKind::Artist, 0)
                .unwrap()
                .to_token()
        );
    }
    let held = fixture::membership(&catalog, "legacy-person");
    let mut links = Links::default();
    sourced_artist_links(&catalog, &held, "LEGACY-PERSON", &mut links);
    assert!(links.items.is_empty());
    sourced_artist_links(&catalog, &held, "legacy-person", &mut links);
    assert_eq!(
        links.items.len(),
        1,
        "the exact opaque membership stays readable"
    );
}

#[test]
fn a_sourced_band_links_back_to_its_local_musician_and_distinguishes_open_periods() {
    let catalog = fixture::library();
    let mut held = fixture::membership(&catalog, PERSON);
    let sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    let group = &mut facts.members[0];
    group.side = sources::Side::Group;
    group.name = "External Band".into();
    group.began = Some("2000".into());
    facts.members.push(sources::Membership {
        over: Some(true),
        ..facts.members[0].clone()
    });

    let local = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let external = EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}"));
    let local_page = project(&catalog, &held, &local).unwrap();
    assert!(
        local_page["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["reason"] == "bands" && row["reference"] == external.to_token() })
    );

    let page = project(&catalog, &held, &external).unwrap();
    assert_eq!(page["title"], "External Band");
    let details = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row["reason"], "members");
            assert_eq!(row["reference"], local.to_token());
            row["detail"].as_str().unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        details,
        ["member of band · 2000 –", "member of band · 2000 – ?"]
    );
}

#[test]
fn a_membership_can_be_read_from_a_musicians_local_page() {
    let mut catalog = fixture::library();
    let mut held = fixture::membership(&catalog, PERSON);
    catalog.artists.push(aede_core::model::Artist {
        id: 1,
        name: "Local Person".into(),
        key: "local person".into(),
        ..Default::default()
    });
    let person = EntityRef::of(&catalog, EntityKind::Artist, 1).unwrap();
    let band = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let band_id = catalog.artists[0].mbid.clone().unwrap();
    let sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    facts.members[0].attributes = vec!["guitar".into(), "voice".into()];
    let reciprocal = sources::Membership {
        mbid: band_id,
        side: sources::Side::Group,
        name: "Band".into(),
        attributes: vec!["voice".into(), "guitar".into()],
        credited_as: Some("The Band".into()),
        ..facts.members[0].clone()
    };
    held.set(sources::SourceRecord {
        key: person.key.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(WORK.into()),
        confidence: sources::Confidence::Identified,
        fetched_at: 2,
        facts: sources::Facts::Artist(sources::ArtistFacts {
            lookup_mbid: Some(PERSON.into()),
            ..Default::default()
        }),
    });
    let alias = EntityRef::new(
        EntityKind::Artist,
        format!("mbid:{}", PERSON.to_ascii_uppercase()),
    );
    for selected in [&person, &alias] {
        let value = project(&catalog, &held, selected).unwrap();
        let links = value["items"].as_array().unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0]["reason"], "bands");
        assert_eq!(links[0]["reference"], band.to_token());
    }

    let detail =
        crate::catalog_commands::music_links::memberships_limited(&catalog, &held, 1, 100, false);
    assert_eq!(detail["total"], 1);
    assert_eq!(detail["items"][0]["reference"], band.to_token());

    let mut unconfirmed = held.clone();
    let mut person_observation = unconfirmed
        .get(&person, sources::MUSICBRAINZ)
        .unwrap()
        .clone();
    person_observation.confidence = sources::Confidence::Matched(90);
    unconfirmed.set(person_observation);
    let hidden = project(&catalog, &unconfirmed, &person).unwrap();
    assert!(hidden["items"].as_array().unwrap().is_empty());

    let mut rejected = held.clone();
    rejected.set_review(sources::SourceReview {
        entity: band.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: catalog.artists[0].mbid.clone(),
        decision: sources::ReviewDecision::Rejected,
        reviewed_at: 3,
    });
    let hidden = project(&catalog, &rejected, &person).unwrap();
    assert!(hidden["items"].as_array().unwrap().is_empty());

    let mut person_observation = held.get(&person, sources::MUSICBRAINZ).unwrap().clone();
    let sources::Facts::Artist(facts) = &mut person_observation.facts else {
        unreachable!();
    };
    facts.members.push(reciprocal);
    held.set(person_observation);
    let detail =
        crate::catalog_commands::music_links::memberships_limited(&catalog, &held, 1, 100, false);
    assert_eq!(detail["total"], 1);
    assert_eq!(detail["items"][0]["credited_as"], "The Band");
}

#[test]
fn matching_membership_periods_keep_independent_attribution_in_each_direction() {
    let mut catalog = fixture::library();
    catalog.artists.push(aede_core::model::Artist {
        id: 1,
        key: "local person".into(),
        name: "Source Person".into(),
        mbid: Some(PERSON.into()),
        ..Default::default()
    });
    let mut held = fixture::membership(&catalog, PERSON);
    let mut other = held.records[0].clone();
    other.source = "another catalogue".into();
    let mut reciprocal = other.clone();
    reciprocal.key = catalog.artists[1].key.clone();
    let sources::Facts::Artist(facts) = &mut reciprocal.facts else {
        panic!("membership fixture");
    };
    facts.members[0].side = sources::Side::Group;
    facts.members[0].mbid = catalog.artists[0].mbid.clone().unwrap();
    facts.members[0].name = catalog.artists[0].name.clone();
    held.set(other);
    held.set(reciprocal);

    for _ in 0..2 {
        for id in [0, 1] {
            let detail = crate::catalog_commands::music_links::memberships_limited(
                &catalog, &held, id, 100, true,
            );
            assert_eq!(detail["total"], 2, "{detail}");
            let providers: BTreeSet<_> = detail["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["source"].as_str().unwrap())
                .collect();
            assert_eq!(
                providers,
                BTreeSet::from(["another catalogue", sources::MUSICBRAINZ])
            );
        }
        held.records.reverse();
    }
}

#[test]
fn undated_memberships_keep_ongoing_and_finished_periods_distinct() {
    let catalog = fixture::library();
    let mut held = fixture::membership(&catalog, PERSON);
    let sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    facts.members.push(sources::Membership {
        over: Some(true),
        ..facts.members[0].clone()
    });
    let external = EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}"));
    let page = project(&catalog, &held, &external).unwrap();
    let details: BTreeSet<_> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["detail"].as_str())
        .collect();
    assert_eq!(
        details,
        BTreeSet::from([
            "member of band · ongoing",
            "member of band · ended (date unknown)"
        ])
    );
}

#[test]
fn a_literal_legacy_member_id_links_both_local_artist_pages_only_when_unique() {
    let mut catalog = fixture::library();
    catalog.artists.push(aede_core::model::Artist {
        id: 1,
        name: "Local Person".into(),
        key: "local person".into(),
        mbid: Some("legacy-person".into()),
        ..Default::default()
    });
    let band = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let person = EntityRef::of(&catalog, EntityKind::Artist, 1).unwrap();
    let held = fixture::membership(&catalog, "legacy-person");
    let links = |catalog: &Catalog, held: &Sources, selected: &EntityRef, reason: &str| {
        project(catalog, held, selected).unwrap()["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["reason"] == reason)
            .map(|row| row["reference"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        links(&catalog, &held, &band, "members"),
        [person.to_token()]
    );
    assert_eq!(links(&catalog, &held, &person, "bands"), [band.to_token()]);

    let different_case = fixture::membership(&catalog, "LEGACY-PERSON");
    assert!(links(&catalog, &different_case, &band, "members").is_empty());
    assert!(links(&catalog, &different_case, &person, "bands").is_empty());

    catalog.artists.push(aede_core::model::Artist {
        id: 2,
        key: "different person".into(),
        mbid: Some("legacy-person".into()),
        ..Default::default()
    });
    assert!(links(&catalog, &held, &band, "members").is_empty());
    assert!(links(&catalog, &held, &person, "bands").is_empty());

    catalog.artists[1].mbid = Some(" ".into());
    let blank = fixture::membership(&catalog, " ");
    assert!(links(&catalog, &blank, &band, "members").is_empty());
    assert!(links(&catalog, &blank, &person, "bands").is_empty());
}

#[test]
fn a_start_and_an_end_on_the_same_date_remain_two_membership_spells() {
    let catalog = fixture::library();
    let mut held = fixture::membership(&catalog, PERSON);
    let sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    facts.members[0].began = Some("2001-02".into());
    facts.members[0].over = None;
    facts.members.push(sources::Membership {
        began: None,
        ended: Some("2001-02".into()),
        ..facts.members[0].clone()
    });
    let member = EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}"));
    let page = project(&catalog, &held, &member).unwrap();
    let details: BTreeSet<_> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["reason"] == "bands")
        .filter_map(|row| row["detail"].as_str())
        .collect();
    assert_eq!(
        details,
        BTreeSet::from([
            "member of band · started 2001-02",
            "member of band · ended 2001-02",
        ])
    );
}
