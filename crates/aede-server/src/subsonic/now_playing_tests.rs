use super::*;
use crate::accounts_test_support::Fixture;

#[test]
fn m2_transitions_audit_now_playing_rechecks_report_keys_after_a_catalogue_wait() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let reporting_key = super::super::test_support::key(&fixture, "alice");
        let reading_key = super::super::test_support::key(&fixture, "alice");
        let other_key = super::super::test_support::key(&fixture, "bob");
        let song = opaque_id(
            fixture.0.catalog.read().await.as_ref().unwrap(),
            EntityKind::Track,
            0,
        )
        .unwrap();
        for (key, client) in [(&reporting_key, "Alice player"), (&other_key, "Bob player")] {
            let identity = authentication::authenticate(
                &fixture.0,
                &Parameters::from_pairs(&[("apiKey", key)]),
            )
            .await
            .unwrap();
            report(
                &fixture.0,
                &identity,
                &Parameters::from_pairs(&[("id", &song), ("c", client), ("submission", "false")]),
            )
            .await
            .unwrap();
        }
        let read = |state: ApiState, key: String| async move {
            let answer = super::super::execute(
                state,
                "getNowPlaying",
                Parameters::from_pairs(&[
                    ("apiKey", &key),
                    ("v", "1.16.1"),
                    ("c", "report reader"),
                ]),
                HeaderMap::new(),
            )
            .await
            .unwrap();
            match answer {
                super::super::Answer::Protocol(value) => value,
                super::super::Answer::Binary(_) => panic!("now-playing must return metadata"),
            }
        };
        for (key, username, client) in [
            (&reading_key, "alice", "Alice player"),
            (&other_key, "bob", "Bob player"),
        ] {
            let value = read(fixture.0.clone(), key.clone()).await;
            let rows = value["nowPlaying"]["entry"].as_array().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["username"], username);
            assert_eq!(rows[0]["playerName"], client);
        }
        let personal_path = aede_core::user::user_path(&fixture.0.data_dir);
        assert!(!personal_path.exists());
        let personal_before = std::fs::read(&personal_path).ok();
        let permits = fixture.0.inspection_slots.available_permits();
        let catalog = fixture.0.catalog.write().await;
        let pending = tokio::spawn(read(fixture.0.clone(), reading_key.clone()));
        let admitted = tokio::time::timeout(Duration::from_secs(5), async {
            while fixture.0.inspection_slots.available_permits() == permits {
                tokio::task::yield_now().await;
            }
        })
        .await;
        if admitted.is_err() {
            drop(catalog);
            let _ = pending.await;
            panic!("the report selection did not reach its catalogue wait");
        }
        // This worker owns the inspection slot only after capturing the valid reports.
        assert_eq!(fixture.0.inspection_slots.available_permits(), permits - 1);
        let mut accounts = fixture.accounts();
        accounts
            .revoke_api_key("alice", reporting_key.split_once('.').unwrap().0)
            .unwrap();
        aede_core::accounts::save(
            &accounts,
            &aede_core::accounts::accounts_path(&fixture.0.data_dir),
        )
        .unwrap();
        drop(catalog);
        let result = tokio::time::timeout(Duration::from_secs(5), pending)
            .await
            .unwrap()
            .unwrap();
        let refreshed = read(fixture.0.clone(), reading_key).await;
        assert_eq!(refreshed["nowPlaying"]["entry"], json!([]));
        let other = read(fixture.0.clone(), other_key).await;
        let rows = other["nowPlaying"]["entry"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["username"], "bob");
        assert_eq!(rows[0]["playerName"], "Bob player");
        assert_eq!(std::fs::read(&personal_path).ok(), personal_before);
        assert!(!personal_path.exists());
        assert_eq!(
            result["nowPlaying"]["entry"],
            json!([]),
            "a report from the revoked key survived the catalogue wait"
        );
    });
}

