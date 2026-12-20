use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::parental_test_support::{policy, save_policy};
use crate::test_support::{encoded, start_server, test_runtime};
use aede_core::model::Artist;
use aede_core::sources::TrackFacts;

#[cfg(unix)]
use crate::source_read_test_support as source_read;

#[cfg(unix)]
#[test]
fn m2_auth_audit_logout_during_artist_display_preparation_preserves_retained_sources() {
    let fixture = Fixture::new();
    let (artist, expected) = {
        let guard = fixture.0.catalog.blocking_read();
        let catalog = guard.as_ref().unwrap();
        let artist = EntityRef::of(catalog, EntityKind::Artist, 0).unwrap();
        (
            artist.clone(),
            artist_display(catalog.artist(0).unwrap(), &artist, &Sources::default()),
        )
    };
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: artist.key.clone(),
        source: "retained-provider".into(),
        source_id: Some("retained-identity".into()),
        fetched_at: 20,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts::default()),
    });
    let path = sources::sources_path(&fixture.0.data_dir);
    sources::save(&held, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let catalog_before = std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let body = json!({
        "reference":artist.to_token(),
        "expected":expected,
        "value":{"sort_name":"Reviewed filing name","aliases":["Reviewed alias"]}
    })
    .to_string();
    let response = source_read::logout_during_source_read(
        address,
        &admin,
        "PUT",
        "/api/admin/v1/artist-display",
        body.clone(),
        &fixture.0,
    );
    assert_eq!(response.0, 401, "{response:?}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap(),
        catalog_before
    );
    let fresh = login(address, "operator");
    assert_eq!(
        http(
            address,
            "PUT",
            "/api/admin/v1/artist-display",
            Some(&fresh),
            &body
        )
        .0,
        200,
        "a new authorized request can still apply the unchanged optimistic edit"
    );
    server.abort();
}

#[test]
fn catalogue_evidence_keeps_acoustic_claims_separate_and_edits_names_as_admin() {
    let fixture = Fixture::new();
    let (artist, track, expected, claim) = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        let artist = EntityRef::of(catalog, EntityKind::Artist, 0).unwrap();
        let track = EntityRef::of(catalog, EntityKind::Track, 0).unwrap();
        let expected = artist_display(catalog.artist(0).unwrap(), &artist, &Sources::default());
        let file = &mut catalog.files[catalog.tracks[0].file_id as usize];
        file.fingerprint = Some(aede_core::fingerprint::Fingerprint {
            data: "AQID".into(),
            seconds: 40,
        });
        let claim = SourceRecord {
            key: track.key.clone(),
            source: aede_core::acoustid::SOURCE.into(),
            source_id: Some("11111111-1111-4111-8111-111111111111".into()),
            fetched_at: file.mtime.saturating_sub(1),
            confidence: Confidence::Matched(93),
            facts: Facts::Track(TrackFacts {
                title: Some("Another retained title".into()),
                recording: Some("11111111-1111-4111-8111-111111111111".into()),
                score: Some(93),
                ..TrackFacts::default()
            }),
        };
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        (artist.to_token(), track.to_token(), expected, claim)
    };
    let mut held = Sources::default();
    held.set(claim);
    sources::save(&held, &sources::sources_path(&fixture.0.data_dir)).unwrap();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let user = login(address, "alice");
    let track_detail = format!("/api/v1/track?ref={}", encoded(&track));
    let track_provenance = format!("/api/v1/provenance?ref={}", encoded(&track));
    let (status, detail, _) = http(address, "GET", &track_detail, Some(&user), "");
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["acoustic_identity"]["fingerprint"]["data"], "AQID");
    assert_eq!(detail["acoustic_identity"]["acoustid"]["score"], 93);
    let (status, evidence, _) = http(address, "GET", &track_provenance, Some(&user), "");
    assert_eq!(status, 200, "{evidence}");
    assert_eq!(evidence["records"][0]["confidence"], "matched");
    assert_eq!(evidence["records"][0]["trusted"], false);
    assert_eq!(evidence["records"][0]["differences"][0]["field"], "title");
    let write = json!({
        "reference":artist,
        "expected":expected,
        "value":{"sort_name":"A carefully chosen sort name","aliases":["Fictional alias"]}
    })
    .to_string();
    let route = "/api/admin/v1/artist-display";
    assert_eq!(http(address, "PUT", route, Some(&user), &write).0, 403);
    for field in ["expected", "value"] {
        let mut positional: Value = serde_json::from_str(&write).unwrap();
        let display = &positional[field];
        positional[field] = json!([display["sort_name"], display["aliases"]]);
        let (status, refusal, _) =
            http(address, "PUT", route, Some(&admin), &positional.to_string());
        assert_eq!(status, 400, "{refusal}");
        assert_eq!(refusal["error"]["code"], "invalid_body");
    }
    let (status, reply, _) = http(address, "PUT", route, Some(&admin), &write);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(http(address, "PUT", route, Some(&admin), &write).0, 409);
    let artist_detail = format!("/api/v1/artist?ref={}", encoded(&artist));
    let (_, artist_detail, _) = http(address, "GET", &artist_detail, Some(&user), "");
    assert_eq!(artist_detail["sort_name"], "A carefully chosen sort name");
    assert_eq!(artist_detail["aliases"][0], "Fictional alias");
    let (_, result, _) = http(
        address,
        "GET",
        "/api/me/v1/global-search?kind=artists&q=Fictional%20alias",
        Some(&user),
        "",
    );
    assert_eq!(result["groups"]["artists"]["total"], 1, "{result}");
    server.abort();
}

