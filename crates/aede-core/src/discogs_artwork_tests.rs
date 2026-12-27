use super::*;

#[test]
fn label_preview_tries_another_rendition_only_for_an_unusable_image() {
    let answer = crate::json::parse(
        r#"{"id":42,"name":"Example Records","images":[
          {"type":"secondary","uri":"https://i.discogs.com/other.png"},
          {"type":"primary","uri":"https://i.discogs.com/original.png",
            "uri150":"https://i.discogs.com/thumb.png"}
        ]}"#,
    )
    .unwrap();
    let image = include_bytes!("../tests/fixtures/images/rgba.png");
    for (primary, retry) in [
        (Err(http::Error::Status(404)), true),
        (Err(http::Error::BodyTooLarge(1024 * 1024)), true),
        (Ok(b"unreadable image".to_vec()), true),
        (Err(http::Error::Status(429)), false),
        (Err(http::Error::RateLimited), false),
    ] {
        let mut asked = Vec::new();
        let preview = render_label_image(&answer, 42, |url| {
            asked.push(url.to_owned());
            if url.ends_with("/original.png") {
                primary.clone()
            } else {
                Ok(image.to_vec())
            }
        });
        assert_eq!(asked[0], "https://i.discogs.com/original.png");
        if retry {
            assert_eq!(preview.unwrap().unwrap().format, "png");
            assert_eq!(asked.len(), 2);
            assert_eq!(asked[1], "https://i.discogs.com/thumb.png");
        } else {
            assert!(matches!(preview, Err(LabelImageError::Unavailable)));
            assert_eq!(asked.len(), 1);
        }
    }
    let mut asked = Vec::new();
    let preview = render_label_image(&answer, 42, |url| {
        asked.push(url.to_owned());
        if url.ends_with("/other.png") {
            Ok(image.to_vec())
        } else {
            Err(http::Error::Status(404))
        }
    });
    assert!(preview.unwrap().is_some());
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[2], "https://i.discogs.com/other.png");
}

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
        label_images(&response, 42).unwrap().first().copied(),
        Some("https://i.discogs.com/logo.png")
    );
    assert!(label_images(&response, 43).is_err());
    assert!(!image_url("https://i.discogs.com/\\@example.net/logo.png"));
    let empty = crate::json::parse(r#"{"id":42,"name":"Example Records"}"#).unwrap();
    assert!(label_images(&empty, 42).unwrap().is_empty());
}

#[test]
fn label_preview_bounds_distinct_image_attempts() {
    let mut answer = crate::json::parse(r#"{"id":42,"name":"Example Records"}"#).unwrap();
    let images = (0..10)
        .map(|index| {
            let url = format!("https://i.discogs.com/{index}.png");
            let mut row = Json::obj();
            row.set("uri", url.clone().into());
            row.set("uri150", url.into());
            row
        })
        .collect();
    answer.set("images", Json::Arr(images));
    let mut asked = Vec::new();
    let result = render_label_image(&answer, 42, |url| {
        asked.push(url.to_owned());
        Err(http::Error::Status(404))
    });
    assert!(matches!(result, Err(LabelImageError::Unavailable)));
    assert_eq!(
        asked,
        (0..4)
            .map(|index| format!("https://i.discogs.com/{index}.png"))
            .collect::<Vec<_>>()
    );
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
        label_images(&response, 42).unwrap().first().copied(),
        Some("https://i.discogs.com/fallback.png")
    );

    let mut images = response.get("images").unwrap().as_arr().unwrap().to_vec();
    images.push(
        crate::json::parse(r#"{"type":"primary","uri":"https://i.discogs.com/logo.png"}"#).unwrap(),
    );
    response.set("images", Json::Arr(images));
    assert_eq!(
        label_images(&response, 42).unwrap().first().copied(),
        Some("https://i.discogs.com/logo.png")
    );
}

#[test]
fn malformed_label_image_list_is_distinct_from_absent_artwork() {
    let mut response = crate::json::parse(r#"{"id":42,"name":"Example Records"}"#).unwrap();
    response.set("images", Json::obj());
    assert!(label_images(&response, 42).is_err());

    response.set("images", Json::Null);
    assert!(label_images(&response, 42).unwrap().is_empty());

    response.set("images", Json::Arr(Vec::new()));
    assert!(label_images(&response, 42).unwrap().is_empty());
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
