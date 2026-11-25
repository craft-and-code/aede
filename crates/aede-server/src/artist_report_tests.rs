use super::*;
use crate::test_support::{encoded, json_response, request, start_server, test_runtime};
use aede_core::model::{AudioFile, Credit, Track};

#[test]
fn explicit_artist_report_returns_all_credits_without_expanding_ordinary_previews() {
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let reference = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            add_tracks(catalog, 105);
            EntityRef::of(catalog, EntityKind::Artist, 0)
                .unwrap()
                .to_token()
        };
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (address, server) = start_server(state).await;
        let base = format!("/api/v1/artist?ref={}", encoded(&reference));
        let preview = json_response(address, &base);
        assert_eq!(preview["credit_contributions"]["tracks"]["total"], 105);
        assert_eq!(
            preview["credit_contributions"]["tracks"]["items"]
                .as_array()
                .unwrap()
                .len(),
            100
        );
        assert!(preview.get("relations_complete").is_none());
        let full = json_response(address, &format!("{base}&full_relations=true"));
        assert_eq!(full["relations_complete"], true);
        let rows = full["credit_contributions"]["tracks"]["items"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 105);
        assert!(
            rows.iter()
                .all(|row| row["roles"] == serde_json::json!(["producer"]))
        );
        assert!(
            request(
                address,
                "/api/v1/track?name=Hells%20Bells&full_relations=false"
            )
            .starts_with("HTTP/1.1 400")
        );
        assert!(
            request(address, "/api/v1/from?name=AC%2FDC&full_relations=true")
                .starts_with("HTTP/1.1 400")
        );
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

fn add_tracks(catalog: &mut Catalog, count: usize) {
    for index in 0..count {
        let file = catalog.files.len() as u32;
        let track = catalog.tracks.len() as u32;
        catalog.files.push(AudioFile {
            id: file,
            path: format!("/music/sessions/track-{index}.flac"),
            ..Default::default()
        });
        catalog.tracks.push(Track {
            id: track,
            file_id: file,
            recording_id: 0,
            release_id: Some(0),
            title: format!("Session {index}"),
            ..Default::default()
        });
        catalog.credits.push(Credit {
            artist_id: 0,
            entity_kind: EntityKind::Track,
            entity_id: track,
            role: "producer".into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        });
    }
}

#[test]
fn complete_artist_report_refuses_an_oversized_relation_list_instead_of_truncating_it() {
    test_runtime().block_on(async {
        let state = super::tests::fixture().await;
        let reference = {
            let mut held = state.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            add_tracks(catalog, 4097);
            EntityRef::of(catalog, EntityKind::Artist, 0)
                .unwrap()
                .to_token()
        };
        let dir = state.data_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        let (address, server) = start_server(state).await;
        let response = request(
            address,
            &format!(
                "/api/v1/artist?full_relations=true&ref={}",
                encoded(&reference)
            ),
        );
        assert!(response.starts_with("HTTP/1.1 400"));
        assert!(response.contains("exceeds 4096"));
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    });
}
