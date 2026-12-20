use super::*;

#[test]
fn artwork_lookups_admit_merged_identifiers_but_refuse_unusable_canonical_ids() {
    let original = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let response = crate::json::parse(&format!(r#"{{"id":"{canonical}"}}"#)).unwrap();
    assert_eq!(
        lookup_with("artist", original, || Ok(response.clone())).unwrap(),
        Some(response)
    );
    for invalid in ["", "not-a-uuid", "https://example.test/label"] {
        let mut response = Json::obj();
        response.set("id", invalid.into());
        assert!(lookup_with("artist", original, || Ok(response)).is_err());
    }
    assert_eq!(
        lookup_with("artist", original, || Err(http::Error::Status(404))).unwrap(),
        None
    );
    assert!(lookup_with("artist", original, || Err(http::Error::Status(429))).is_err());
    let mut requested = false;
    assert!(
        lookup_with("artist", "not-an-id", || {
            requested = true;
            Ok(Json::obj())
        })
        .is_err()
    );
    assert!(
        !requested,
        "invalid selectors are refused before provider access"
    );
}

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
fn exact_edition_keeps_symbolic_label_credits_distinct() {
    let response = crate::json::parse(
        r#"{"label-info":[
        {"label":{"name":"???","id":"11111111-1111-4111-8111-111111111111"}},
        {"label":{"name":"!!!","id":"22222222-2222-4222-8222-222222222222"}}
    ]}"#,
    )
    .unwrap();
    let key = text::SearchText::new("!!!").unwrap().into_key();
    assert_eq!(
        edition_labels(&response, &key).collect::<Vec<_>>(),
        ["22222222-2222-4222-8222-222222222222"]
    );
}

#[test]
fn an_unsupported_preferred_wikidata_logo_leaves_a_supported_normal_logo_available() {
    let response = crate::json::parse(
        r#"{"entities":{"Q1":{"claims":{"P154":[
        {"rank":"preferred","mainsnak":{"datavalue":{"value":"Original TIFF.tiff"}}},
        {"rank":"normal","mainsnak":{"datavalue":{"value":"Example.svg"}}},
        {"rank":"normal","mainsnak":{"datavalue":{"value":"Second logo.png"}}}
    ]}}}}"#,
    )
    .unwrap();
    assert_eq!(
        wikidata_logo_filename(&response, "Q1").unwrap().as_deref(),
        Some("Example.svg")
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

#[test]
fn m1_audit_artwork_discovery_keeps_malformed_musicbrainz_answers_retryable() {
    let id = "11111111-1111-4111-8111-111111111111";
    for (kind, malformed) in [
        ("artist", r#""relations":null"#),
        ("artist", r#""relations":[{"type":"wikidata","url":null}]"#),
        (
            "label",
            r#""relations":[{"type":"discogs","url":{"resource":17}}]"#,
        ),
        (
            "artist",
            r#""relations":[{"type":"official homepage","url":{}}]"#,
        ),
        (
            "artist",
            r#""relations":[{"type":"logo","url":{"resource":null}}]"#,
        ),
        (
            "artist",
            r#""relations":[{"type":"member of band","artist":null}]"#,
        ),
        ("release", r#""label-info":false"#),
        ("release", r#""label-info":[{"label":{"name":17}}]"#),
    ] {
        let response = crate::json::parse(&format!(r#"{{"id":"{id}",{malformed}}}"#)).unwrap();
        assert!(
            lookup_with(kind, id, || Ok(response)).is_err(),
            "{kind}: {malformed}"
        );
    }
    for compatible in [
        "",
        r#", "relations":[]"#,
        r#", "relations":[{"type":"future URL relation","url":null}]"#,
        r#", "label-info":[{"label":null}]"#,
        r#", "label-info":[]"#,
    ] {
        let response = crate::json::parse(&format!(r#"{{"id":"{id}"{compatible}}}"#)).unwrap();
        for kind in ["artist", "label", "release"] {
            assert_eq!(
                lookup_with(kind, id, || Ok(response.clone())).unwrap(),
                Some(response.clone())
            );
        }
    }
}

#[test]
fn m1_audit_artwork_discovery_cannot_treat_unreadable_retirement_as_an_active_link() {
    let id = "11111111-1111-4111-8111-111111111111";
    for kind in ["logo", "discogs"] {
        let endpoint = if kind == "discogs" { "label" } else { "artist" };
        for malformed in ["17", r#""true""#, "[]", "{}"] {
            let response = crate::json::parse(&format!(
                r#"{{"id":"{id}","relations":[{{"type":"{kind}","ended":{malformed},"url":{{"resource":"https://example.test/"}}}}]}}"#
            )).unwrap();
            assert!(
                lookup_with(endpoint, id, || Ok(response)).is_err(),
                "{kind}: {malformed}"
            );
        }
        for ended in ["null", "false", "true"] {
            let response = crate::json::parse(&format!(
                r#"{{"id":"{id}","relations":[{{"type":"{kind}","ended":{ended},"url":{{"resource":"https://example.test/"}}}}]}}"#
            )).unwrap();
            assert!(
                lookup_with(endpoint, id, || Ok(response)).is_ok(),
                "compatible {kind}: {ended}"
            );
        }
    }
}

#[test]
fn m1_audit_artwork_discovery_cannot_publish_new_entity_parser_refusals_as_absences() {
    let id = "11111111-1111-4111-8111-111111111111";
    for (kind, malformed) in [
        ("artist", r#""name":17"#),
        ("artist", r#""genres":false"#),
        ("artist", r#""aliases":[null]"#),
        ("artist", r#""life-span":17"#),
        ("label", r#""name":17"#),
    ] {
        let response = crate::json::parse(&format!(
            r#"{{"id":"{id}",{malformed},"relations":[{{"type":"wikidata","url":{{"resource":"https://www.wikidata.org/wiki/Q1"}}}}]}}"#
        )).unwrap();
        assert!(
            lookup_with(kind, id, || Ok(response)).is_err(),
            "{kind}: {malformed}"
        );
    }
    for (kind, unused) in [
        ("artist", r#""genres":false,"aliases":[null],"name":17"#),
        ("label", r#""name":17"#),
    ] {
        let response = crate::json::parse(&format!(
            r#"{{"id":"{id}",{unused},"relations":[{{"type":"logo","url":{{"resource":"https://commons.wikimedia.org/wiki/File:Example.svg"}}}}]}}"#
        )).unwrap();
        assert!(direct_logo(&response).is_some());
        assert!(
            lookup_with(kind, id, || Ok(response)).is_ok(),
            "direct {kind}: {unused}"
        );
    }
    for (kind, unused) in [
        ("label", r#""genres":false,"life-span":17"#),
        ("release", r#""name":17,"genres":false,"label-info":[]"#),
    ] {
        let response = crate::json::parse(&format!(r#"{{"id":"{id}",{unused}}}"#)).unwrap();
        assert!(
            lookup_with(kind, id, || Ok(response)).is_ok(),
            "unused {kind}: {unused}"
        );
    }
}
