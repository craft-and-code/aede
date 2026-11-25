use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use aede_core::sources::{ArtistFacts, Confidence, Facts, KnownRelease, SourceRecord, Sources};
#[test]
fn missing_routes_keep_owner_decisions_reversible_without_changing_sources() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let mut catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    catalog.artists[0].mbid = Some("artist-id".into());
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: catalog.artists[0].key.clone(),
        source: aede_core::sources::MUSICBRAINZ.into(),
        source_id: Some("artist-id".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            discography: vec![KnownRelease {
                mbid: "12345678-1234-1234-1234-123456789abc".into(),
                title: "Unowned studio album".into(),
                first_released: Some("2001-02".into()),
                primary_type: Some("Album".into()),
                secondary_types: vec![],
            }],
            ..Default::default()
        }),
    });
    let path = aede_core::sources::sources_path(&fixture.0.data_dir);
    aede_core::sources::save(&sources, &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    let cover_query = format!(
        "/api/me/v1/missing/cover?artist={}&release_group=12345678-1234-1234-1234-123456789abc",
        crate::test_support::encoded(
            rows(&catalog, &sources, &UserData::default(), "local", true).unwrap()[0]["artist"]
                .as_str()
                .unwrap()
        )
    );
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let (status, page, _) = http(address, "GET", "/api/me/v1/missing", Some(&alice), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["year"], 2001);
    assert_eq!(http(address, "GET", &cover_query, Some(&alice), "").0, 204);
    assert_eq!(
        http(address, "POST", &cover_query, Some(&auditor), "").0,
        403
    );
    assert_eq!(http(address,"GET","/api/me/v1/missing/cover?artist=artist:unknown&release_group=12345678-1234-1234-1234-123456789abc",Some(&alice),"").0,404);
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/missing/cover?artist=artist:unknown&release_group=../private",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    let body = r#"{"release_group":"12345678-1234-1234-1234-123456789abc","set_aside":true}"#;
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&auditor), body).0,
        403
    );
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&alice), body).0,
        200
    );
    assert_eq!(
        http(address, "GET", "/api/me/v1/missing", Some(&alice), "").1["total"],
        0
    );
    assert_eq!(
        http(address, "GET", "/api/me/v1/missing", Some(&bob), "").1["total"],
        1
    );
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/missing?include_set_aside=true",
            Some(&alice),
            ""
        )
        .1["items"][0]["set_aside"],
        true
    );
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/me/v1/missing",
            Some(&alice),
            &body.replace("true", "false")
        )
        .0,
        200
    );
    assert_eq!(
        http(address, "GET", "/api/me/v1/missing", Some(&alice), "").1["total"],
        1
    );
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/missing?owner=bob",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(
        http(
            address,
            "GET",
            "/api/me/v1/missing?limit=201",
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(std::fs::read(path).unwrap(), original);
    let user_path = user::user_path(&fixture.0.data_dir);
    std::fs::write(&user_path, "{").unwrap();
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&alice), body).0,
        500
    );
    assert_eq!(std::fs::read_to_string(user_path).unwrap(), "{");
    server.abort();
}

#[test]
fn missing_decision_batches_are_atomic_bounded_private_and_reversible() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let mut catalog = fixture.0.catalog.blocking_read().clone().unwrap();
    catalog.artists[0].mbid = Some("artist-id".into());
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    let groups: Vec<_> = (0..200)
        .map(|index| format!("{index:08x}-1234-1234-1234-123456789abc"))
        .collect();
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: catalog.artists[0].key.clone(),
        source: aede_core::sources::MUSICBRAINZ.into(),
        source_id: Some("artist-id".into()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            discography: groups
                .iter()
                .enumerate()
                .map(|(index, group)| KnownRelease {
                    mbid: group.clone(),
                    title: format!("Unowned studio session {index}"),
                    first_released: Some("2001".into()),
                    primary_type: Some("Album".into()),
                    secondary_types: vec![],
                })
                .collect(),
            ..Default::default()
        }),
    });
    let sources_path = aede_core::sources::sources_path(&fixture.0.data_dir);
    aede_core::sources::save(&sources, &sources_path).unwrap();
    let original = std::fs::read(&sources_path).unwrap();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let status = http(address, "GET", "/api/v1/status", Some(&alice), "").1;
    assert!(
        status["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("missing_decision_batch_v1"))
    );
    let count = || {
        http(address, "GET", "/api/me/v1/missing", Some(&alice), "").1["total"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(count(), 200);
    let missing = "ffffffff-1234-1234-1234-123456789abc";
    let refused = json!({"release_groups": [&groups[0], missing], "set_aside": true}).to_string();
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&alice), &refused).0,
        404
    );
    assert_eq!(
        count(),
        200,
        "an invalid member must not save earlier decisions"
    );
    for payload in [
        json!({"release_groups": [], "set_aside": true}),
        json!({"release_groups": [&groups[0], &groups[0]], "set_aside": true}),
        json!({"release_groups": ["invalid"], "set_aside": true}),
        json!({"release_groups": &groups, "release_group": &groups[0], "set_aside": true}),
        json!({"release_groups": ([groups.clone(), vec![missing.into()]].concat()), "set_aside": true}),
    ] {
        assert_eq!(
            http(
                address,
                "PUT",
                "/api/me/v1/missing",
                Some(&alice),
                &payload.to_string()
            )
            .0,
            400
        );
        assert_eq!(count(), 200);
    }
    let hide = json!({"release_groups": &groups, "set_aside": true}).to_string();
    assert!(
        hide.len() < 16 * 1024,
        "batch retains the ordinary request envelope"
    );
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&auditor), &hide).0,
        403
    );
    for _ in 0..2 {
        let (status, saved, _) = http(address, "PUT", "/api/me/v1/missing", Some(&alice), &hide);
        assert_eq!(status, 200, "{saved}");
        assert_eq!(saved["release_groups"].as_array().unwrap().len(), 200);
        assert_eq!(count(), 0);
    }
    let data = user::load(&user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    assert_eq!(data.set_aside.len(), 200, "a repeated batch is idempotent");
    assert_eq!(
        http(address, "GET", "/api/me/v1/missing", Some(&bob), "").1["total"],
        200
    );
    let restore = json!({"release_groups": &groups, "set_aside": false}).to_string();
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&alice), &restore).0,
        200
    );
    assert_eq!(count(), 200);
    assert_eq!(std::fs::read(sources_path).unwrap(), original);
    let user_path = user::user_path(&fixture.0.data_dir);
    let mut full = user::load(&user_path).unwrap().unwrap();
    let owner = data.set_aside[0].owner.clone();
    full.set_aside = (0..4095)
        .map(|index| user::SetAside {
            owner: owner.clone(),
            release_group: format!("{:08x}-1234-1234-1234-123456789abc", index + 65536),
            title: "Previously hidden suggestion".into(),
            created_at: 1,
        })
        .collect();
    user::save(&full, &user_path).unwrap();
    let before = std::fs::read(&user_path).unwrap();
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&alice), &hide).0,
        400
    );
    assert_eq!(
        std::fs::read(&user_path).unwrap(),
        before,
        "capacity refusal must preserve every existing decision"
    );
    std::fs::write(&user_path, "{").unwrap();
    assert_eq!(
        http(address, "PUT", "/api/me/v1/missing", Some(&alice), &hide).0,
        500
    );
    assert_eq!(std::fs::read_to_string(user_path).unwrap(), "{");
    server.abort();
}
