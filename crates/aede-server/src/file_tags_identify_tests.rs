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
    assert!(matches(&refused).is_err());
}
#[test]
fn edition_paging_uses_received_count_and_refuses_wrong_or_incomplete_identities() {
    let response = json!({"release-count":30,"releases":[{"id":A,"title":"Edition","date":"2001","media":[{"format":"CD"}]}]});
    let page = editions(&response, B, 0).unwrap();
    assert_eq!(page["next_offset"], 1);
    assert_eq!(page["recording_id"], B);
    assert_eq!(page["items"][0]["format"], "CD");
    for raw in [
        json!({"release-count":30,"releases":[]}),
        json!({"release-count":0,"releases":[{"id":A,"title":"Edition"}]}),
        json!({"release-count":1,"releases":[{"id":"invalid","title":"Edition"}]}),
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
