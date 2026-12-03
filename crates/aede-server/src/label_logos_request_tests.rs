use super::*;
fn update(token: &str) -> Update {
    serde_json::from_value(json!({"reference":"label:example", "discogs_fallback":true, "discogs_image":true, "discogs_token":token})).unwrap()
}
#[test]
fn a_request_token_is_scoped_to_an_explicit_label_image_and_never_echoed_by_errors() {
    let label = EntityRef::new(EntityKind::Label, "example");
    let token = "fictional-personal-discogs-token";
    assert_eq!(
        checked_discogs_token(&update(token), &label)
            .unwrap()
            .as_deref(),
        Some(token)
    );
    for invalid in [
        "short",
        "token with spaces",
        "token\nwith-linebreak",
        &"a".repeat(129),
    ] {
        let failure = checked_discogs_token(&update(invalid), &label)
            .err()
            .unwrap();
        assert_eq!(failure.status, StatusCode::BAD_REQUEST);
        assert!(!failure.message.contains(invalid));
    }
    let mut request = update(token);
    request.discogs_image = false;
    assert!(checked_discogs_token(&request, &label).is_err());
    request.discogs_image = true;
    request.bytes = Some(vec![1]);
    assert!(checked_discogs_token(&request, &label).is_err());
    request.bytes = None;
    assert!(
        checked_discogs_token(&request, &EntityRef::new(EntityKind::Artist, "example")).is_err()
    );
    request.discogs_token = None;
    assert_eq!(checked_discogs_token(&request, &label).unwrap(), None);
}

#[tokio::test]
async fn request_tokens_are_accepted_by_the_admin_route_without_becoming_stored_or_returned_artwork()
 {
    use crate::accounts_test_support::{Fixture, http, login};
    let fixture = Fixture::new();
    {
        let mut guard = fixture.0.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.labels = vec![aede_core::model::Label {
            id: 0,
            key: "example-label".into(),
            name: "Example Label".into(),
            mbid: Some("11111111-1111-4111-8111-111111111111".into()),
        }];
        catalog.releases[0].label_ids = vec![0];
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move||{
        let (admin,user)=(login(address,"operator"),login(address,"alice"));
        let route="/api/admin/v1/label-logo";
        let bytes=include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
        let import=json!({"reference":"label:example-label","bytes":bytes.as_slice()});
        let (status,saved,_)=http(address,"POST",route,Some(&admin),&import.to_string());
        assert_eq!(status,200,"{saved}");assert_eq!(saved["provider"],"manual");
        let token="fictional-client-discogs-token";
        let mut request=json!({"reference":"label:example-label","discogs_fallback":true,"discogs_image":true,"discogs_token":token});
        let (status,result,_)=http(address,"POST",route,Some(&admin),&request.to_string());
        assert_eq!(status,200,"{result}");assert_eq!(result,saved);assert!(!result.to_string().contains(token));
        assert_eq!(http(address,"POST",route,Some(&user),&request.to_string()).0,403);
        request["discogs_token"]=json!("invalid token with spaces");
        let (status,result,_)=http(address,"POST",route,Some(&admin),&request.to_string());
        assert_eq!(status,400);assert!(!result.to_string().contains("invalid token with spaces"));
        let status=http(address,"GET","/api/v1/status",Some(&admin),"").1;
        assert!(status["capabilities"].as_array().unwrap().iter().any(|row|row=="label_logo_discogs_token_v1"));
        assert!(!status.to_string().contains(token));
    }).await.unwrap();
    server.abort();
}

#[test]
fn discogs_preview_reports_access_refusal_separately_from_missing_and_failed_images() {
    use aede_core::discogs::LabelImageError;
    for (result, expected) in [
        (
            Err(LabelImageError::Authentication),
            "authentication_required",
        ),
        (Err(LabelImageError::Unavailable), "unavailable"),
        (Ok(None), "missing"),
    ] {
        let (preview, status) = discogs_preview_result(result);
        assert!(preview.is_none());
        assert_eq!(status, Some(expected));
    }
    let image = aede_core::coverart::RenderedImage {
        bytes: vec![1, 2, 3],
        format: "png",
    };
    let (preview, status) = discogs_preview_result(Ok(Some(image)));
    assert_eq!(status, None);
    let preview = preview.unwrap();
    assert_eq!(preview.bytes, [1, 2, 3]);
    assert_eq!(preview.mime, "image/png");
    assert_eq!(preview.ttl_seconds, 3600);
}
#[test]
fn m2_nested_object_audit_label_credentials_require_an_object() {
    assert!(
        super::jobs::decode::<super::Update>(
            br#"{"reference":"label:example","service_keys":["example-key",null]}"#
        )
        .is_err()
    );
    assert!(
        super::jobs::decode::<super::Update>(
            br#"{"reference":"label:example","service_keys":{"fanarttv":"example-key"}}"#
        )
        .is_ok()
    );
    assert!(
        super::jobs::decode::<super::Update>(
            br#"{"reference":"label:example","service_keys":null}"#
        )
        .is_ok()
    );
}
