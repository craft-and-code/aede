use super::identity_test_support::{self as fixture, PERSON, WORK};
use super::*;

fn group_rows<'a>(value: &'a Value, kind: &str) -> &'a [Value] {
    value["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["kind"] == kind)
        .unwrap()["items"]
        .as_array()
        .unwrap()
}

#[test]
fn a_repeated_group_member_does_not_duplicate_the_local_edition() {
    let state = crate::test_support::sample_state();
    let mut catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    catalog.release_groups[0].release_ids.push(0);
    let requested = EntityRef::of(&catalog, EntityKind::ReleaseGroup, 0).unwrap();
    let value = release_group(&catalog, &requested).unwrap();
    let editions = group_rows(&value, "editions");
    assert_eq!(editions.len(), 1);
    assert_eq!(
        editions[0]["reference"],
        EntityRef::of(&catalog, EntityKind::Release, 0)
            .unwrap()
            .to_token()
    );
    assert_eq!(value["groups"][0]["total"], 1);
}

#[tokio::test]
async fn ambiguous_recordings_and_release_groups_remain_conflicts_across_navigation_routes() {
    use crate::test_support::{encoded, sample_state};
    use aede_core::model::ReleaseGroup;
    use tower::ServiceExt;

    let mut catalog = fixture::library();
    let recording = "beefcafe-1234-4567-89ab-0123456789ab";
    let group = "f00dcafe-1234-4567-89ab-0123456789ab";
    catalog.recordings[0].mbid = Some(recording.into());
    catalog.recordings[1].mbid = Some(recording.to_ascii_uppercase());
    catalog.release_groups = [group.to_owned(), group.to_ascii_uppercase()]
        .into_iter()
        .enumerate()
        .map(|(index, mbid)| ReleaseGroup {
            id: index as Id,
            title: format!("Edition group {index}"),
            mbid,
            ..Default::default()
        })
        .collect();
    let local = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    assert!(local.starts_with("recording:local:"));
    let state = sample_state();
    *state.catalog.write().await = Some(catalog);
    let app = crate::catalog_commands::routes().with_state(state);

    for (kind, route, id) in [
        ("recording", "recording", recording),
        ("release_group", "release-group", group),
    ] {
        for spelling in [id.to_owned(), id.to_ascii_uppercase()] {
            let token = encoded(&format!("{kind}:{spelling}"));
            for path in [route, "music", "relations"] {
                let url = format!("/api/v1/{path}?ref={token}");
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri(&url)
                            .body(axum::body::Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::CONFLICT, "{url}");
                let body = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap();
                let value: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(value["error"]["code"], "ambiguous_entity", "{url}");
            }
        }
    }
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/music?ref={}", encoded(&local)))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[test]
fn a_retained_work_credit_opens_the_composition_without_claiming_a_performance() {
    let catalog = fixture::library();
    let mut held = fixture::contributions(&catalog, [PERSON, PERSON], [WORK, WORK]);
    let track = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[0].id).unwrap();
    held.records.retain(|record| record.entity() == track);
    let record = &mut held.records[0];
    record.source = "manual".into();
    let Facts::Track(facts) = &mut record.facts else {
        unreachable!();
    };
    facts.credits.clear();
    facts.works[0].credit_only = true;

    let person = contributor(
        &catalog,
        &held,
        &EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}")),
    )
    .unwrap();
    assert!(group_rows(&person, "recordings").is_empty());
    let works = group_rows(&person, "works");
    assert_eq!(works.len(), 1);
    let selected = EntityRef::parse_token(works[0]["reference"].as_str().unwrap()).unwrap();
    let composition = work(&catalog, &held, &selected).unwrap();
    assert_eq!(composition["title"], "One Composition");
    assert_eq!(composition["external_credits"][0]["role"], "composer");
    assert!(group_rows(&composition, "recordings").is_empty());

    let host = EntityRef::of(
        &catalog,
        EntityKind::Recording,
        catalog.tracks[0].recording_id,
    )
    .unwrap();
    assert!(group_rows(&recording(&catalog, &held, &host).unwrap(), "works").is_empty());
}

