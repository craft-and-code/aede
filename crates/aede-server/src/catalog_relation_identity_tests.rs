use super::super::identity_test_support::{self as fixture, PERSON, WORK};
use super::*;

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
