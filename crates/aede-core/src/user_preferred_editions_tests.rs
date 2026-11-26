use super::*;
use crate::model::{Release, ReleaseGroup};

fn fixture() -> Catalog {
    Catalog {
        releases: (0..3)
            .map(|id| Release {
                id,
                folder: format!("/music/{id}"),
                title: "Same title".into(),
                release_group_id: Some(if id < 2 { 0 } else { 1 }),
                ..Default::default()
            })
            .collect(),
        release_groups: vec![
            ReleaseGroup {
                id: 0,
                mbid: "group-a".into(),
                release_ids: vec![0, 1],
                ..Default::default()
            },
            ReleaseGroup {
                id: 1,
                mbid: "group-b".into(),
                release_ids: vec![2],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}
#[test]
fn browse_groups_only_known_editions_and_uses_the_unique_preference() {
    let mut catalog = fixture();
    catalog.releases[2].release_group_id = None;
    let preferred = EntityRef::of(&catalog, EntityKind::Release, 1).unwrap();
    assert_eq!(representatives(&catalog, &[]), vec![0, 2]);
    assert_eq!(representatives(&catalog, &[preferred]), vec![1, 2]);
    let conflicting: Vec<_> = (0..2)
        .map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap())
        .collect();
    assert_eq!(representatives(&catalog, &conflicting), vec![0, 2]);
}
#[test]
fn preferred_editions_are_private_persistent_reversible_and_never_grouped_by_title() {
    let catalog = fixture();
    let mut data = UserData::default();
    let refs: Vec<_> = (0..3)
        .map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap())
        .collect();
    data.entry("alice", &refs[1], 1).note = Some("Retain this note".into());
    choose(&catalog, &mut data, "alice", &refs[0], Some(&refs[1]), 2).unwrap();
    let mut data = super::super::from_json(&super::super::to_json(&data)).unwrap();
    assert_eq!(
        selected(&catalog, &data, "alice", &refs[0]).unwrap(),
        Some(refs[1].clone())
    );
    assert_eq!(selected(&catalog, &data, "bob", &refs[0]).unwrap(), None);
    let before = super::super::to_json(&data).to_string_pretty();
    assert!(choose(&catalog, &mut data, "alice", &refs[0], Some(&refs[2]), 3).is_err());
    assert_eq!(super::super::to_json(&data).to_string_pretty(), before);
    choose(&catalog, &mut data, "alice", &refs[0], None, 4).unwrap();
    assert_eq!(selected(&catalog, &data, "alice", &refs[0]).unwrap(), None);
    assert_eq!(
        data.find("alice", &refs[1]).unwrap().note.as_deref(),
        Some("Retain this note")
    );
}
#[test]
fn missing_contradictory_and_malformed_choices_never_silently_select_another_edition() {
    let mut catalog = fixture();
    let mut data = UserData::default();
    let refs: Vec<_> = (0..2)
        .map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap())
        .collect();
    for row in &refs {
        data.entry("alice", row, 1).preferred_edition = true;
    }
    assert!(selected(&catalog, &data, "alice", &refs[0]).is_err());
    choose(&catalog, &mut data, "alice", &refs[0], Some(&refs[1]), 2).unwrap();
    catalog.release_groups[0].release_ids = vec![0];
    catalog.releases.remove(1);
    assert_eq!(selected(&catalog, &data, "alice", &refs[0]).unwrap(), None);
    assert!(data.find("alice", &refs[1]).unwrap().preferred_edition);
    for (target, flag) in [
        ("track:/x", "true"),
        ("release:/x", "null"),
        ("release:/x", "1"),
    ] {
        let document = format!(
            r#"{{"format_version":3,"annotations":[{{"target":"{target}","preferred_edition":{flag}}}]}}"#
        );
        assert!(super::super::from_json(&crate::json::parse(&document).unwrap()).is_err());
    }
}

#[test]
fn preferred_cover_aliases_do_not_change_exact_edition_identity_or_resolve_conflicts() {
    let catalog = fixture();
    let refs: Vec<_> = (0..3)
        .map(|id| EntityRef::of(&catalog, EntityKind::Release, id).unwrap())
        .collect();
    assert_eq!(
        cover_overrides(&catalog, &[refs[1].clone()]),
        vec![(refs[0].clone(), refs[1].clone())]
    );
    assert!(cover_overrides(&catalog, &refs[..2]).is_empty());
    assert!(cover_overrides(&catalog, &[]).is_empty());
}