#[test]
fn excluded_credits_do_not_create_participations_for_a_retained_member() {
    let catalog = fixture::library();
    let mut held = fixture::contributions(&catalog, [PERSON, PERSON], [WORK, WORK]);
    for record in fixture::membership(&catalog, PERSON).records {
        held.set(record);
    }
    let requested = EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}"));
    let before = member_participations::page(&catalog, &held, &requested, 0).unwrap();
    assert_eq!(before["participations"]["total"], 1);
    assert_eq!(before["participations"]["items"][0]["kind"], "album");
    let credits: Vec<_> = aede_core::graph::edges(&catalog, &held)
        .into_iter()
        .filter(|edge| {
            edge.reference.kind.starts_with("credit:") && edge.reference.source == requested
        })
        .collect();
    assert!(!credits.is_empty());
    for credit in credits {
        held.exclude_credit(credit.reference, 10);
    }

    let card = contributor(&catalog, &held, &requested).unwrap();
    assert_eq!(card["title"], "Source Person");
    assert!(card["groups"].as_array().unwrap().is_empty());
    let after = member_participations::page(&catalog, &held, &requested, 0).unwrap();
    assert_eq!(after["participations"]["total"], 0);
    assert!(
        after["participations"]["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_blank_work_title_does_not_replace_a_readable_title_on_another_recording() {
    let catalog = fixture::library();
    let mut held = fixture::contributions(&catalog, [PERSON, PERSON], [WORK, WORK]);
    for record in &mut held.records {
        if record.fetched_at == 2
            && let Facts::Track(facts) = &mut record.facts
        {
            facts.works[0].title = "  ".into();
        }
    }
    let selected = EntityRef::new(EntityKind::Work, WORK);
    assert_eq!(
        work(&catalog, &held, &selected).unwrap()["title"],
        "One Composition"
    );
    held.records.reverse();
    assert_eq!(
        work(&catalog, &held, &selected).unwrap()["title"],
        "One Composition"
    );
    for record in &mut held.records {
        if let Facts::Track(facts) = &mut record.facts {
            facts.works[0].title.clear();
        }
    }
    assert_eq!(work(&catalog, &held, &selected).unwrap()["title"], WORK);
}

#[test]
fn recording_cards_share_the_readable_composition_title_with_work_cards() {
    let mut catalog = fixture::library();
    let first = catalog.tracks[0].recording_id;
    let second = catalog.tracks[1].recording_id;
    catalog.works.push(aede_core::model::Work {
        id: 0,
        mbid: WORK.into(),
        title: "  ".into(),
        recording_ids: vec![first],
        ..Default::default()
    });
    catalog.recordings[first as usize].work_ids.push(0);
    let mut held = fixture::contributions(
        &catalog,
        [PERSON, PERSON],
        [WORK, &WORK.to_ascii_uppercase()],
    );
    for record in &mut held.records {
        if record.fetched_at == 2
            && let Facts::Track(facts) = &mut record.facts
        {
            facts.works[0].title.clear();
        }
    }
    for recording_id in [first, second] {
        let requested = EntityRef::of(&catalog, EntityKind::Recording, recording_id).unwrap();
        let page = recording(&catalog, &held, &requested).unwrap();
        let rows = group_rows(&page, "works");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], "One Composition");
        let selected = EntityRef::parse_token(rows[0]["reference"].as_str().unwrap()).unwrap();
        assert_eq!(
            work(&catalog, &held, &selected).unwrap()["title"],
            rows[0]["title"]
        );
    }
}

#[test]
fn parent_work_title_stays_consistent_between_the_link_and_its_card() {
    const PARENT: &str = "aa00bb11-cc22-4dd3-8ee4-ff5566778899";
    let catalog = fixture::library();
    let mut held = fixture::contributions(&catalog, [PERSON, PERSON], [WORK, WORK]);
    for record in &mut held.records {
        if let Facts::Track(facts) = &mut record.facts {
            facts.works[0].parents = vec![sources::WorkParentLink {
                mbid: PARENT.into(),
                title: if record.fetched_at == 1 {
                    "Suite"
                } else {
                    "   "
                }
                .into(),
                ..Default::default()
            }];
        }
    }
    for _ in 0..2 {
        let child = work(&catalog, &held, &EntityRef::new(EntityKind::Work, WORK)).unwrap();
        let parent = &group_rows(&child, "parents")[0];
        assert_eq!(parent["title"], "Suite");
        let selected = EntityRef::parse_token(parent["reference"].as_str().unwrap()).unwrap();
        let page = work(&catalog, &held, &selected).unwrap();
        assert_eq!(page["title"], parent["title"]);
        assert_eq!(
            group_rows(&page, "movements")[0]["title"],
            "One Composition"
        );
        held.records.reverse();
    }
}