#[test]
fn now_playing_is_private_short_lived_and_never_claims_a_listening_event() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let alice_token = super::super::test_support::key(&fixture, "alice");
        let bob_token = super::super::test_support::key(&fixture, "bob");
        let alice = authentication::authenticate(
            &fixture.0,
            &Parameters::from_pairs(&[("apiKey", &alice_token)]),
        )
        .await
        .unwrap();
        let bob = authentication::authenticate(
            &fixture.0,
            &Parameters::from_pairs(&[("apiKey", &bob_token)]),
        )
        .await
        .unwrap();
        let reader_token = super::super::test_support::key(&fixture, "alice");
        let reader = authentication::authenticate(
            &fixture.0,
            &Parameters::from_pairs(&[("apiKey", &reader_token)]),
        )
        .await
        .unwrap();
        let song = opaque_id(
            fixture.0.catalog.read().await.as_ref().unwrap(),
            EntityKind::Track,
            0,
        )
        .unwrap();
        let at = aede_core::clock::now_seconds()
            .saturating_mul(1000)
            .saturating_sub(120_000)
            .to_string();
        let parameters = Parameters::from_pairs(&[
            ("id", &song),
            ("c", "Desktop"),
            ("time", &at),
            ("submission", "false"),
        ]);
        report(&fixture.0, &alice, &parameters).await.unwrap();
        let value = list(&fixture.0, &alice, &Parameters::default())
            .await
            .unwrap();
        assert_eq!(value["nowPlaying"]["entry"][0]["username"], "alice");
        assert_eq!(value["nowPlaying"]["entry"][0]["playerName"], "Desktop");
        assert_eq!(value["nowPlaying"]["entry"][0]["minutesAgo"], 2);
        assert_eq!(
            list(&fixture.0, &bob, &Parameters::default())
                .await
                .unwrap()["nowPlaying"]["entry"],
            json!([])
        );
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
        fixture.0.subsonic.now_playing.lock().unwrap()[0].expires = Instant::now();
        assert_eq!(
            list(&fixture.0, &alice, &Parameters::default())
                .await
                .unwrap()["nowPlaying"]["entry"],
            json!([])
        );
        report(&fixture.0, &alice, &parameters).await.unwrap();
        let mut accounts = fixture.accounts();
        accounts.revoke_api_key("alice", &alice.key_id).unwrap();
        aede_core::accounts::save(
            &accounts,
            &aede_core::accounts::accounts_path(&fixture.0.data_dir),
        )
        .unwrap();
        assert_eq!(
            list(&fixture.0, &reader, &Parameters::default())
                .await
                .unwrap()["nowPlaying"]["entry"],
            json!([])
        );
        assert_eq!(
            list(&fixture.0, &alice, &Parameters::default())
                .await
                .unwrap_err()
                .code,
            44
        );
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
    });
}

#[test]
fn now_playing_refuses_auditors_unknown_songs_and_ambiguous_reports() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let token = super::super::test_support::key(&fixture, "auditor");
        let auditor = authentication::authenticate(
            &fixture.0,
            &Parameters::from_pairs(&[("apiKey", &token)]),
        )
        .await
        .unwrap();
        assert_eq!(
            report(
                &fixture.0,
                &auditor,
                &Parameters::from_pairs(&[("id", "song"), ("c", "test")])
            )
            .await
            .unwrap_err()
            .code,
            50
        );
        let token = super::super::test_support::key(&fixture, "alice");
        let alice = authentication::authenticate(
            &fixture.0,
            &Parameters::from_pairs(&[("apiKey", &token)]),
        )
        .await
        .unwrap();
        for fields in [
            vec![("id", "missing"), ("c", "test")],
            vec![("id", "a"), ("id", "b"), ("c", "test")],
            vec![("id", "a"), ("time", "-1"), ("c", "test")],
        ] {
            assert!(
                report(&fixture.0, &alice, &Parameters::from_pairs(&fields))
                    .await
                    .is_err()
            );
        }
        assert!(fixture.0.subsonic.now_playing.lock().unwrap().is_empty());
    });
}
