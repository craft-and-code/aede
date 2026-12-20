use super::*;
use crate::accounts_test_support::{Fixture, http, login};

#[test]
fn external_sources_keep_sqlite_cold_even_with_an_artist_block_policy() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let mut rules = aede_core::parental::ParentalStore::default();
    rules
        .set_policy(
            &owner,
            serde_json::from_value(crate::parental_test_support::policy(vec!["artist:ac/dc"]))
                .unwrap(),
            0,
        )
        .unwrap();
    rules
        .save(&aede_core::parental::path(&state.data_dir))
        .unwrap();
    let legacy = store::catalog_path(&state.data_dir);
    let mut publication = runtime::storage_stamp(&legacy);
    *state.loaded_stamp.blocking_write() = publication;
    store::sqlite::migrate(&state.data_dir).unwrap();
    runtime.block_on(runtime::refresh_catalog(
        &legacy,
        state,
        &mut publication,
        &mut None,
    ));
    let (address, server) = runtime.block_on(crate::test_support::start_server(state.clone()));
    let token = login(address, "alice");
    let (status, response, _) = http(address, "GET", "/api/v1/status", Some(&token), "");
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["catalog_storage"], "sqlite");
    assert!(
        response["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|capability| capability == "external_listening_v1")
    );
    assert!(
        state.catalog.blocking_read().is_none(),
        "status loaded the graph"
    );
    let lease = "/api/me/v1/parental/lease";
    let (status, response, _) = http(
        address,
        "POST",
        lease,
        Some(&token),
        r#"{"action":"reserve","media":{"kind":"radio"},"seconds":10}"#,
    );
    assert_eq!(status, 403, "{response}");
    assert_eq!(response["error"]["code"], "parental_radio_blocked");
    assert!(
        state.catalog.blocking_read().is_none(),
        "radio lease loaded the graph"
    );
    let (status, grant, _) = http(
        address,
        "POST",
        lease,
        Some(&token),
        r#"{"action":"reserve","media":{"kind":"podcast","feed":"https://example.test/feed"},"seconds":10}"#,
    );
    assert_eq!(status, 200, "{grant}");
    assert_eq!(
        http(
            address,
            "POST",
            lease,
            Some(&token),
            &serde_json::json!({"action":"release","lease_id":grant["lease_id"],"consumed_ms":0})
                .to_string(),
        )
        .0,
        204
    );
    for (method, path, body) in [
        ("GET", "/api/me/v1/preferences", String::new()),
        (
            "PATCH",
            "/api/me/v1/preferences",
            r#"{"values":{"phemios.podcasts":{"feeds":[]}}}"#.into(),
        ),
        (
            "POST",
            "/api/me/v1/external-listening",
            serde_json::json!({
                "kind":"podcast","key":"https://example.test/feed","title":"Example podcast",
                "event_id":"external-visit","started_at":clock::now_seconds(),"duration_ms":5000
            })
            .to_string(),
        ),
    ] {
        let (status, response, _) = http(address, method, path, Some(&token), &body);
        assert_eq!(status, 200, "{response}");
        assert!(
            state.catalog.blocking_read().is_none(),
            "{path} loaded the graph"
        );
    }
    server.abort();
}

#[test]
fn external_measurements_are_private_idempotent_and_not_library_visits() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let accounts = fixture.accounts();
    let alice_owner = accounts.find("alice").unwrap().id.clone();
    let bob_owner = accounts.find("bob").unwrap().id.clone();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let input=serde_json::json!({"kind":"radio","key":"station-one","title":"Example radio","broadcasts":["Artist — Title"],"event_id":"session-one","started_at":clock::now_seconds(),"duration_ms":5000}).to_string();
    let path = "/api/me/v1/external-listening";
    assert_eq!(http(address, "POST", path, None, &input).0, 401);
    assert_eq!(http(address, "POST", path, Some(&auditor), &input).0, 403);
    for _ in 0..2 {
        let (status, answer, _) = http(address, "POST", path, Some(&alice), &input);
        assert_eq!(status, 200, "{answer}");
    }
    let data = user::load(&user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    assert_eq!(
        user::external::top(&data, &alice_owner, "radio", 5)[0].duration_ms,
        5000
    );
    assert!(user::external::top(&data, &bob_owner, "radio", 5).is_empty());
    assert!(user::external::top(&data, "alice", "radio", 5).is_empty());
    assert!(data.plays.is_empty());
    assert!(data.counts.is_empty());
    let mixed = "/api/me/v1/history?radio=true";
    let (status, answer, _) = http(address, "GET", mixed, Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["total"], 1);
    assert_eq!(
        answer["items"][0]["radio"]["broadcasts"][0],
        "Artist — Title"
    );
    assert_eq!(http(address, "GET", mixed, Some(&bob), "").1["total"], 0);
    assert_eq!(
        http(address, "GET", "/api/me/v1/history", Some(&alice), "").1["total"],
        0
    );
    let mut bad: serde_json::Value = serde_json::from_str(&input).unwrap();
    bad["owner"] = serde_json::json!("bob");
    assert_eq!(
        http(address, "POST", path, Some(&bob), &bad.to_string()).0,
        400
    );
    server.abort();
}