#[test]
fn provenance_keeps_one_latest_observation_per_provider_for_equivalent_references() {
    let fixture = Fixture::new();
    let mbid = "22222222-2222-4222-8222-222222222222";
    let canonical = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.artists[0].mbid = Some(mbid.into());
        EntityRef::of(catalog, EntityKind::Artist, 0).unwrap()
    };
    let alias = format!("mbid:{mbid}");
    let mut held = Sources::default();
    for (provider, key, fetched_at, area) in [
        (sources::MUSICBRAINZ, canonical.key.as_str(), 10, "Older"),
        (sources::MUSICBRAINZ, alias.as_str(), 20, "Newer"),
        ("test-provider", canonical.key.as_str(), 15, "Canonical tie"),
        ("test-provider", alias.as_str(), 15, "Alias tie"),
    ] {
        held.set(SourceRecord {
            key: key.into(),
            source: provider.into(),
            source_id: Some(mbid.into()),
            fetched_at,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                area: Some(area.into()),
                ..Default::default()
            }),
        });
    }
    sources::save(&held, &sources::sources_path(&fixture.0.data_dir)).unwrap();
    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let user = login(address, "alice");
    let route = format!("/api/v1/provenance?ref={}", encoded(&canonical.to_token()));
    let (status, evidence, _) = http(address, "GET", &route, Some(&user), "");
    assert_eq!(status, 200, "{evidence}");
    assert_eq!(evidence["total"], 2);
    assert_eq!(evidence["records"][0]["facts"]["area"], "Newer");
    assert_eq!(evidence["records"][1]["facts"]["area"], "Canonical tie");
    let (status, refusal, _) = http(address, "GET", &route, Some(&user), "{}");
    assert_eq!(status, 400, "{refusal}");
    assert_eq!(refusal["error"]["code"], "invalid_body");
    let missing = "/api/v1/provenance?ref=artist%3Aabsent";
    let (status, refusal, _) = http(address, "GET", missing, Some(&user), "");
    assert_eq!(status, 404, "{refusal}");
    assert_eq!(refusal["error"]["code"], "entity_not_found");
    server.abort();
}