#[test]
fn parent_work_movements_use_the_latest_trusted_order() {
    const PARENT: &str = "aa00bb11-cc22-4dd3-8ee4-ff5566778899";
    const FIRST: &str = "11111111-2222-4333-8444-555555555555";
    let catalog = fixture::library();
    let mut held = fixture::contributions(&catalog, [PERSON, PERSON], [WORK, WORK]);
    let parent = |order| sources::WorkParentLink {
        mbid: PARENT.into(),
        title: "Suite".into(),
        order: Some(order),
        ..Default::default()
    };
    for record in &mut held.records {
        if let Facts::Track(facts) = &mut record.facts {
            let latest = record.fetched_at == 2;
            facts.works[0].parents = vec![parent(if latest { 3 } else { 1 })];
            if latest {
                facts.works.push(sources::WorkLink {
                    mbid: FIRST.into(),
                    title: "First Movement".into(),
                    parents: vec![parent(2)],
                    ..Default::default()
                });
            }
        }
    }
    for _ in 0..2 {
        let suite = work(&catalog, &held, &EntityRef::new(EntityKind::Work, PARENT)).unwrap();
        let movements = group_rows(&suite, "movements");
        assert_eq!(movements.len(), 2);
        assert_eq!(movements[0]["reference"], format!("work:{FIRST}"));
        assert_eq!(movements[1]["reference"], format!("work:{WORK}"));
        held.records.reverse();
    }
}

#[test]
fn m1_audit_legacy_ambiguous_work_cards_require_an_independent_complete_source_view() {
    let upper = WORK.to_ascii_uppercase();
    let catalog = fixture::legacy_work_catalog(WORK, &upper);
    let complete = fixture::contributions(&catalog, [PERSON, PERSON], [WORK, &upper]);
    let mut partial = complete.clone();
    let first = catalog.recordings[catalog.tracks[0].recording_id as usize]
        .mbid
        .as_deref()
        .unwrap();
    partial.records.retain(|record| matches!(&record.facts, Facts::Track(facts) if facts.recording.as_deref() == Some(first)));
    for selector in [WORK, upper.as_str()] {
        let requested = EntityRef::new(EntityKind::Work, selector);
        assert_eq!(
            requested.resolve(&catalog),
            None,
            "no arbitrary local row is selected"
        );
        for held in [Sources::default(), partial.clone()] {
            let failure = work(&catalog, &held, &requested)
                .expect_err("ambiguous old cache is not an empty or partial work card");
            assert_eq!(failure.status, StatusCode::CONFLICT);
            assert_eq!(failure.code, "ambiguous_entity");
        }
        let view = work(&catalog, &complete, &requested)
            .expect("fully source-backed view remains independent of ambiguous local IDs");
        assert_eq!(
            view["title"], "One Composition",
            "an ambiguous local title cannot replace independent source evidence"
        );
        assert_eq!(group_rows(&view, "recordings").len(), 2);
    }
    assert_eq!(
        catalog.works.len(),
        2,
        "viewing does not migrate local identities"
    );
    let legacy = fixture::legacy_work_catalog("legacy-work", "LEGACY-WORK");
    for (index, selector) in ["legacy-work", "LEGACY-WORK"].into_iter().enumerate() {
        let view = work(
            &legacy,
            &Sources::default(),
            &EntityRef::new(EntityKind::Work, selector),
        )
        .unwrap();
        assert_eq!(view["title"], format!("Local word {}", index + 1));
        assert_eq!(group_rows(&view, "recordings").len(), 1);
    }
}

