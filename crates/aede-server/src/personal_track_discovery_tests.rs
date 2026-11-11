use super::*;
use aede_core::model::{Artist, AudioFile, Credit, CreditAttribute, Recording, Release, Work};

#[tokio::test]
async fn discovery_requires_a_named_account_and_an_exact_track() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server};
    let fixture = Fixture::new();
    let reference = {
        let held = fixture.0.catalog.read().await;
        let catalog = held.as_ref().unwrap();
        EntityRef::of(catalog, EntityKind::Track, catalog.tracks[0].id)
            .unwrap()
            .to_token()
    };
    let (address, server) = start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let route = format!(
            "/api/me/v1/presentation/track-discovery?ref={}",
            encoded(&reference)
        );
        assert_eq!(http(address, "GET", &route, None, "").0, 401);
        let (status, body, _) = http(address, "GET", &route, Some(&token), "");
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["reference"], reference);
        assert!(body["items"].is_array());
        let invalid = "/api/me/v1/presentation/track-discovery?ref=artist:unknown";
        assert_eq!(http(address, "GET", invalid, Some(&token), "").0, 400);
    })
    .await
    .unwrap();
    server.abort();
}

#[test]
fn reasons_use_exact_identity_and_skip_omissions_and_duplicate_recordings() {
    let recordings = [0, 1, 2, 1, 3, 4, 0, 5];
    let mut catalog = Catalog {
        tracks: recordings
            .iter()
            .enumerate()
            .map(|(id, &recording_id)| Track {
                id: id as Id,
                file_id: id as Id,
                recording_id,
                release_id: [0, 5].contains(&id).then_some(0),
                title: "Same title".into(),
                ..Default::default()
            })
            .collect(),
        files: (0..8)
            .map(|id| AudioFile {
                id,
                path: format!("/music/{id}.wav"),
                ..Default::default()
            })
            .collect(),
        artists: (0..2)
            .map(|id| Artist {
                id,
                name: "Same name".into(),
                ..Default::default()
            })
            .collect(),
        recordings: (0..6)
            .map(|id| Recording {
                id,
                track_ids: recordings
                    .iter()
                    .enumerate()
                    .filter(|&(_, &rid)| rid == id)
                    .map(|(i, _)| i as Id)
                    .collect(),
                work_ids: if id <= 1 { vec![0] } else { vec![] },
                ..Default::default()
            })
            .collect(),
        works: vec![Work {
            id: 0,
            mbid: "work-id".into(),
            title: "Original work".into(),
            recording_ids: vec![0, 1],
            ..Default::default()
        }],
        releases: vec![Release {
            id: 0,
            title: "A release".into(),
            track_ids: vec![0, 5],
            album_artist_id: Some(0),
            ..Default::default()
        }],
        ..Default::default()
    };
    catalog.credits = [(0, 0), (2, 0), (5, 1), (7, 0)]
        .into_iter()
        .map(|(entity_id, artist_id)| Credit {
            artist_id,
            entity_kind: EntityKind::Track,
            entity_id,
            role: "mixer".into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        })
        .collect();
    let mut album_artist = catalog.credits[0].clone();
    album_artist.entity_kind = EntityKind::Release;
    album_artist.role = "album".into();
    catalog.credits.push(album_artist);
    let mut guitar_seed = catalog.credits[0].clone();
    guitar_seed.role = "instrument".into();
    let attributes = |names: &[&str]| {
        names
            .iter()
            .map(|name| CreditAttribute {
                id: None,
                name: (*name).into(),
                value: None,
                credited_as: None,
            })
            .collect()
    };
    guitar_seed.attributes = attributes(&["guest", "guitar", "bass guitar"]);
    let mut bass = guitar_seed.clone();
    bass.entity_id = 2;
    bass.role = "performer".into();
    bass.attributes = attributes(&["bass guitar"]);
    let mut drums = guitar_seed.clone();
    drums.entity_id = 5;
    drums.attributes = attributes(&["guest", "drums"]);
    catalog.credits.extend([guitar_seed, bass, drums]);
    let reference = |id| EntityRef::of(&catalog, EntityKind::Track, id).unwrap();
    let mut data = UserData::default();
    data.entry("alice", &reference(7), 1).album_hidden = true;
    data.entry("other", &reference(2), 1).album_hidden = true;
    let policy = user::AlbumSelection::new(&data, "alice");
    let rows = suggestions(
        &catalog,
        &Sources::default(),
        &catalog.tracks[0],
        &policy,
        |track| match track.id {
            0 => Some(118.),
            4 => Some(116.),
            _ => None,
        },
    )
    .unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["reference"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            reference(1).to_token(),
            reference(2).to_token(),
            reference(4).to_token()
        ]
    );
    assert_eq!(
        rows[0]["reasons"][0],
        json!({"kind":"work","title":"Original work"})
    );
    assert_eq!(
        rows[1]["reasons"][0],
        json!({"kind":"credit","name":"Same name","role":"bass guitar"})
    );
    assert_eq!(
        rows[2]["reasons"][0],
        json!({"kind":"tempo","seed_bpm":118.0,"bpm":116.0})
    );
}
