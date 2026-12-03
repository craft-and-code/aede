use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};

#[test]
fn m2_personal_state_audit_achievements_do_not_charge_reserved_state_to_application_preferences() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let preferences = "/api/me/v1/preferences";
    let achievements = "/api/me/v1/achievements";
    for range in [0..32, 32..63] {
        let values = range
            .map(|index| (format!("phemios.setting.{index}"), serde_json::json!(false)))
            .collect::<serde_json::Map<_, _>>();
        let (status, reply, _) = http(
            address,
            "PATCH",
            preferences,
            Some(&alice),
            &serde_json::json!({"values":values}).to_string(),
        );
        assert_eq!(status, 200, "{reply}");
    }
    let path = aede_core::user::user_path(&fixture.0.data_dir);
    let before = std::fs::read(&path).unwrap();
    let (status, projected, _) = http(address, "GET", achievements, Some(&alice), "");
    assert_eq!(status, 200, "63 preferences: {projected}");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let (status, reply, _) = http(
        address,
        "PATCH",
        preferences,
        Some(&alice),
        r#"{"values":{"phemios.setting.63":false}}"#,
    );
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["values"].as_object().unwrap().len(), 64);
    let before = std::fs::read(&path).unwrap();
    let (read_status, projected, _) = http(address, "GET", achievements, Some(&alice), "");
    let after_read = std::fs::read(&path).unwrap();
    let (write_status, unlocked, _) = http(
        address,
        "POST",
        achievements,
        Some(&alice),
        r#"{"advanced_search":true}"#,
    );
    let (status, retained, _) = http(address, "GET", preferences, Some(&alice), "");
    assert_eq!(status, 200, "{retained}");
    assert_eq!(retained["values"].as_object().unwrap().len(), 64);
    assert!(retained["values"].get("aede.achievements.v1").is_none());

    let before_overflow = std::fs::read(&path).unwrap();
    let (overflow, reply, _) = http(
        address,
        "PATCH",
        preferences,
        Some(&alice),
        r#"{"values":{"phemios.setting.64":false}}"#,
    );
    server.abort();
    assert_eq!(overflow, 400, "65 application preferences: {reply}");
    assert_eq!(std::fs::read(&path).unwrap(), before_overflow);
    assert_eq!(
        after_read, before,
        "achievement reads must remain read-only"
    );
    assert_eq!(
        (read_status, write_status),
        (200, 200),
        "64 application preferences: GET {projected}; POST {unlocked}"
    );
    assert_eq!(unlocked["unlocked"], 1);
}

#[test]
fn m2_personal_state_audit_achievement_projection_does_not_need_a_free_global_preference_slot() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let path = aede_core::user::user_path(&fixture.0.data_dir);
    let mut data = aede_core::user::load(&path).unwrap().unwrap_or_default();
    // Valid retained account snapshots can fill the shared table without this engine record.
    data.client_preferences = (0..8192)
        .map(|index| aede_core::user::ClientPreference {
            owner: if index < 64 {
                owner.clone()
            } else {
                format!("retained-owner-{}", index / 64)
            },
            key: format!("phemios.setting.{}", index % 64),
            value: "false".into(),
        })
        .collect();
    aede_core::user::save(&data, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let (read_status, projected, _) =
        http(address, "GET", "/api/me/v1/achievements", Some(&alice), "");
    let after_read = std::fs::read(&path).unwrap();
    let (write_status, refused, _) = http(
        address,
        "POST",
        "/api/me/v1/achievements",
        Some(&alice),
        r#"{"advanced_search":true}"#,
    );
    server.abort();
    assert_eq!(
        write_status, 400,
        "global preference capacity changed: {refused}"
    );
    assert_eq!(
        after_read, before,
        "projection changed the full personal store"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        read_status, 200,
        "read-only projection was refused: {projected}"
    );
    assert_eq!(projected["unlocked"], 0);
}

#[test]
fn achievement_progress_can_be_read_while_another_read_holds_the_store() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let _reader = aede_core::store_lock::StoreLock::try_read(&fixture.0.data_dir).unwrap();
    let (status, answer, _) = http(address, "GET", "/api/me/v1/achievements", Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["unlocked"], 0);
    server.abort();
}

#[test]
fn successes_keep_owner_isolation_and_auditors_cannot_declare_actions() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let route = "/api/me/v1/achievements";
    let (status, answer, _) = http(
        address,
        "POST",
        route,
        Some(&alice),
        r#"{"advanced_search":true}"#,
    );
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["unlocked"], 1);
    let (_, answer, _) = http(address, "GET", route, Some(&bob), "");
    assert_eq!(answer["unlocked"], 0);
    assert!(
        answer["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("title").is_none())
    );
    assert_eq!(http(address, "POST", route, Some(&auditor), "{}").0, 403);
    assert_eq!(http(address, "GET", route, None, "").0, 401);
    assert_eq!(
        http(address, "POST", route, Some(&alice), r#"{"owner":"bob"}"#).0,
        400
    );
    server.abort();
}
