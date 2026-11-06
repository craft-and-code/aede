use super::*;
use crate::test_support::{encoded, json_response, start_server, test_runtime};
use aede_core::sources::{ReviewDecision, SourceRecord, SourceReview};

const RECORDING: &str = "11111111-1111-4111-8111-111111111111";
const PERFORMER: &str = "22222222-2222-4222-8222-222222222222";

fn claim(catalog: &Catalog, track: u32, recording: &str, fetched_at: u64) -> SourceRecord {
    let response = aede_core::json::parse(&format!(r#"{{"id":"{recording}","relations":[
      {{"target-type":"artist","type":"instrument","type-id":"instrument-type","id":"keyboard-relation","target-credit":"Guest player","attributes":["keyboard"],"attribute-credits":{{"keyboard":"electric piano"}},"begin":"1991","end":"1992","ordering-key":2,"artist":{{"id":"{PERFORMER}","name":"Player"}}}},
      {{"target-type":"artist","type":"producer","artist":{{"id":"33333333-3333-4333-8333-333333333333","name":"Producer"}}}},
      {{"target-type":"work","type":"performance","work":{{"id":"44444444-4444-4444-8444-444444444444","title":"Composition","relations":[{{"target-type":"artist","type":"composer","artist":{{"id":"55555555-5555-4555-8555-555555555555","name":"Writer"}}}}]}}}}
    ]}}"#)).unwrap();
    SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Track, track)
            .unwrap()
            .key,
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(recording.into()),
        fetched_at,
        confidence: Confidence::Identified,
        facts: Facts::Track(aede_core::musicbrainz::recording(&response).unwrap().facts),
    }
}

