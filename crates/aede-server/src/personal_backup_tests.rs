use super::*;
use crate::{
    accounts_test_support::{Fixture, http, login},
    test_support::{start_server, test_runtime},
};
use aede_core::accounts;
const ROUTE: &str = "/api/me/v1/backup";

#[test]
fn large_account_imports_reserve_capacity_before_reading_or_parsing_the_body() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let slots = fixture.0.inspection_slots.clone();
        let permits = slots
            .clone()
            .try_acquire_many_owned(slots.available_permits() as u32)
            .unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        assert_eq!(
            http(address, "POST", ROUTE, Some(&alice), "not JSON").0,
            503
        );
        drop(permits);
        assert_eq!(
            http(address, "POST", ROUTE, Some(&alice), "not JSON").0,
            400
        );
        server.abort();
    });
}

#[test]
fn a_named_administrator_cannot_export_or_import_other_accounts_credentials_and_private_data() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let global = "/api/admin/v1/library-tools/documents";
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{global}?kind=backup"),
                Some(&admin),
                ""
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "POST",
                global,
                Some(&admin),
                r#"{"kind":"backup","document":"{}"}"#
            )
            .0,
            403
        );
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{ROUTE}?kind=account"),
                Some(&admin),
                ""
            )
            .0,
            200
        );
        server.abort();
    });
}

#[test]
fn ordinary_accounts_export_only_themselves_and_restore_without_touching_other_accounts_or_credentials()
 {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let alice_id = accounts.find("alice").unwrap().id.clone();
        let bob_id = accounts.find("bob").unwrap().id.clone();
        let mut data = UserData::default();
        let target = EntityRef::new(EntityKind::Release, "album");
        data.entry(&alice_id, &target, 1).note = Some("Alice private note".into());
        data.entry(&bob_id, &target, 1).note = Some("Bob private note".into());
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
        let credentials = std::fs::read(accounts::accounts_path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let alice = login(address, "alice");
        let bob = login(address, "bob");
        let auditor = login(address, "auditor");
        assert_eq!(
            http(address, "GET", &format!("{ROUTE}?kind=account"), None, "").0,
            401
        );
        let (status, exported, _) = http(
            address,
            "GET",
            &format!("{ROUTE}?kind=account"),
            Some(&alice),
            "",
        );
        assert_eq!(status, 200, "{exported}");
        let text = exported["document"].as_str().unwrap();
        assert!(text.contains("Alice private note"));
        assert!(!text.contains("Bob private note") && !text.contains("password_hash"));
        let mut upload = serde_json::json!({"kind":"account", "document":text});
        assert_eq!(
            http(address, "POST", ROUTE, Some(&auditor), &upload.to_string()).0,
            403
        );
        let (status, preview, _) = http(address, "POST", ROUTE, Some(&alice), &upload.to_string());
        assert_eq!(status, 200, "{preview}");
        upload["apply"] = true.into();
        upload["revision"] = preview["revision"].clone();
        upload["document_revision"] = preview["document_revision"].clone();
        assert_eq!(
            http(address, "POST", ROUTE, Some(&bob), &upload.to_string()).0,
            409
        );
        // Unrelated Bob activity does not invalidate Alice's captured personal snapshot.
        data.entry(&bob_id, &target, 2).note = Some("Bob updated note".into());
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
        let (status, applied, _) = http(address, "POST", ROUTE, Some(&alice), &upload.to_string());
        assert_eq!(status, 200, "{applied}");
        assert_eq!(applied["reconnect_required"], false);
        let restored = user::load(&user::user_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(
            restored.find(&bob_id, &target).unwrap().note.as_deref(),
            Some("Bob updated note")
        );
        assert_eq!(
            std::fs::read(accounts::accounts_path(&fixture.0.data_dir)).unwrap(),
            credentials
        );
        server.abort();
    });
}
