use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};

#[test]
fn annotations_share_exact_cli_edges_and_refuse_cross_owner_or_stale_writes() {
    let fixture = Fixture::new();
    let (artist, release, id, different) = {
        let mut held = fixture.0.catalog.blocking_write();
        let catalog = held.as_mut().unwrap();
        for kind in ["discography", "credit:producer"] {
            catalog.relations.push(aede_core::model::Relation {
                source_kind: EntityKind::Artist,
                source_id: 0,
                target_kind: EntityKind::Release,
                target_id: 0,
                kind: kind.into(),
                weight: 1,
                source: "tags".into(),
            });
        }
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        let artist = EntityRef::of(catalog, EntityKind::Artist, 0).unwrap();
        let release = EntityRef::of(catalog, EntityKind::Release, 0).unwrap();
        let edges = graph::edges(catalog, &Sources::default());
        let find = |kind| {
            edges
                .iter()
                .find(|edge| {
                    edge.reference.kind == kind
                        && edge.reference.source == artist
                        && edge.reference.target == release
                })
                .unwrap()
                .reference
                .id()
        };
        (
            artist.to_token(),
            release.to_token(),
            find("discography"),
            find("credit:producer"),
        )
    };
    let rt = test_runtime();
    let (address, server) = rt.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    let auditor = login(address, "auditor");
    let route = format!("/api/me/v1/relation-annotations?ref={}", encoded(&artist));
    let reverse = format!("/api/me/v1/relation-annotations?ref={}", encoded(&release));
    let target = format!("{route}&id={id}");
    let index = "/api/me/v1/relation-annotations?offset=0";
    let change =
        r#"{"expected":{"note":null,"tags":[]},"value":{"note":"Livret","tags":["À vérifier"]}}"#;
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    assert_eq!(http(address, "GET", index, None, "").0, 401);
    assert_eq!(http(address, "PUT", &target, Some(&auditor), change).0, 403);
    let saved = http(address, "PUT", &target, Some(&alice), change);
    assert_eq!(saved.0, 200, "{}", saved.1);
    assert_eq!(saved.1["annotation"]["note"], "Livret");
    assert_eq!(http(address, "PUT", &target, Some(&alice), change).0, 409);
    let path = user::user_path(&fixture.0.data_dir);
    let before = std::fs::read(&path).unwrap();
    for (expected, value) in [
        (vec!["À vérifier"], vec!["replacement", "replacement"]),
        (vec!["À vérifier", "À vérifier"], vec!["replacement"]),
    ] {
        let body = serde_json::json!({
            "expected": {"note":"Livret", "tags":expected},
            "value": {"note":"Changed", "tags":value}
        });
        let (status, reply, _) = http(address, "PUT", &target, Some(&alice), &body.to_string());
        assert_eq!(status, 400, "{reply}");
        assert_eq!(reply["error"]["code"], "invalid_body");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    let alice_index = {
        let _reader = StoreLock::try_read(&fixture.0.data_dir).unwrap();
        http(address, "GET", index, Some(&alice), "")
    };
    assert_eq!(alice_index.0, 200);
    assert!(alice_index.1["reference"].is_null());
    assert_eq!(alice_index.1["total"], 1);
    assert_eq!(alice_index.1["items"][0]["id"], id);
    assert_eq!(alice_index.1["items"][0]["available"], true);
    assert_eq!(
        alice_index.1["items"][0]["annotation"]["tags"][0],
        "À vérifier"
    );
    assert_eq!(http(address, "GET", index, Some(&bob), "").1["total"], 0);

    for (token, path, expected) in [
        (&alice, &route, Some("Livret")),
        (&alice, &reverse, Some("Livret")),
        (&bob, &route, None),
    ] {
        let page = http(address, "GET", path, Some(token), "");
        assert_eq!(page.0, 200, "{}", page.1);
        let items = page.1["items"].as_array().unwrap();
        let exact = |wanted: &str| items.iter().find(|row| row["id"] == wanted).unwrap();
        assert_eq!(exact(&id)["annotation"]["note"].as_str(), expected);
        assert!(exact(&different)["annotation"].is_null());
    }
    let clear =
        r#"{"expected":{"note":"Livret","tags":["À vérifier"]},"value":{"note":null,"tags":[]}}"#;
    let indexed_target = format!("/api/me/v1/relation-annotations?id={id}");
    assert_eq!(
        http(address, "PUT", &indexed_target, Some(&bob), clear).0,
        404
    );
    let cleared = http(address, "PUT", &indexed_target, Some(&alice), clear);
    assert_eq!(cleared.0, 200);
    assert!(cleared.1["annotation"].is_null());
    assert_eq!(http(address, "GET", index, Some(&alice), "").1["total"], 0);
    assert!(
        user::load(&user::user_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap()
            .relation_annotations
            .is_empty()
    );
    assert_eq!(http(address, "PUT", &target, Some(&alice), change).0, 200);
    {
        let _writer = StoreLock::try_acquire(&fixture.0.data_dir).unwrap();
        let mut data = user::load(&path).unwrap().unwrap();
        let mut duplicate = data.relation_annotations[0].clone();
        duplicate.note = Some("Note importée".into());
        duplicate.updated_at += 1;
        data.relation_annotations.push(duplicate);
        user::save(&data, &path).unwrap();
    }
    let (_, page, _) = http(address, "GET", index, Some(&alice), "");
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["annotation"]["note"], "Livret");
    let edit = r#"{"expected":{"note":"Livret","tags":["À vérifier"]},"value":{"note":"Pochette","tags":["À vérifier"]}}"#;
    assert_eq!(
        http(address, "PUT", &indexed_target, Some(&alice), edit).0,
        200
    );
    let clear = clear.replace("Livret", "Pochette");
    for path in [&target, &indexed_target] {
        assert_eq!(http(address, "PUT", path, Some(&alice), &clear).0, 409);
    }
    let data = user::load(&path).unwrap().unwrap();
    let notes: Vec<_> = data
        .relation_annotations
        .iter()
        .map(|row| row.note.as_deref())
        .collect();
    assert_eq!(notes, [Some("Pochette"), Some("Note importée")]);
    server.abort();
}

#[test]
fn index_preserves_an_unavailable_link_without_exposing_it_in_a_supervised_view() {
    let reference = RelationRef {
        source: EntityRef::parse_token("artist:unavailable artist").unwrap(),
        kind: "credit:producer".into(),
        target: EntityRef::parse_token("release:unavailable release").unwrap(),
        provenance: "tags".into(),
        source_id: None,
    };
    let mut data = UserData::default();
    data.relation_entry("alice", &reference, 10).note = Some("Saved context".into());
    let catalog = Catalog::default();
    let sources = Sources::default();
    let (count, rows) = annotated(&catalog, &sources, &data, "alice", false, 0);
    assert_eq!(count, 1);
    assert_eq!(rows[0]["id"], reference.id());
    assert_eq!(rows[0]["available"], false);
    assert_eq!(rows[0]["annotation"]["note"], "Saved context");
    assert_eq!(annotated(&catalog, &sources, &data, "alice", true, 0).0, 0);
    let (total, rows) = annotated(&catalog, &sources, &data, "alice", false, LIMIT);
    assert_eq!(total, 1);
    assert!(rows.is_empty());
}