#[test]
fn track_projects_trusted_recording_and_work_credits_without_mutating_local_facts() {
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (wanted, other, local_artist, mut held, original_counts) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.recordings[1].mbid = Some("other-recording".into());
            catalog.artists[0].mbid = Some(PERFORMER.into());
            let mut held = Sources::default();
            held.set(claim(catalog, 0, RECORDING, 10));
            let mut other = claim(catalog, 1, "other-recording", 20);
            if let Facts::Track(facts) = &mut other.facts {
                facts.credits.clear();
            }
            held.set(other);
            (
                EntityRef::of(catalog, EntityKind::Track, 0)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Track, 2)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Artist, 0)
                    .unwrap()
                    .to_token(),
                held,
                (catalog.artists.len(), catalog.credits.len()),
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let shared = state.clone();
        let (address, server) = start_server(state).await;
        let url = format!("/api/v1/track?ref={}", encoded(&wanted));
        let detail = json_response(address, &url);
        assert_eq!(detail["credit_status"], "credited");
        let rows = detail["external_credits"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            3,
            "duplicate work observations retain one latest assertion"
        );
        let player = rows.iter().find(|c| c["role"] == "instrument").unwrap();
        assert_eq!(player["reference"], local_artist);
        assert_eq!(player["artist_mbid"], PERFORMER);
        assert_eq!(player["credited_as"], "Guest player");
        assert_eq!(player["attributes"][0]["name"], "keyboard");
        assert_eq!(player["attributes"][0]["credited_as"], "electric piano");
        assert_eq!(player["began"], "1991");
        assert_eq!(player["order"], 2);
        assert_eq!(player["fetched_at"], 10);
        assert_eq!(player["source"], "musicbrainz");
        assert!(player["work"].is_null());
        let writer = rows.iter().find(|c| c["role"] == "composer").unwrap();
        assert!(writer["reference"].is_null());
        assert_eq!(writer["work"]["title"], "Composition");
        assert_eq!(writer["fetched_at"], 20);
        let relations = json_response(
            address,
            &format!("/api/v1/relations?ref={}", encoded(&wanted)),
        );
        let edges = relations["items"].as_array().unwrap();
        assert!(edges.iter().any(|edge| {
            edge["title"] == "Writer"
                && edge["reason"] == "work_credits"
                && edge["evidence"][0]["reference"] == writer["work"]["reference"]
        }));
        assert!(edges.iter().any(|edge| {
            edge["reference"] == local_artist && edge["reason"] == "recording_credits"
        }));
        assert_eq!(
            detail["credits"].as_array().unwrap().len(),
            original_counts.1
        );
        assert_eq!(
            json_response(address, &format!("/api/v1/track?ref={}", encoded(&other)))
                ["external_credits"],
            serde_json::json!([])
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        {
            let catalog = shared.catalog.read().await;
            let catalog = catalog.as_ref().unwrap();
            assert_eq!(
                (catalog.artists.len(), catalog.credits.len()),
                original_counts
            );
        }
        {
            let mut guard = shared.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.artists[1].name = "Producer".into();
            catalog.artists[1].mbid = Some(PERFORMER.into());
        }
        let ambiguous = json_response(address, &url);
        assert!(
            ambiguous["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["reference"].is_null()),
            "a homonym or duplicate artist identifier must not select a local identity"
        );
        {
            let mut guard = shared.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.artists[1].mbid = None;
            catalog.recordings[0].mbid = Some("changed-recording".into());
        }
        let changed = json_response(address, &url);
        assert!(
            changed["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["work"].is_object()),
            "an identity-conflicting observation cannot lend direct recording credits"
        );
        shared.catalog.write().await.as_mut().unwrap().recordings[0].mbid = Some(RECORDING.into());
        let empty = Sources::default();
        sources::save(&empty, &path).unwrap();
        assert_eq!(json_response(address, &url)["credit_status"], "waiting");
        for record in &mut held.records {
            record.confidence = Confidence::Matched(90);
        }
        sources::save(&held, &path).unwrap();
        assert_eq!(json_response(address, &url)["credit_status"], "untrusted");
        assert_eq!(
            json_response(address, &url)["external_credits"],
            serde_json::json!([])
        );
        let record = held
            .records
            .iter()
            .find(|r| r.source_id.as_deref() == Some(RECORDING))
            .unwrap();
        let mut review = SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: ReviewDecision::Accepted,
            reviewed_at: 30,
        };
        held.set_review(review.clone());
        sources::save(&held, &path).unwrap();
        assert_eq!(
            json_response(address, &url)["external_credits"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        review.decision = ReviewDecision::Rejected;
        held.set_review(review.clone());
        sources::save(&held, &path).unwrap();
        assert_eq!(
            json_response(address, &url)["external_credits"],
            serde_json::json!([])
        );
        review.decision = ReviewDecision::Accepted;
        held.set_review(review);
        {
            let guard = shared.catalog.read().await;
            let catalog = guard.as_ref().unwrap();
            let relation = aede_core::graph::edges(catalog, &held)
                .into_iter()
                .find(|edge| edge.reference.kind == "credit:instrument")
                .unwrap()
                .reference;
            held.exclude_credit(relation, 40);
        }
        sources::save(&held, &path).unwrap();
        let detail = json_response(address, &url);
        assert_eq!(detail["external_credits"].as_array().unwrap().len(), 2);
        assert!(detail["external_credits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["role"] != "instrument"));
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[tokio::test]
async fn corrupt_source_metadata_does_not_block_explicit_playback_clock_preparation() {
    use tower::ServiceExt;
    let state = super::tests::fixture().await;
    let dir = state.data_dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(sources::sources_path(&dir), "invalid source document").unwrap();
    assert!(sources::load(&sources::sources_path(&dir)).is_err());
    let wanted = {
        let guard = state.catalog.read().await;
        EntityRef::of(guard.as_ref().unwrap(), EntityKind::Track, 0)
            .unwrap()
            .to_token()
    };
    let app = super::routes().with_state(state);
    let request = |prepare: bool| {
        let mut request = Request::builder().uri(format!("/api/v1/track?ref={}", encoded(&wanted)));
        if prepare {
            request = request.header("x-aede-playback-preparation", "1");
        }
        request.body(axum::body::Body::empty()).unwrap()
    };
    assert_eq!(
        app.clone().oneshot(request(false)).await.unwrap().status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    let response = app.oneshot(request(true)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["reference"], wanted);
    assert!(body.get("external_credits").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn album_projects_only_the_exact_edition_and_keeps_both_dates_distinct() {
    const EDITION: &str = "66666666-6666-4666-8666-666666666666";
    const EDITION_ARTIST: &str = "99999999-9999-4999-8999-999999999999";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (wanted, other, mut held) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            let release = &mut catalog.releases[0];
            release.date = Some("2018-03-14".into());
            release.media = Some("CD".into());
            release.catalog_number = Some("HC-102".into());
            release.barcode = Some("0888072015200".into());
            release.mbid = Some(EDITION.into());
            catalog.recordings[0].mbid = Some(RECORDING.into());
            let wanted = EntityRef::of(catalog, EntityKind::Release, 0).unwrap();
            let other = EntityRef::of(catalog, EntityKind::Release, 1).unwrap();
            let mut held = Sources::default();
            let track = claim(catalog, 0, RECORDING, 10);
            let Facts::Track(facts) = &track.facts else {
                unreachable!()
            };
            let mut producer = facts
                .credits
                .iter()
                .find(|c| c.role == "producer")
                .unwrap()
                .clone();
            producer.artist_name = "Edition producer".into();
            producer.artist_mbid = EDITION_ARTIST.into();
            held.set(SourceRecord {
                key: wanted.key.clone(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(EDITION.into()),
                fetched_at: 20,
                confidence: Confidence::Identified,
                facts: Facts::Release(sources::ReleaseFacts {
                    edition_mbid: Some(EDITION.into()),
                    first_released: Some("1980-07".into()),
                    relationships_complete: true,
                    credits: vec![producer],
                    ..Default::default()
                }),
            });
            held.set(track);
            (wanted.to_token(), other.to_token(), held)
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let (address, server) = start_server(state).await;
        let url = format!("/api/v1/album?ref={}", encoded(&wanted));
        let detail = json_response(address, &url);
        let edition = &detail["edition"];
        assert_eq!(edition["date"], "2018-03-14");
        assert_eq!(
            edition["first_release"],
            serde_json::json!({"date":"1980-07","source":"musicbrainz"})
        );
        assert_eq!(edition["media"], "CD");
        assert_eq!(edition["catalog_number"], "HC-102");
        assert_eq!(edition["barcode"], "0888072015200");
        assert_eq!(edition["release_mbid"], EDITION);
        assert_eq!(edition["credit_status"], "credited");
        assert_eq!(edition["external_credits"].as_array().unwrap().len(), 1);
        assert_eq!(edition["external_credits"][0]["name"], "Edition producer");
        assert!(edition["external_credits"][0]["work"].is_null());
        let contributor = edition["external_credits"][0]["contributor"]["reference"]
            .as_str()
            .unwrap();
        let relations = json_response(
            address,
            &format!("/api/v1/relations?ref={}", encoded(contributor)),
        );
        let items = relations["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["reference"], wanted);
        assert_eq!(items[0]["reason"], "edition_credits");
        assert_eq!(items[0]["detail"], "producer");
        assert_eq!(items[0]["source"], sources::MUSICBRAINZ);
        let appearances = json_response(
            address,
            &format!("/api/v1/music?ref={}&offset=0", encoded(contributor)),
        );
        assert_eq!(appearances["participations"]["total"], 0);
        assert_eq!(appearances["portrait"]["mbid"], EDITION_ARTIST);
        assert!(appearances["portrait"]["attribution"].is_null());
        let foreign = json_response(address, &format!("/api/v1/album?ref={}", encoded(&other)));
        assert_eq!(
            foreign["edition"]["external_credits"],
            serde_json::json!([])
        );
        let record = held
            .records
            .iter()
            .find(|row| row.source_id.as_deref() == Some(EDITION))
            .unwrap();
        held.set_review(SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: ReviewDecision::Rejected,
            reviewed_at: 30,
        });
        sources::save(&held, &path).unwrap();
        let rejected = json_response(address, &url);
        assert!(rejected["edition"]["first_release"].is_null());
        assert_eq!(
            rejected["edition"]["external_credits"],
            serde_json::json!([])
        );
        assert_eq!(rejected["edition"]["credits"], edition["credits"]);
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn contextual_initials_link_all_roles_on_the_exact_track_without_creating_an_alias() {
    use aede_core::model::Credit;
    const WRITER: &str = "55555555-5555-4555-8555-555555555555";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (track, artist, mut held) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.artists[1].name = "R. Example".into();
            catalog.credits.push(Credit {
                artist_id: 1,
                entity_kind: EntityKind::Track,
                entity_id: 0,
                role: "lyricist".into(),
                source: "tags".into(),
                credited_as: None,
                attributes: vec![],
                began: None,
                ended: None,
                order: None,
                source_id: None,
            });
            let mut fact = claim(catalog, 0, RECORDING, 10);
            let Facts::Track(facts) = &mut fact.facts else {
                unreachable!()
            };
            let mut writer = facts.works[0].credits[0].clone();
            writer.artist_name = "Randy Example".into();
            writer.role = "writer".into();
            facts.works[0].credits = vec![writer.clone()];
            writer.role = "instrument".into();
            facts.credits.push(writer);
            let mut held = Sources::default();
            held.set(fact);
            (
                EntityRef::of(catalog, EntityKind::Track, 0)
                    .unwrap()
                    .to_token(),
                EntityRef::of(catalog, EntityKind::Artist, 1)
                    .unwrap()
                    .to_token(),
                held,
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let shared = state.clone();
        let (address, server) = start_server(state).await;
        let url = format!("/api/v1/track?ref={}", encoded(&track));
        let detail = json_response(address, &url);
        let writer: Vec<_> = detail["external_credits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["artist_mbid"] == WRITER)
            .collect();
        assert_eq!(writer.len(), 2);
        assert!(writer.iter().all(|row| row["reference"] == artist));
        let artist_page =
            json_response(address, &format!("/api/v1/artist?ref={}", encoded(&artist)));
        let contributions = &artist_page["credit_contributions"]["tracks"];
        assert_eq!(contributions["total"], 1);
        assert_eq!(contributions["items"][0]["reference"], track);
        assert_eq!(
            contributions["items"][0]["roles"],
            serde_json::json!(["instrument", "lyricist", "writer"])
        );
        {
            let guard = shared.catalog.read().await;
            assert!(guard.as_ref().unwrap().artists[1].mbid.is_none());
        }
        let Facts::Track(facts) = &mut held.records[0].facts else {
            unreachable!()
        };
        let mut rival = facts.works[0].credits[0].clone();
        rival.artist_mbid = "77777777-7777-4777-8777-777777777777".into();
        rival.artist_name = "Robert Example".into();
        facts.works[0].credits.push(rival);
        sources::save(&held, &path).unwrap();
        let ambiguous = json_response(address, &url);
        assert!(
            ambiguous["external_credits"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["artist_mbid"] == WRITER)
                .all(|row| row["reference"].is_null())
        );
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn artist_memberships_keep_distinct_periods_and_track_versions_keep_identity_and_trust() {
    use aede_core::model::{AudioFile, CreditAttribute};
    use aede_core::sources::{ArtistFacts, Membership, Side};
    const LIVE: &str = "77777777-7777-4777-8777-777777777777";
    const GROUP: &str = "88888888-8888-4888-8888-888888888888";
    const EXTERNAL: &str = "99999999-9999-4999-8999-999999999999";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (selected, reissue, live, group, player, mut held) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.recordings[0].mbid = Some(RECORDING.into());
            catalog.recordings[2].mbid = Some(LIVE.into());
            catalog.artists[0].mbid = Some(GROUP.into());
            catalog.artists[1].mbid = Some(PERFORMER.into());
            for artist_id in [0, 1] {
                catalog.credits.push(aede_core::model::Credit {
                    artist_id,
                    entity_kind: EntityKind::Track,
                    entity_id: 0,
                    role: "instrument".into(),
                    credited_as: None,
                    attributes: Vec::new(),
                    began: None,
                    ended: None,
                    order: None,
                    source: "tags".into(),
                    source_id: None,
                });
            }
            aede_core::model::rebuild_relations(catalog);
            catalog.files.push(AudioFile {
                id: 3,
                path: "/music/reissue/01.flac".into(),
                ..Default::default()
            });
            let mut placement = catalog.tracks[0].clone();
            placement.id = 3;
            placement.file_id = 3;
            placement.release_id = Some(1);
            catalog.tracks.push(placement);
            catalog.recordings[0].track_ids.push(3);
            catalog.releases[1].track_ids.push(3);

            let mut held = Sources::default();
            held.set(claim(catalog, 0, RECORDING, 10));
            let mut version = claim(catalog, 2, LIVE, 20);
            let Facts::Track(facts) = &mut version.facts else {
                unreachable!()
            };
            facts.works[0].attributes.push(CreditAttribute {
                id: None,
                name: "live".into(),
                value: None,
                credited_as: None,
            });
            held.set(version);
            held.set(SourceRecord {
                key: catalog.artists[0].key.clone(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(GROUP.into()),
                fetched_at: 20,
                confidence: Confidence::Identified,
                facts: Facts::Artist(ArtistFacts {
                    members: [
                        (PERFORMER, "Player", "1980", Some("1983")),
                        (PERFORMER, "Player", "1997", None),
                        (EXTERNAL, "Visiting player", "2000", None),
                    ]
                    .into_iter()
                    .map(|(mbid, name, began, ended)| Membership {
                        mbid: mbid.into(),
                        name: name.into(),
                        side: Side::Player,
                        kind: "member of band".into(),
                        attributes: vec!["keyboard".into()],
                        began: Some(began.into()),
                        ended: ended.map(str::to_owned),
                        over: Some(ended.is_some()),
                        credited_as: None,
                        relation_id: None,
                        role_id: None,
                        direction: None,
                    })
                    .collect(),
                    ..Default::default()
                }),
            });
            let r = |kind, id| EntityRef::of(catalog, kind, id).unwrap().to_token();
            (
                r(EntityKind::Track, 0),
                r(EntityKind::Track, 3),
                r(EntityKind::Track, 2),
                r(EntityKind::Artist, 0),
                r(EntityKind::Artist, 1),
                held,
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&held, &path).unwrap();
        let shared = state.clone();
        let (address, server) = start_server(state).await;
        let artist = json_response(address, &format!("/api/v1/artist?ref={}", encoded(&group)));
        assert_eq!(artist["memberships"]["total"], 3);
        let rows = artist["memberships"]["items"].as_array().unwrap();
        assert!(
            rows[..2]
                .iter()
                .all(|row| row["reference"] == player && row["side"] == "member")
        );
        assert_eq!(rows[0]["ended"], "1983");
        assert_eq!(rows[1]["began"], "1997");
        assert_eq!(rows[1]["over"], false);
        assert!(rows[2]["reference"].is_null());
        let member_ref = rows[2]["contributor"]["reference"].as_str().unwrap();
        assert_eq!(member_ref, format!("artist:mbid:{EXTERNAL}"));
        let profile = json_response(
            address,
            &format!("/api/v1/music?ref={}", encoded(member_ref)),
        );
        assert_eq!(profile["title"], "Visiting player");
        assert_eq!(profile["groups"], serde_json::json!([]));
        let appearances = |reference: &str, offset: usize| {
            json_response(
                address,
                &format!("/api/v1/music?ref={}&offset={offset}", encoded(reference)),
            )
        };
        let local = appearances(&player, 0);
        let items = local["participations"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["kind"], "album");
        assert_eq!(items[1]["kind"], "album");
        assert_eq!(items[2]["kind"], "track");
        assert_eq!(items[2]["reference"], reissue);
        assert_eq!(
            appearances(&player, 2)["participations"]["items"],
            serde_json::json!([items[2]])
        );
        assert_eq!(appearances(member_ref, 0)["participations"]["total"], 0);
        {
            let mut guard = shared.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            for name in ["Visiting player", "Visitor credited under another spelling"] {
                catalog.artists.push(aede_core::model::Artist {
                    id: catalog.artists.len() as u32,
                    name: name.into(),
                    key: aede_core::text::normalize(name),
                    mbid: Some(EXTERNAL.into()),
                    ..Default::default()
                });
            }
            let mut visit = claim(catalog, 0, RECORDING, 21);
            let Facts::Track(facts) = &mut visit.facts else {
                unreachable!()
            };
            let mut credit = facts.credits[0].clone();
            credit.artist_mbid = EXTERNAL.into();
            credit.artist_name = "Visiting player".into();
            credit.relation_id = Some("visiting-player".into());
            facts.credits.push(credit);
            held.set(visit);
        }
        sources::save(&held, &path).unwrap();
        let artist = json_response(address, &format!("/api/v1/artist?ref={}", encoded(&group)));
        let visitor = &artist["memberships"]["items"][2];
        assert!(visitor["reference"].is_null());
        assert_eq!(visitor["contributor"]["reference"], member_ref);
        let visit = appearances(member_ref, 0);
        assert!(visit["artist"].is_null());
        assert_eq!(visit["title"], "Visiting player");
        assert_eq!(visit["participations"]["total"], 2);
        assert_eq!(visit["participations"]["items"][0]["kind"], "album");
        assert_eq!(visit["participations"]["items"][1]["reference"], reissue);
        let relations = |reference: &str| {
            json_response(
                address,
                &format!("/api/v1/relations?ref={}", encoded(reference)),
            )
        };
        let band_links = relations(&group);
        let collaborators = band_links["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["reason"] == "collaborators" && row["reference"] == player)
            .unwrap();
        assert_eq!(collaborators["evidence"][0]["reference"], selected);
        assert!(
            band_links["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "members"
                    && row["reference"] == member_ref
                    && row["source"] == sources::MUSICBRAINZ
                    && row["detail"].as_str().unwrap().contains("2000"))
        );
        assert!(
            relations(member_ref)["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "complete_album")
        );
        let track_links = relations(&selected);
        let member_links = relations(member_ref);
        assert!(member_links["items"].as_array().unwrap().iter().any(|row| {
            row["reason"] == "bands"
                && row["reference"] == group
                && row["source"] == sources::MUSICBRAINZ
                && row["detail"].as_str().unwrap().contains("2000")
        }));
        assert!(
            track_links["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "recording_credits"
                    && row["reference"] == member_ref
                    && row["source"] == sources::MUSICBRAINZ)
        );
        assert!(
            track_links["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["reason"] == "same_recording" && row["reference"] == reissue)
        );
        let url = format!("/api/v1/track?ref={}", encoded(&selected));
        let detail = json_response(address, &url);
        let versions = &detail["track_versions"];
        assert_eq!(versions["same_recording"]["total"], 1);
        assert_eq!(versions["same_recording"]["items"][0]["reference"], reissue);
        assert_eq!(versions["same_work"]["total"], 1);
        assert_eq!(versions["same_work"]["items"][0]["reference"], live);
        assert_eq!(
            versions["same_work"]["items"][0]["qualifiers"],
            serde_json::json!(["live"])
        );
        let rejected = held
            .records
            .iter()
            .find(|row| row.source_id.as_deref() == Some(LIVE))
            .unwrap();
        held.set_review(SourceReview {
            entity: rejected.entity(),
            source: rejected.source.clone(),
            source_id: rejected.source_id.clone(),
            decision: ReviewDecision::Rejected,
            reviewed_at: 30,
        });
        sources::save(&held, &path).unwrap();
        assert_eq!(
            json_response(address, &url)["track_versions"]["same_work"]["total"],
            0
        );
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn music_cards_follow_trusted_parent_works_contributors_and_exact_editions() {
    use aede_core::sources::WorkParentLink;
    const CHILD: &str = "44444444-4444-4444-8444-444444444444";
    const PARENT: &str = "66666666-6666-4666-8666-666666666666";
    const FIRST: &str = "77777777-7777-4777-8777-777777777777";
    const LIVE: &str = "88888888-8888-4888-8888-888888888888";
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (mut sources, track, release_group) = {
            let mut guard = state.catalog.write().await;
            let c = guard.as_mut().unwrap();
            c.recordings[0].mbid = Some(RECORDING.into());
            c.recordings[2].mbid = Some(LIVE.into());
            c.recordings[0].isrc = Some("USABC2600001".into());
            c.release_groups[0].release_ids = vec![0, 2];
            let mut sources = Sources::default();
            for (placement, recording, id, order) in [(0, RECORDING, CHILD, 2), (2, LIVE, FIRST, 1)]
            {
                let mut source = claim(c, placement, recording, 10);
                let Facts::Track(facts) = &mut source.facts else {
                    unreachable!()
                };
                facts.works[0].mbid = id.into();
                facts.works[0].parents.push(WorkParentLink {
                    mbid: PARENT.into(),
                    title: "Suite pour ensemble".into(),
                    order: Some(order),
                    ..Default::default()
                });
                sources.set(source);
            }
            (
                sources,
                EntityRef::of(c, EntityKind::Track, 0).unwrap().to_token(),
                EntityRef::of(c, EntityKind::ReleaseGroup, 0)
                    .unwrap()
                    .to_token(),
            )
        };
        let path = sources::sources_path(&dir);
        sources::save(&sources, &path).unwrap();
        let (address, server) = start_server(state).await;
        let read = |r: &str| json_response(address, &format!("/api/v1/music?ref={}", encoded(r)));
        let track_detail =
            json_response(address, &format!("/api/v1/track?ref={}", encoded(&track)));
        let performer = track_detail["external_credits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|credit| credit["artist_mbid"] == PERFORMER)
            .unwrap();
        let artist_ref = performer["contributor"]["reference"].as_str().unwrap();
        let person = read(artist_ref);
        assert_eq!(person["title"], "Player");
        assert_eq!(person["roles"], serde_json::json!(["instrument"]));
        assert_eq!(person["groups"][0]["total"], 2);
        assert_eq!(person["groups"][2]["kind"], "editions");
        assert_eq!(person["groups"][2]["total"], 2);
        let appearances = json_response(
            address,
            &format!("/api/v1/music?ref={}&offset=0", encoded(artist_ref)),
        );
        assert_eq!(appearances["participations"]["total"], 2);
        assert_eq!(appearances["participations"]["items"][0]["kind"], "album");
        let recording = read(&format!("recording:{RECORDING}"));
        assert_eq!(recording["isrc"], "USABC2600001");
        assert_eq!(recording["groups"][0]["items"][0]["reference"], track);
        assert_eq!(
            recording["groups"][1]["items"][0]["reference"],
            format!("work:{CHILD}")
        );
        let work = read(&format!("work:{CHILD}"));
        assert_eq!(
            work["groups"][0]["items"][0]["reference"],
            format!("work:{PARENT}")
        );
        assert_eq!(work["external_credits"][0]["role"], "composer");
        let suite = read(&format!("work:{PARENT}"));
        assert_eq!(suite["groups"][1]["total"], 2);
        assert_eq!(
            suite["groups"][1]["items"][0]["reference"],
            format!("work:{FIRST}")
        );
        assert_eq!(
            suite["groups"][1]["items"][1]["reference"],
            format!("work:{CHILD}")
        );
        assert_eq!(read(&release_group)["groups"][0]["total"], 2);
        let record = sources
            .records
            .iter()
            .find(|row| row.source_id.as_deref() == Some(LIVE))
            .unwrap();
        sources.set_review(SourceReview {
            entity: record.entity(),
            source: record.source.clone(),
            source_id: record.source_id.clone(),
            decision: ReviewDecision::Rejected,
            reviewed_at: 20,
        });
        sources::save(&sources, &path).unwrap();
        assert_eq!(read(&format!("work:{PARENT}"))["groups"][1]["total"], 1);
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}
