use super::*;
#[test]
fn graph_personal_scope_never_includes_another_owners_physical_collection() {
    let mut data = user::UserData::default();
    for (owner, digit) in [("one", '1'), ("two", '2')] {
        crate::physical::put(
            &mut data,
            owner,
            &digit.to_string().repeat(64),
            0,
            crate::physical::Item {
                title: format!("Private copy for {owner}"),
                format: "cd".into(),
                status: "owned".into(),
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }
    let scoped = personal_for_owner(&data, "one");
    assert_eq!(scoped.physical_items.len(), 1);
    assert_eq!(scoped.physical_items[0].owner, "one");
    assert!(
        !user::to_json(&scoped)
            .to_string_compact()
            .contains("Private copy for two")
    );
}

#[test]
fn graph_personal_scope_keeps_own_annotations_without_exporting_another_account() {
    let target = user::EntityRef {
        kind: EntityKind::Release,
        key: "edition".into(),
    };
    let mut data = user::UserData::default();
    data.entry("one", &target, 1).note = Some("own note".into());
    data.entry("two", &target, 2).note = Some("other private note".into());
    let scoped = personal_for_owner(&data, "one");
    let text = user::to_json(&scoped).to_string_compact();
    assert!(text.contains("own note"));
    assert!(!text.contains("other private note"));
    assert_eq!(data.annotations.len(), 2);
}
