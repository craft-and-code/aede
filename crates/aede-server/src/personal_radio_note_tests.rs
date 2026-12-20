use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

#[test]
fn a_retained_note_above_the_current_limit_can_be_shortened_with_an_exact_previous_value() {
    use super::{MAX_CHARS, PREFIX};
    use aede_core::user::{self, ClientPreference, UserData};

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let station = "ea1ece7a-183d-40ea-8530-b076060c35ef";
    let previous = "é".repeat(MAX_CHARS + 1);
    let data = UserData {
        client_preferences: vec![ClientPreference {
            owner,
            key: format!("{PREFIX}{station}"),
            value: json!(previous).to_string(),
        }],
        ..Default::default()
    };
    let path = user::user_path(&fixture.0.data_dir);
    user::save(&data, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let route = format!("/api/me/v1/radio-note?station={station}");
    let (status, retained, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{retained}");
    assert_eq!(retained["note"], previous);

    let stale = json!({"expected":format!("{previous}x"), "note":"Shorter note"});
    let (status, reply, _) = http(address, "PUT", &route, Some(&alice), &stale.to_string());
    assert_eq!(status, 409, "{reply}");
    assert_eq!(reply["error"]["code"], "radio_note_changed");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let edit = json!({"expected":previous, "note":"Shorter note"});
    let (status, reply, _) = http(address, "PUT", &route, Some(&alice), &edit.to_string());
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["note"], "Shorter note");
    assert_eq!(http(address, "GET", &route, Some(&alice), "").1, reply);
    server.abort();
}

#[test]
fn notes_are_private_per_station_and_reject_stale_edits() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (addr, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(addr, "alice");
    let bob = login(addr, "bob");
    let auditor = login(addr, "auditor");
    let endpoint = "/api/me/v1/radio-note?station=ea1ece7a-183d-40ea-8530-b076060c35ef";
    let other = "/api/me/v1/radio-note?station=716e45bb-aaf6-4085-8bfd-d7e54a069dd6";
    let content = "Live le lundi.\nÀ retrouver.";
    let save = json!({"expected":"","note":content}).to_string();
    let note = json!({"note":content});
    assert_eq!(http(addr, "GET", endpoint, None, "").0, 401);
    assert_eq!(http(addr, "PUT", endpoint, Some(&auditor), &save).0, 403);
    assert_eq!(
        http(addr, "GET", endpoint, Some(&alice), "").1,
        json!({"note":""})
    );
    let (status, response, _) = http(addr, "PUT", endpoint, Some(&alice), &save);
    assert_eq!((status, response), (200, note.clone()));
    assert_eq!(http(addr, "GET", endpoint, Some(&alice), "").1, note);
    assert_eq!(
        http(addr, "GET", other, Some(&alice), "").1,
        json!({"note":""})
    );
    assert_eq!(
        http(addr, "GET", endpoint, Some(&bob), "").1,
        json!({"note":""})
    );
    let stale = json!({"expected":"","note":"Stale draft"}).to_string();
    let (status, response, _) = http(addr, "PUT", endpoint, Some(&alice), &stale);
    assert_eq!(status, 409, "{response}");
    assert_eq!(response["error"]["code"], "radio_note_changed");
    assert_eq!(http(addr, "GET", endpoint, Some(&alice), "").1, note);
    assert_eq!(
        http(addr, "GET", "/api/me/v1/preferences", Some(&alice), "").1,
        json!({"values":{}})
    );
    let (status, response, _) = http(
        addr,
        "PUT",
        endpoint,
        Some(&alice),
        &json!({"expected":content,"note":"  "}).to_string(),
    );
    assert_eq!((status, response), (200, json!({"note":""})));
    assert_eq!(
        http(addr, "GET", endpoint, Some(&alice), "").1,
        json!({"note":""})
    );
    assert_eq!(
        http(
            addr,
            "GET",
            "/api/me/v1/radio-note?station=not-a-uuid",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(
        http(
            addr,
            "PUT",
            other,
            Some(&alice),
            &json!({"expected":"","note":"a".repeat(2001)}).to_string()
        )
        .0,
        400
    );
    let preferences = http(addr, "GET", "/api/me/v1/preferences", Some(&alice), "").1;
    assert_eq!(preferences, json!({"values":{}}));
    server.abort();
}
