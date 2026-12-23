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
fn label_preview_skips_images_without_a_usable_link() {
    let mut response = crate::json::parse(
        r#"{"id":42,"name":"Example Records","images":[
          {"type":"primary","uri":""},
          {"type":"secondary","uri":"https://i.discogs.com/fallback.png"}
        ]}"#,
    )
    .unwrap();
    assert_eq!(
        label_image(&response, 42).unwrap().as_deref(),
        Some("https://i.discogs.com/fallback.png")
    );

    let mut images = response.get("images").unwrap().as_arr().unwrap().to_vec();
    images.push(
        crate::json::parse(r#"{"type":"primary","uri":"https://i.discogs.com/logo.png"}"#).unwrap(),
    );
    response.set("images", Json::Arr(images));
    assert_eq!(
        label_image(&response, 42).unwrap().as_deref(),
        Some("https://i.discogs.com/logo.png")
    );
}

#[test]
fn malformed_label_image_list_is_distinct_from_absent_artwork() {
    let mut response = crate::json::parse(r#"{"id":42,"name":"Example Records"}"#).unwrap();
    response.set("images", Json::obj());
    assert!(label_image(&response, 42).is_err());

    response.set("images", Json::Null);
    assert_eq!(label_image(&response, 42).unwrap(), None);

    response.set("images", Json::Arr(Vec::new()));
    assert_eq!(label_image(&response, 42).unwrap(), None);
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