#[test]
fn unchanged_external_reports_do_not_republish_the_personal_store() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let route = "/api/me/v1/external-listening";
    let mut report = serde_json::json!({
        "kind":"radio", "key":"station-one", "title":"Example radio",
        "event_id":"visit-one", "started_at":clock::now_seconds(), "duration_ms":5000,
    });
    let post = |report: &serde_json::Value| {
        let (status, body, _) = http(address, "POST", route, Some(&alice), &report.to_string());
        assert_eq!(status, 200, "{body}");
    };
    post(&report);
    let path = user::user_path(&fixture.0.data_dir);
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_times(
        std::fs::FileTimes::new()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)),
    )
    .unwrap();
    let before = file.metadata().unwrap().modified().unwrap();
    drop(file);
    post(&report);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );

    report["broadcasts"] = serde_json::json!(["Late programme"]);
    post(&report);
    assert_ne!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
    let saved = user::load(&path).unwrap().unwrap();
    assert_eq!(saved.radio_history[0].broadcasts, ["Late programme"]);
    assert_eq!(saved.external_totals[0].duration_ms, 5000);
    server.abort();
}

#[test]
fn podcast_history_groups_before_pagination_and_keeps_older_clients_and_accounts_separate() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let now = clock::now_seconds();
    for (index, episode) in ["First episode", "Second episode", "First episode"]
        .iter()
        .enumerate()
    {
        let body = serde_json::json!({
            "kind": "podcast", "key": "feed-key", "title": "Example series",
            "event_id": format!("episode-{index}"), "started_at": now - 10 + index as u64,
            "duration_ms": 5000, "broadcasts": [episode],
        });
        let (status, answer, _) = http(
            address,
            "POST",
            "/api/me/v1/external-listening",
            Some(&alice),
            &body.to_string(),
        );
        assert_eq!(status, 200, "{answer}");
    }
    let mixed = "/api/me/v1/history?podcast=true&limit=1";
    let (status, answer, _) = http(address, "GET", mixed, Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["total"], 1);
    assert_eq!(answer["items"][0]["podcast"]["name"], "Example series");
    assert_eq!(
        answer["items"][0]["podcast"]["episodes"],
        serde_json::json!(["First episode", "Second episode"])
    );
    assert_eq!(answer["items"][0]["ms_played"], 15000);
    assert_eq!(http(address, "GET", mixed, Some(&bob), "").1["total"], 0);
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/history?radio=true",
            Some(&alice),
            ""
        )
        .1["total"],
        0
    );
    server.abort();
}

#[test]
fn podcast_history_accepts_delayed_episode_titles_without_recounting_or_restoring_visits() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let history = "/api/me/v1/history?podcast=true";
    let started_at = clock::now_seconds();
    let report = |duration_ms, broadcasts: &[&str]| {
        let body = serde_json::json!({
            "kind": "podcast", "key": "feed-key", "title": "Example series",
            "event_id": "same-visit", "started_at": started_at,
            "duration_ms": duration_ms, "broadcasts": broadcasts,
        });
        let (status, answer, _) = http(
            address,
            "POST",
            "/api/me/v1/external-listening",
            Some(&alice),
            &body.to_string(),
        );
        assert_eq!(status, 200, "{answer}");
    };

    report(1000, &[]);
    assert_eq!(
        http(address, "GET", history, Some(&alice), "").1["total"],
        0
    );
    report(1000, &["Episode title"]);
    report(2000, &[]);
    report(3000, &[]);
    report(2000, &["Delayed stale title"]);
    let (status, answer, _) = http(address, "GET", history, Some(&alice), "");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["total"], 1);
    assert_eq!(answer["items"][0]["ms_played"], 3000);
    assert_eq!(
        answer["items"][0]["podcast"]["episodes"],
        serde_json::json!(["Episode title"])
    );
    assert_eq!(http(address, "GET", history, Some(&bob), "").1["total"], 0);

    let (status, answer, _) = http(
        address,
        "DELETE",
        "/api/me/v1/history",
        Some(&alice),
        r#"{"confirm":true}"#,
    );
    assert_eq!(status, 200, "{answer}");
    report(4000, &["Episode title"]);
    assert_eq!(
        http(address, "GET", history, Some(&alice), "").1["total"],
        0
    );
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let stored = user::load(&user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    let totals = user::external::top(&stored, &owner, "podcast", 5);
    assert_eq!(totals[0].duration_ms, 4000);
    assert_eq!(totals[0].listens, 1);
    server.abort();
}

