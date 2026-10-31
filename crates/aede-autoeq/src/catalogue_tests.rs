use super::*;
use crate::test_support::*;
use aede_audio::playback::PlaybackProfile;
use serde_json::{Value, json};
#[test]
fn explicit_search_download_and_a_second_offline_client_share_the_same_cache() {
    let dir = Temp::new();
    let transport = Mock::default();
    let requests = transport.requests.clone();
    let mut client = Catalogue::at(&dir.0, transport);
    let result = client.search("hd 650", 0, false).unwrap();
    assert_eq!(result["cached"], false);
    assert_eq!(result["total"], 1);
    let downloaded = client.download(0, DATA_REVISION).unwrap();
    assert!(!downloaded.cached);
    assert_eq!(downloaded.text, TEXT);
    assert_eq!(
        downloaded.metadata.data_version.as_deref(),
        Some(DATA_REVISION)
    );
    assert!(
        downloaded
            .metadata
            .notes
            .iter()
            .any(|note| note.contains("Copyright (c) 2018-2022 Jaakko Pasanen"))
    );
    assert!(
        requests
            .0
            .lock()
            .unwrap()
            .iter()
            .all(|url| !url.contains("hd 650"))
    );
    assert_eq!(requests.0.lock().unwrap().len(), 2);
    let mut offline = Catalogue::at(
        &dir.0,
        Mock {
            fail: true,
            ..Default::default()
        },
    );
    assert_eq!(offline.search("HD 650", 0, false).unwrap()["cached"], true);
    assert!(offline.download(0, DATA_REVISION).unwrap().cached);
}
#[test]
fn failures_or_invalid_selections_cannot_replace_good_cache_or_fetch_unrequested_sources() {
    let dir = Temp::new();
    let mut client = Catalogue::at(&dir.0, Mock::default());
    client.search("hd", 0, false).unwrap();
    client.download(0, DATA_REVISION).unwrap();
    let before = std::fs::read(dir.0.join("library.json")).unwrap();
    let transport = Mock {
        fail: true,
        ..Default::default()
    };
    let requests = transport.requests.clone();
    let mut client = Catalogue::at(&dir.0, transport);
    assert!(client.search("hd", 0, true).is_err());
    assert_eq!(std::fs::read(dir.0.join("library.json")).unwrap(), before);
    let count = requests.0.lock().unwrap().len();
    assert!(client.download(0, "master").is_err());
    assert!(client.download(99, DATA_REVISION).is_err());
    assert!(client.search("", 0, true).is_err());
    assert_eq!(requests.0.lock().unwrap().len(), count);
    let dir2 = Temp::new();
    let mut client = Catalogue::at(
        &dir2.0,
        Mock {
            profile: vec![255],
            ..Default::default()
        },
    );
    client.search("hd", 0, false).unwrap();
    assert!(client.download(0, DATA_REVISION).is_err());
    assert!(
        !std::fs::read_to_string(dir2.0.join("library.json"))
            .unwrap()
            .contains("Preamp")
    );
}
#[test]
fn download_preview_reuses_attribution_and_shared_ir_admission_before_network() {
    let dir = Temp::new();
    let transport = Mock::default();
    let requests = transport.requests.clone();
    let mut client = Catalogue::at(&dir.0, transport);
    let base = PlaybackProfile::neutral();
    let search = json!({"action":"autoeq_search","query":"hd 650"});
    client
        .editor_reply(&base, None, Some(&search.to_string()))
        .unwrap();
    let request = json!({"action":"autoeq_download","id":0,"revision":DATA_REVISION,"sample_rate":48000,"channel":0});
    let result: Value = serde_json::from_str(
        &client
            .editor_reply(&base, None, Some(&request.to_string()))
            .unwrap(),
    )
    .unwrap();
    let profile = PlaybackProfile::parse(&result["profile"]).unwrap();
    assert_eq!(profile.preamp, -5.);
    assert!(profile.corrections[0].is_some());
    assert_eq!(
        result["view"]["autoeq_catalogue"]["revision"],
        DATA_REVISION
    );
    assert!(base.corrections[0].is_none());
    let mut with_ir = base.document().unwrap();
    with_ir["impulse"] = json!({"sample_rate":48000,"channels":1,"samples":[1.]});
    let with_ir = PlaybackProfile::parse(&with_ir).unwrap();
    let count = requests.0.lock().unwrap().len();
    assert!(
        client
            .editor_reply(&with_ir, None, Some(&request.to_string()))
            .is_err()
    );
    assert_eq!(requests.0.lock().unwrap().len(), count);
    for patch in [
        json!({"channel":1}),
        json!({"sample_rate":0}),
        json!({"unexpected":true}),
    ] {
        let mut invalid = request.clone();
        for (k, v) in patch.as_object().unwrap() {
            invalid[k] = v.clone();
        }
        assert!(
            client
                .editor_reply(&base, None, Some(&invalid.to_string()))
                .is_err()
        );
    }
    assert_eq!(requests.0.lock().unwrap().len(), count);
}
#[test]
fn malformed_cache_requires_explicit_refresh_and_a_failed_refresh_preserves_it() {
    let dir = Temp::new();
    std::fs::write(dir.0.join("library.json"), "broken").unwrap();
    let mut client = Catalogue::at(&dir.0, Mock::default());
    assert!(client.search("hd", 0, false).is_err());
    client.search("hd", 0, true).unwrap();
    assert!(client.download(0, DATA_REVISION).is_ok());
}
#[test]
fn cache_budget_evicts_only_old_downloads_and_never_the_named_preset_document() {
    let dir = Temp::new();
    // Unique links follow the inspected index shape; all model names/controls here are fictional.
    let rows = (0..129)
        .map(|n| format!("- [Example {n}](./ExampleLab/rig/Example%20{n}) by ExampleLab\n"))
        .collect::<String>();
    let mut client = Catalogue::at(
        dir.0.join("cache"),
        Mock {
            index: rows.into_bytes(),
            ..Default::default()
        },
    );
    std::fs::write(dir.0.join("library.json"), "named presets are separate").unwrap();
    client.search("example", 0, false).unwrap();
    for id in 0..129 {
        client.download(id, DATA_REVISION).unwrap();
    }
    let cache: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.0.join("cache/library.json")).unwrap())
            .unwrap();
    assert_eq!(cache["profiles"].as_array().unwrap().len(), 128);
    assert_eq!(cache["profiles"][0]["id"], 1);
    assert_eq!(
        std::fs::read_to_string(dir.0.join("library.json")).unwrap(),
        "named presets are separate"
    );
}
