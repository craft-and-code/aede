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
