use super::*;

#[test]
fn m2_nested_object_audit_acoustic_credentials_require_an_object() {
    assert!(jobs::decode::<Input>(br#"{"operation":"analyze","reference":"track:/music/example.wav","service_keys":[null,"example-key"]}"#).is_err());
    assert!(jobs::decode::<Input>(br#"{"operation":"analyze","reference":"track:/music/example.wav","service_keys":{"acoustid":"example-key"}}"#).is_ok());
    assert!(jobs::decode::<Input>(br#"{"operation":"analyze","reference":"track:/music/example.wav","service_keys":null}"#).is_ok());
}
const A: &str = "00000000-0000-4000-8000-000000000001";
const B: &str = "00000000-0000-4000-8000-000000000002";

#[test]
fn acoustic_candidates_preserve_alternatives_without_picking_an_edition() {
    let raw = json!({"status":"ok","results":[
        {"id":"result-a","score":0.7,"recordings":[{"id":A,"title":"Live"}]},
        {"id":"result-b","score":0.99,"recordings":[{"id":B,"title":"Studio"},{"id":A,"title":"Alternative"}]}
    ]});
    let raw = aede_core::json::parse(&raw.to_string()).unwrap();
    let rows = matches(&raw).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], A);
    assert_eq!(rows[0]["score"], 0.99);
    assert!(rows[0].get("release_id").is_none());
    let refused =
        aede_core::json::parse(r#"{"status":"error","error":{"message":"bad key"}}"#).unwrap();
    let failure = matches(&refused).unwrap_err();
    assert_eq!(failure.status, StatusCode::BAD_REQUEST);
    assert_eq!(failure.code, "file_tags_acoustid_refused");
    for status in [401, 403] {
        let failure = acoustid_transport_failure(aede_core::http::Error::Status(status));
        assert_eq!(failure.status, StatusCode::BAD_REQUEST);
        assert_eq!(failure.code, "file_tags_acoustid_refused");
    }
}

#[test]
fn acoustic_candidates_use_the_same_uuid_spelling_as_edition_positions() {
    let id = "abcd0000-0000-4000-8000-000000000001";
    let raw = json!({"status":"ok","results":[
        {"id":"result-a","score":0.95,"recordings":[{"id":id.to_ascii_uppercase()}]}
    ]});
    let raw = aede_core::json::parse(&raw.to_string()).unwrap();
    let rows = matches(&raw).unwrap();
    assert_eq!(rows[0]["id"], id);
}

#[test]
fn acoustic_and_edition_labels_fit_the_clients_utf16_limit() {
    let exact = format!("{}🎵", "a".repeat(510));
    let too_long = format!("{}🎵", "b".repeat(511));
    let raw = json!({"status":"ok","results":[{"id":"result","score":0.95,"recordings":[
        {"id":A,"title":too_long}
    ]}]});
    let raw = aede_core::json::parse(&raw.to_string()).unwrap();
    assert_eq!(matches(&raw).unwrap()[0]["title"], "b".repeat(511));

    let reply = json!({"release-count":2,"releases":[
        {"id":A,"title":exact},{"id":B,"title":too_long}
    ]});
    let page = editions(&reply, A, 0).unwrap();
    assert_eq!(page["items"][0]["title"], exact);
    assert_eq!(page["items"][1]["title"], "b".repeat(511));
}

#[test]
fn provider_display_labels_do_not_send_nul_characters_to_the_client() {
    let response = json!({"status":"ok","results":[{"id":"result","score":0.95,"recordings":[
        {"id":A,"title":"Track\0title","artists":[{"name":"Artist\0name"}]}
    ]}]});
    let response = aede_core::json::parse(&response.to_string()).unwrap();
    let candidates = matches(&response).unwrap();
    assert_eq!(candidates[0]["title"], "Track�title");
    assert_eq!(candidates[0]["artist"], "Artist�name");

    let response = json!({"release-count":1,"releases":[
        {"id":A,"title":"Release\0title","media":[{"format":"Digital\0Media"}]}
    ]});
    let page = editions(&response, A, 0).unwrap();
    assert_eq!(page["items"][0]["title"], "Release�title");
    assert_eq!(page["items"][0]["format"], "Digital�Media");
}

#[test]
fn malformed_acoustic_metadata_is_a_provider_response_failure() {
    let response = json!({"status":"ok","results":[
        {"id":"result-a","score":0.95,"recordings":[{"id":A,"artists":{} }]}
    ]});
    let response = aede_core::json::parse(&response.to_string()).unwrap();
    let failure = matches(&response).unwrap_err();
    assert_eq!(failure.status, StatusCode::BAD_GATEWAY);
    assert_eq!(failure.code, "file_tags_acoustid_response");

    for transport_failure in [
        aede_core::http::Error::NotJson("invalid JSON".into()),
        aede_core::http::Error::BodyTooLarge(32 * 1024 * 1024),
    ] {
        let failure = acoustid_transport_failure(transport_failure);
        assert_eq!(failure.status, StatusCode::BAD_GATEWAY);
        assert_eq!(failure.code, "file_tags_acoustid_response");
    }
}

#[test]
fn acoustic_candidates_are_refused_if_the_file_changes_during_the_lookup() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let track = crate::playback_test_support::install_stereo_wav(&fixture, 100).await;
        let path = &track.path.canonicalize().unwrap();
        let revision = tag_edit::read(path).unwrap().revision;
        let response = aede_core::json::parse(
            &json!({"status":"ok","results":[{"id":"result","score":0.95,"recordings":[{"id":A}]}]})
                .to_string(),
        )
        .unwrap();
        assert_eq!(
            matches_for_file(&response, path, &revision).unwrap().len(),
            1
        );

        let mut wav = std::fs::read(path).unwrap();
        *wav.last_mut().unwrap() ^= 1;
        std::fs::write(path, wav).unwrap();
        let error = matches_for_file(&response, path, &revision).unwrap_err();
        assert_eq!(error.code, "file_tags_refused");
        let current = tag_edit::read(path).unwrap().revision;
        assert_ne!(revision, current);
        assert_eq!(
            matches_for_file(&response, path, &current).unwrap().len(),
            1
        );
    });
}

#[test]
fn edition_paging_uses_received_count_and_refuses_wrong_or_incomplete_identities() {
    let response = json!({"release-count":30,"release-offset":3,"releases":[{"id":A,"title":"Edition","date":"2001","media":[{"format":"CD"}]}]});
    let page = editions(&response, B, 3).unwrap();
    assert_eq!(page["next_offset"], 4);
    assert_eq!(page["recording_id"], B);
    assert_eq!(page["items"][0]["format"], "CD");
    assert!(editions(&response, B, 0).is_err());
    assert!(editions(&json!({"release-count":0,"releases":[]}), B, 0).is_ok());
    for raw in [
        json!({"release-count":30,"releases":[]}),
        json!({"release-count":0,"releases":[{"id":A,"title":"Edition"}]}),
        json!({"release-count":1,"releases":[{"id":"invalid","title":"Edition"}]}),
        json!({"release-count":1,"release-offset":"0","releases":[{"id":A,"title":"Edition"}]}),
    ] {
        assert!(editions(&raw, B, 0).is_err());
    }
    assert!(
        serde_json::from_value::<Input>(
            json!({"operation":"analyze","reference":"track:one","program":"sh"})
        )
        .is_err()
    );
}

#[test]
fn edition_paging_refuses_unreadable_display_metadata_and_blank_titles() {
    for (field, invalid) in [
        ("title", json!("  ")),
        ("date", json!(2001)),
        ("country", json!(["US"])),
        ("barcode", json!(false)),
        ("disambiguation", json!({})),
        ("media", json!({"format":"CD"})),
        ("media", json!([null])),
        ("media", json!([{"format":7}])),
    ] {
        let mut row = json!({"id":A,"title":"Edition"});
        row[field] = invalid.clone();
        let reply = json!({"release-count":1,"releases":[row]});
        assert!(editions(&reply, B, 0).is_err(), "{field}: {invalid}");
    }
    let reply = json!({"release-count":1,"releases":[
        {"id":A,"title":"Edition","date":null,"media":[{"format":null},{"format":"CD"}]}
    ]});
    let page = editions(&reply, B, 0).unwrap();
    assert_eq!(page["items"][0]["date"], "");
    assert_eq!(page["items"][0]["format"], "CD");
}

#[test]
fn edition_paging_returns_one_canonical_spelling_for_each_uuid() {
    let id = "abcd0000-0000-4000-8000-000000000001";
    let response = json!({"release-count":2,"releases":[
        {"id":id,"title":"Edition"},
        {"id":id.to_ascii_uppercase(),"title":"Edition"},
    ]});
    assert!(editions(&response, B, 0).is_err());

    let distinct = json!({"release-count":2,"releases":[
        {"id":id.to_ascii_uppercase(),"title":"Edition"},
        {"id":A,"title":"Other edition"},
    ]});
    let page = editions(&distinct, B, 0).unwrap();
    assert_eq!(page["items"][0]["id"], id);
    assert_eq!(page["items"][1]["id"], A);
}

#[test]
fn a_lookup_refused_for_lack_of_a_user_key_names_that_key() {
    for (status, code, expected) in [
        (400, 21, "file_tags_acoustid_user_key_required"),
        (400, 6, "file_tags_acoustid_user_key_required"),
        (400, 4, "file_tags_acoustid_refused"),
        (429, 14, "file_tags_acoustid_unavailable"),
        (500, 5, "file_tags_acoustid_unavailable"),
    ] {
        let reply = aede_core::json::parse(
            &json!({"status":"error","error":{"code":code,"message":"refused"}}).to_string(),
        )
        .unwrap();
        assert_eq!(acoustid_status_failure(status, &reply).code, expected);
    }
}