#[test]
fn acoustic_staleness_prefers_the_captured_query_over_the_file_timestamp() {
    let fixture = Fixture::new();
    let mut catalog = fixture.0.catalog.blocking_read().as_ref().unwrap().clone();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let file_id = catalog.tracks[0].file_id as usize;
    let captured = aede_core::fingerprint::Fingerprint {
        data: "AQID".into(),
        seconds: 40,
    };
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: track.key.clone(),
        source: aede_core::acoustid::SOURCE.into(),
        source_id: None,
        fetched_at: 4,
        confidence: Confidence::Matched(0),
        facts: Facts::Track(TrackFacts {
            acoustid_query: Some(aede_core::acoustid::query_key(
                &captured.data,
                captured.seconds,
            )),
            ..Default::default()
        }),
    });
    for (fingerprint, mtime, stale) in [
        (Some(captured.clone()), 5, false),
        (
            Some(aede_core::fingerprint::Fingerprint {
                seconds: 41,
                ..captured.clone()
            }),
            4,
            true,
        ),
        (
            Some(aede_core::fingerprint::Fingerprint {
                data: "AwID".into(),
                ..captured
            }),
            4,
            true,
        ),
        (None, 4, true),
    ] {
        catalog.files[file_id].fingerprint = fingerprint;
        catalog.files[file_id].mtime = mtime;
        let current = acoustic(&catalog, &held, &track, 0, false).unwrap();
        assert_eq!(current["acoustid"]["stale"], stale, "{current}");
    }
}

#[test]
fn provenance_withholds_provider_details_only_while_artist_filters_are_enabled() {
    let fixture = Fixture::new();
    let (track, blocked) = {
        let mut guard = fixture.0.catalog.blocking_write();
        let catalog = guard.as_mut().unwrap();
        catalog.artists.push(Artist {
            id: 1,
            key: "blocked guest".into(),
            name: "Blocked Guest".into(),
            ..Artist::default()
        });
        catalog.files[0].fingerprint = Some(aede_core::fingerprint::Fingerprint {
            data: "AQID".into(),
            seconds: 40,
        });
        (
            EntityRef::of(catalog, EntityKind::Track, 0).unwrap(),
            EntityRef::of(catalog, EntityKind::Artist, 1)
                .unwrap()
                .to_token(),
        )
    };
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: track.key.clone(),
        source: aede_core::acoustid::SOURCE.into(),
        source_id: Some("11111111-1111-4111-8111-111111111111".into()),
        fetched_at: 20,
        confidence: Confidence::Matched(90),
        facts: Facts::Track(TrackFacts {
            title: Some("Recording featuring Blocked Guest".into()),
            artists: vec!["Blocked Guest".into()],
            ..TrackFacts::default()
        }),
    });
    sources::save(&held, &sources::sources_path(&fixture.0.data_dir)).unwrap();

    let runtime = test_runtime();
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let admin = login(address, "operator");
    let alice = login(address, "alice");
    let route = format!("/api/v1/provenance?ref={}", encoded(&track.to_token()));
    save_policy(address, &admin, "alice", policy(vec![]));
    let (status, full, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{full}");
    assert_eq!(full["records"][0]["facts"]["artists"][0], "Blocked Guest");

    save_policy(address, &admin, "alice", policy(vec![&blocked]));
    let (status, filtered, _) = http(address, "GET", &route, Some(&alice), "");
    assert_eq!(status, 200, "{filtered}");
    assert!(
        !filtered.to_string().contains("Blocked Guest"),
        "{filtered}"
    );
    let row = &filtered["records"][0];
    assert_eq!(row["source"], aede_core::acoustid::SOURCE);
    assert_eq!(row["score"], 90);
    assert_eq!(row["details_withheld"], true);
    assert_eq!(row["facts"], json!({}));
    assert_eq!(row["differences"], json!([]));
    assert_eq!(row["source_id"], Value::Null);
    let detail_route = format!("/api/v1/track?ref={}", encoded(&track.to_token()));
    let (status, detail, _) = http(address, "GET", &detail_route, Some(&alice), "");
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["acoustic_identity"]["fingerprint"]["data"], "AQID");
    assert_eq!(detail["acoustic_identity"]["acoustid"], Value::Null);
    assert!(!detail.to_string().contains("Blocked Guest"), "{detail}");

    let (_, unrestricted, _) = http(address, "GET", &route, Some(&admin), "");
    assert_eq!(unrestricted, full);
    server.abort();
}
