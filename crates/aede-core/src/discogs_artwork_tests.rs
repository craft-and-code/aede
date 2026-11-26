use super::*;

#[test]
fn exact_label_preview_prefers_primary_and_refuses_other_hosts() {
    let response = crate::json::parse(
        r#"{"id":42,"name":"Example Records","images":[
      {"type":"secondary","uri":"https://i.discogs.com/other.png"},
      {"type":"primary","uri":"https://i.discogs.com.example.test/logo.png",
        "uri150":"https://i.discogs.com/logo.png"}
    ]}"#,
    )
    .unwrap();
    assert_eq!(
        label_image(&response, 42).unwrap().as_deref(),
        Some("https://i.discogs.com/logo.png")
    );
    assert!(label_image(&response, 43).is_err());
    assert!(!image_url("https://i.discogs.com/\\@example.net/logo.png"));
    let empty = crate::json::parse(r#"{"id":42,"name":"Example Records"}"#).unwrap();
    assert_eq!(label_image(&empty, 42).unwrap(), None);
}

#[test]
fn label_lookup_failures_distinguish_access_refusal_from_provider_failures() {
    for status in [401, 403] {
        assert_eq!(
            label_lookup_error(http::Error::Status(status)),
            LabelImageError::Authentication
        );
    }
    for failure in [
        http::Error::Status(429),
        http::Error::Status(500),
        http::Error::Network("not exposed".into()),
    ] {
        assert_eq!(label_lookup_error(failure), LabelImageError::Unavailable);
    }
}
