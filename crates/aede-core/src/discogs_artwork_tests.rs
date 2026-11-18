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