#[test]
fn external_history_uses_visit_order_within_the_same_second() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let started_at = clock::now_seconds();
    for kind in ["radio", "podcast"] {
        for (id, title) in [("z-first", "First"), ("a-second", "Second")] {
            let body = serde_json::json!({
                "kind": kind, "key": "same-source", "title": title,
                "event_id": format!("{kind}-{id}"), "started_at": started_at,
                "duration_ms": 1000, "broadcasts": [title],
            });
            let (status, answer, _) = http(
                address,
                "POST",
                "/api/me/v1/external-listening",
                Some(&alice),
                &body.to_string(),
            );
            assert_eq!(status, 200, "{answer}");
        }
    }
    let (status, radios, _) = http(
        address,
        "GET",
        "/api/me/v1/history?radio=true&limit=1",
        Some(&alice),
        "",
    );
    assert_eq!(status, 200, "{radios}");
    assert_eq!(radios["items"][0]["radio"]["visit"], "radio-a-second");
    let (status, podcasts, _) = http(
        address,
        "GET",
        "/api/me/v1/history?podcast=true&limit=1",
        Some(&alice),
        "",
    );
    assert_eq!(status, 200, "{podcasts}");
    assert_eq!(podcasts["items"][0]["podcast"]["name"], "Second");
    assert_eq!(
        podcasts["items"][0]["podcast"]["episodes"],
        serde_json::json!(["Second", "First"])
    );
    server.abort();
}

#[test]
fn video_visits_are_private_opt_in_and_cumulative() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let mut visit = serde_json::json!({
        "kind": "video", "key": "a".repeat(64), "event_id": "first-screening",
        "title": "Concert film", "artist": "Portishead", "album": "Magic Doors", "started_at": clock::now_seconds(),
        "duration_ms": 1000,
    });
    for duration in [1000, 8000, 8000] {
        visit["duration_ms"] = serde_json::json!(duration);
        let (status, body, _) = http(
            address,
            "POST",
            "/api/me/v1/external-listening",
            Some(&alice),
            &visit.to_string(),
        );
        assert_eq!(status, 200, "{body}");
    }
    let history = "/api/me/v1/history?video=true";
    let (status, body, _) = http(address, "GET", history, Some(&alice), "");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["total"], 1);
    let row = &body["items"][0];
    assert_eq!(row["video"]["artist"], "Portishead");
    assert_eq!(row["video"]["album"], "Magic Doors");
    assert_eq!(row["video"]["name"], "Concert film");
    assert_eq!(row["video"]["visit"], "first-screening");
    assert_eq!(row["ms_played"], 8000);
    assert!(row.get("track").is_none());
    assert!(row["video"].get("key").is_none());
    let mut next = visit.clone();
    next["event_id"] = serde_json::json!("second-screening");
    next["title"] = serde_json::json!("Second clip");
    next["duration_ms"] = serde_json::json!(3250);
    assert_eq!(
        http(
            address,
            "POST",
            "/api/me/v1/external-listening",
            Some(&alice),
            &next.to_string()
        )
        .0,
        200
    );
    let recent = http(
        address,
        "GET",
        &format!("{history}&limit=1"),
        Some(&alice),
        "",
    )
    .1;
    assert_eq!(recent["total"], 2);
    assert_eq!(recent["items"][0]["video"]["visit"], "second-screening");
    assert_eq!(recent["items"][0]["ms_played"], 3250);
    let older = http(
        address,
        "GET",
        &format!("{history}&offset=1&limit=1"),
        Some(&alice),
        "",
    )
    .1;
    assert_eq!(older["items"][0]["video"]["visit"], "first-screening");
    assert_eq!(older["items"][0]["ms_played"], 8000);
    assert_eq!(http(address, "GET", history, Some(&bob), "").1["total"], 0);
    let plain = "/api/me/v1/history";
    assert_eq!(http(address, "GET", plain, Some(&alice), "").1["total"], 0);
    assert_eq!(
        http(
            address,
            "DELETE",
            plain,
            Some(&alice),
            r#"{"confirm":true}"#
        )
        .0,
        200
    );
    assert_eq!(
        http(address, "GET", history, Some(&alice), "").1["total"],
        0
    );
    next["duration_ms"] = serde_json::json!(4000);
    assert_eq!(
        http(
            address,
            "POST",
            "/api/me/v1/external-listening",
            Some(&alice),
            &next.to_string()
        )
        .0,
        200
    );
    assert_eq!(
        http(address, "GET", history, Some(&alice), "").1["total"],
        0
    );
    server.abort();
}
