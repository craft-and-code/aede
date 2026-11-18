use super::*;

#[test]
fn exact_edition_keeps_the_matching_label_credit_and_detects_homonyms() {
    let response = crate::json::parse(
        r#"{"label-info":[
        {"label":{"name":"Compilation Records","id":"11111111-1111-4111-8111-111111111111"}},
        {"label":{"name":"Édition Records","id":"22222222-2222-4222-8222-222222222222"}},
        {"label":{"name":"Édition Records","id":"33333333-3333-4333-8333-333333333333"}}
    ]}"#,
    )
    .unwrap();
    assert_eq!(
        edition_labels(&response, &text::normalize("Édition Records")).collect::<Vec<_>>(),
        [
            "22222222-2222-4222-8222-222222222222",
            "33333333-3333-4333-8333-333333333333"
        ],
    );
}

#[test]
fn exact_logo_ignores_photos_historical_links_and_spoofed_file_urls() {
    let response = crate::json::parse(r#"{"relations":[
        {"type":"image","url":{"resource":"https://commons.wikimedia.org/wiki/File:Portrait.jpg"}},
        {"type":"logo","ended":true,"url":{"resource":"https://commons.wikimedia.org/wiki/File:Old.png"}},
        {"type":"logo","url":{"resource":"https://commons.wikimedia.org.evil.test/wiki/File:Bad.png"}},
        {"type":"logo","url":{"resource":"https://commons.wikimedia.org/wiki/File:Other%2FBand.png"}},
        {"type":"logo","url":{"resource":"https://commons.wikimedia.org/wiki/File:Mon%20%C3%89dition.svg"}}
    ]}"#).unwrap();
    assert_eq!(direct_logo(&response).as_deref(), Some("Mon Édition.svg"));
}

#[test]
fn discogs_fallback_uses_only_one_active_exact_label_page() {
    let held = |relations: &str| {
        crate::json::parse(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","relations":[{relations}]}}"#
        ))
        .unwrap()
    };
    let one =
        r#"{"type":"discogs","url":{"resource":"https://www.discogs.com/label/33088-Example"}}"#;
    let retired =
        r#"{"type":"discogs","ended":true,"url":{"resource":"https://www.discogs.com/label/2"}}"#;
    let artist = r#"{"type":"discogs","url":{"resource":"https://www.discogs.com/artist/7"}}"#;
    let other = r#"{"type":"discogs","url":{"resource":"https://www.discogs.com/label/2"}}"#;
    assert_eq!(
        label_links(&held(&format!("{one},{retired},{artist}"))).1,
        Some(33088)
    );
    assert_eq!(label_links(&held(&format!("{one},{other}"))).1, None);
    assert_eq!(label_links(&held(artist)).1, None);
}
