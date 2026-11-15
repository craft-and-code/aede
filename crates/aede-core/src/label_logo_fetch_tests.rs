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
