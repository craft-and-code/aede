use super::*;
use crate::test_support::{json_response, request, sample_state, start_server, test_runtime};

#[test]
fn catalogue_lists_match_symbol_only_queries_literally() {
    test_runtime().block_on(async {
        let state = sample_state();
        {
            let mut held = state.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.artists[0].aliases.push("!!!".into());
            catalog.releases[0].title = "!!!".into();
            catalog.tracks[0].title = "!!!".into();
            catalog.recordings[0].title = "!!!".into();
        }
        let (address, server) = start_server(state).await;
        for route in ["artists", "releases", "tracks", "recordings"] {
            let url = format!("/api/v1/{route}?q=");
            assert_eq!(
                json_response(address, &format!("{url}%21%21%21"))["total"],
                1
            );
            assert_eq!(
                json_response(address, &format!("{url}%3F%3F%3F"))["total"],
                0
            );
            assert!(request(address, &format!("{url}%20")).starts_with("HTTP/1.1 400"));
        }
        assert_eq!(
            json_response(address, "/api/v1/artists?q=ac%2Fdc")["total"],
            1
        );
        server.abort();
    });
}

#[test]
fn library_revision_matches_the_publication_read_after_a_catalogue_wait() {
    crate::test_support::test_runtime().block_on(async {
        let state = sample_state();
        let mut published = state.catalog.write().await;
        let response = library(State(state.clone()));
        tokio::pin!(response);
        std::future::poll_fn(|context| {
            assert!(response.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;

        let scanned_at = published.as_ref().unwrap().scanned_at + 1;
        published.as_mut().unwrap().scanned_at = scanned_at;
        state.parental.invalidate();
        let revision = state.parental.catalog_revision().to_string();
        drop(published);

        let response = response.await.unwrap().0;
        assert_eq!(response.scanned_at, scanned_at);
        assert_eq!(response.catalog_revision, revision);
    });
}

#[test]
fn catalogue_revision_detects_reload_even_with_unchanged_scan_date_and_counts() {
    crate::test_support::test_runtime().block_on(async {
        let mut state = sample_state();
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        state.data_dir =
            std::env::temp_dir().join(format!("aede_revision_{}_{nonce}", std::process::id()));
        std::fs::create_dir(&state.data_dir).unwrap();
        let path = store::catalog_path(&state.data_dir);
        let before = serde_json::to_value(library(State(state.clone())).await.unwrap().0).unwrap();
        assert!(before["catalog_revision"].as_str().is_some());
        let mut changed = state.catalog.read().await.as_ref().unwrap().clone();
        changed.roots = vec!["/music/replacement".into()];
        store::save_catalog_only(&changed, &path).unwrap();
        let mut known = None;
        let mut failure = None;
        refresh_catalog(&path, &state, &mut known, &mut failure).await;
        let after = serde_json::to_value(library(State(state.clone())).await.unwrap().0).unwrap();
        assert_eq!(after["scanned_at"], before["scanned_at"]);
        assert_eq!(after["tracks"], before["tracks"]);
        assert_ne!(after["catalog_revision"], before["catalog_revision"]);
        refresh_catalog(&path, &state, &mut known, &mut failure).await;
        let unchanged =
            serde_json::to_value(library(State(state.clone())).await.unwrap().0).unwrap();
        assert_eq!(unchanged["catalog_revision"], after["catalog_revision"]);
        std::fs::write(&path, "invalid catalogue").unwrap();
        refresh_catalog(&path, &state, &mut known, &mut failure).await;
        let rejected =
            serde_json::to_value(library(State(state.clone())).await.unwrap().0).unwrap();
        assert_eq!(rejected["catalog_revision"], after["catalog_revision"]);
        std::fs::remove_dir_all(&state.data_dir).unwrap();
    });
}
