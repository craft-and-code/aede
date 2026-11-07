use super::*;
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