#[test]
fn m1_audit_sourced_work_cards_keep_all_recordings_credits_and_family_links_across_uuid_case() {
    let catalog = fixture::library();
    let upper_work = WORK.to_ascii_uppercase();
    let parent = "aa00bb11-cc22-4dd3-8ee4-ff5566778899";
    let upper_parent = parent.to_ascii_uppercase();
    for (one, two, parent_one, parent_two, same) in [
        (
            WORK,
            upper_work.as_str(),
            parent,
            upper_parent.as_str(),
            true,
        ),
        (
            "legacy-work",
            "LEGACY-WORK",
            "legacy-parent",
            "LEGACY-PARENT",
            false,
        ),
    ] {
        let mut held = fixture::contributions(&catalog, [PERSON, PERSON], [one, two]);
        for (index, record) in held.records.iter_mut().enumerate() {
            let Facts::Track(facts) = &mut record.facts else {
                continue;
            };
            facts.works[0].parents = [parent_one, parent_two]
                .into_iter()
                .map(|mbid| sources::WorkParentLink {
                    mbid: mbid.into(),
                    title: "Containing Programme".into(),
                    order: Some(1),
                    ..Default::default()
                })
                .collect();
            facts.works[0].credits[0].role = ["composer", "lyricist"][index].into();
            if index == 0 {
                let mut second_observation = facts.works[0].clone();
                second_observation.mbid = two.into();
                second_observation.credits.clear();
                facts.works.push(second_observation);
            }
        }
        let person = contributor(
            &catalog,
            &held,
            &EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}")),
        )
        .unwrap();
        let clicks = group_rows(&person, "works")
            .iter()
            .map(|row| row["reference"].as_str().unwrap().to_string())
            .chain([format!("work:{one}"), format!("work:{two}")])
            .collect::<BTreeSet<_>>();
        for click in clicks {
            let requested = EntityRef::parse_token(&click).unwrap();
            let value = work(&catalog, &held, &requested).unwrap();
            let records = if same || requested.key == two { 2 } else { 1 };
            assert_eq!(
                group_rows(&value, "recordings").len(),
                records,
                "selector={click}"
            );
            let roles = value["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["role"].as_str().unwrap())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                roles,
                if same {
                    BTreeSet::from(["composer", "lyricist"])
                } else if requested.key == one {
                    BTreeSet::from(["composer"])
                } else {
                    BTreeSet::from(["lyricist"])
                }
            );
            assert_eq!(
                group_rows(&value, "parents").len(),
                if same { 1 } else { 2 }
            );
        }
        for selector in [parent_one, parent_two] {
            let value = work(&catalog, &held, &EntityRef::new(EntityKind::Work, selector)).unwrap();
            assert_eq!(value["title"], "Containing Programme");
            assert_eq!(
                group_rows(&value, "movements").len(),
                if same { 1 } else { 2 }
            );
        }
        let requested = EntityRef::of(
            &catalog,
            EntityKind::Recording,
            catalog.tracks[0].recording_id,
        )
        .unwrap();
        let value = recording(&catalog, &held, &requested).unwrap();
        assert_eq!(group_rows(&value, "works").len(), if same { 1 } else { 2 });
    }
}

#[test]
fn m1_audit_sourced_contributor_cards_union_recording_and_edition_roles_across_uuid_case() {
    let catalog = fixture::library();
    let upper = PERSON.to_ascii_uppercase();
    let held = fixture::contributions(&catalog, [PERSON, &upper], [WORK, WORK]);
    for selector in [PERSON, upper.as_str()] {
        let requested = EntityRef::new(EntityKind::Artist, format!("mbid:{selector}"));
        let value = contributor(&catalog, &held, &requested).unwrap();
        assert_eq!(
            value["roles"],
            json!(["arranger", "composer", "engineer", "producer"])
        );
    }
    let legacy = fixture::contributions(&catalog, ["legacy-person", "LEGACY-PERSON"], [WORK, WORK]);
    let value = contributor(
        &catalog,
        &legacy,
        &EntityRef::new(EntityKind::Artist, "mbid:legacy-person"),
    )
    .unwrap();
    assert_eq!(
        value["roles"],
        json!(["composer", "producer"]),
        "opaque identities remain literal"
    );
}

#[test]
fn m1_audit_sourced_contributor_cards_list_one_work_per_uuid_identity() {
    let catalog = fixture::library();
    let upper = WORK.to_ascii_uppercase();
    for (one, two, count) in [(WORK, upper.as_str(), 1), ("legacy-work", "LEGACY-WORK", 2)] {
        let held = fixture::contributions(&catalog, [PERSON, PERSON], [one, two]);
        let value = contributor(
            &catalog,
            &held,
            &EntityRef::new(EntityKind::Artist, format!("mbid:{PERSON}")),
        )
        .unwrap();
        let group = value["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["kind"] == "works")
            .unwrap();
        assert_eq!(group["total"], count);
        assert!(
            group["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["title"] == "One Composition")
        );
    }
}

#[test]
fn m1_audit_membership_only_cards_resolve_case_equivalent_uuid_selectors() {
    let catalog = fixture::library();
    let upper = PERSON.to_ascii_uppercase();
    for (stored, selector) in [(PERSON, upper.as_str()), (upper.as_str(), PERSON)] {
        let held = fixture::membership(&catalog, stored);
        let requested = EntityRef::new(EntityKind::Artist, format!("mbid:{selector}"));
        assert!(known_contributor(&catalog, &held, selector));
        assert_eq!(
            contributor(&catalog, &held, &requested).unwrap()["title"],
            "Source Person"
        );
        assert_eq!(
            member_participations::page(&catalog, &held, &requested, 0).unwrap()["participations"]
                ["total"],
            0
        );
    }
    let held = fixture::membership(&catalog, "legacy-person");
    assert_eq!(
        member_name(&catalog, &held, "legacy-person").as_deref(),
        Some("Source Person")
    );
    assert_eq!(member_name(&catalog, &held, "LEGACY-PERSON"), None);
}
