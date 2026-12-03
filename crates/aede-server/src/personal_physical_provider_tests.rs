use super::*;
use serde_json::json;

#[test]
fn m2_continuity_audit_physical_release_response_retains_the_confirmed_uuid_identity() {
    let lower = "abcdef01-2345-4678-9abc-abcdef012345";
    let upper = lower.to_ascii_uppercase();
    let other = "abcdef02-2345-4678-9abc-abcdef012345";
    let group = "fedcba01-2345-4678-9abc-abcdef012345";
    let mut failures = Vec::new();
    for (queried, returned, accepted) in [
        (lower, Some(lower), true),
        (upper.as_str(), Some(upper.as_str()), true),
        (upper.as_str(), Some(lower), true),
        (lower, Some(upper.as_str()), true),
        (lower, Some(other), false),
        (upper.as_str(), Some(other), false),
        (lower, None, false),
    ] {
        let mut inventory = aede_core::user::UserData::default();
        let row = physical::put(
            &mut inventory,
            "listener",
            &"1".repeat(64),
            0,
            physical::Item {
                title: "Confirmed physical edition".into(),
                format: "cd".into(),
                status: "owned".into(),
                musicbrainz: Some(queried.into()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        let before = aede_core::user::to_json(&inventory);
        let mut document = json!({
            "title":"Confirmed physical edition",
            "release-group":{"id":group},
            "relations":[{"type":"discogs","url":{"resource":"https://www.discogs.com/release/123-Example"}}]
        });
        if let Some(id) = returned {
            document["id"] = json!(id);
        }
        let response = aede_core::json::parse(&document.to_string()).unwrap();
        let original_response = response.to_string_compact();
        let result = release_metadata_response(&response, row.item.musicbrainz.as_deref().unwrap());
        match result {
            Ok(value) if accepted => {
                assert_eq!(value, document, "response identity must not be rewritten");
                assert_eq!(value["release-group"]["id"], group);
                #[cfg(feature = "fetch")]
                assert_eq!(discogs_release(&value), Some(123));
            }
            Err(error) if !accepted => {
                assert_eq!(error.status, StatusCode::BAD_GATEWAY);
                assert_eq!(error.code, "physical_provider_failed");
            }
            result => failures.push(format!(
                "queried={queried}, returned={returned:?}: expected accepted={accepted}, actual accepted={}",
                result.is_ok()
            )),
        }
        assert_eq!(aede_core::user::to_json(&inventory), before);
        assert_eq!(response.to_string_compact(), original_response);
        assert_eq!(row.item.musicbrainz.as_deref(), Some(queried));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(feature = "fetch")]
#[test]
fn discogs_resolution_uses_only_one_exact_release_relationship() {
    let relation = |url: &str| json!({"type":"discogs","url":{"resource":url}});
    assert_eq!(
        discogs_release(
            &json!({"relations":[relation("https://www.discogs.com/release/123-Example")]})
        ),
        Some(123)
    );
    for url in [
        "https://www.discogs.com/master/123",
        "https://evil.example/release/123",
        "https://www.discogs.com/release/0",
    ] {
        assert_eq!(discogs_release(&json!({"relations":[relation(url)]})), None);
    }
    assert_eq!(
        discogs_release(
            &json!({"relations":[relation("https://www.discogs.com/release/123"),relation("https://www.discogs.com/release/456")]})
        ),
        None
    );
}
#[test]
fn barcode_candidates_are_bounded_exact_products_and_keep_release_provenance() {
    let row = json!({"id":"12345678-1234-1234-1234-123456789abc","title":"Example edition","barcode":"0036000291452","media":[{"format":"CD"}],"artist-credit":[{"name":"Example Artist"}]});
    let mut rows = vec![row; 30];
    rows.insert(
        0,
        json!({"id":"not-an-id","title":"Wrong edition","barcode":"036000291452"}),
    );
    let out = identify_candidates(&json!({"releases":rows}), "036000291452").unwrap();
    assert_eq!(out.len(), 25);
    assert_eq!(out[0]["formats"][0], "CD");
    assert_eq!(out[0]["artist"], "Example Artist");
    assert_eq!(
        out[0]["source"],
        "https://musicbrainz.org/release/12345678-1234-1234-1234-123456789abc"
    );
    assert!(identify_candidates(&json!({"error":"unavailable"}), "036000291452").is_err());
}
#[test]
fn resale_quotes_refuse_errors_wrong_currencies_and_invalid_counts() {
    assert!(price_values(&json!({"message":"rate limited"}), "EUR").is_err());
    for invalid in [
        json!({"value":-1,"currency":"EUR"}),
        json!({"value":12,"currency":"USD"}),
        json!("unknown"),
    ] {
        assert!(price_values(&json!({"lowest_price":invalid,"num_for_sale":3}), "EUR").is_err());
    }
    assert!(price_values(&json!({"lowest_price":null,"num_for_sale":-1}), "EUR").is_err());
    assert_eq!(
        price_values(&json!({"lowest_price":null,"num_for_sale":0}), "EUR").unwrap(),
        (json!(null), json!(0))
    );
}

#[test]
fn exact_ean_identification_accepts_the_same_product_returned_as_upc() {
    let value = json!({"releases":[{
        "id":"74b76679-bb33-4fe7-9662-13f7e95da457", "title":"Master of Puppets",
        "barcode":"602557932447", "artist-credit":[{"name":"Metallica"}],
        "media":[{"format":"CD"},{"format":"CD"},{"format":"CD"}]
    }]});
    let rows = identify_candidates(&value, "0602557932447").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "Master of Puppets");
    assert_eq!(rows[0]["artist"], "Metallica");
    assert_eq!(rows[0]["formats"], json!(["CD", "CD", "CD"]));
    assert!(
        identify_candidates(&value, "036000291452")
            .unwrap()
            .is_empty()
    );
}

#[cfg(feature = "fetch")]
#[test]
#[ignore = "explicit MusicBrainz network probe; set AEDE_PHYSICAL_BARCODE_PROBE"]
fn explicit_physical_barcode_provider_probe() {
    let code = std::env::var("AEDE_PHYSICAL_BARCODE_PROBE")
        .expect("set the explicitly requested public barcode");
    assert!(physical::barcode(&code));
    let mut provider = Providers::default();
    let reply =
        identify_response(&mut provider.mb, &code).expect("actual MusicBrainz transport response");
    let value: serde_json::Value = serde_json::from_str(&reply.to_string_compact()).unwrap();
    let candidates = identify_candidates(&value, &code).unwrap();
    println!("{} exact candidates", candidates.len());
    for candidate in &candidates {
        println!(
            "{} · {} · {}",
            candidate["artist"], candidate["title"], candidate["source"]
        );
    }
    assert!(
        !candidates.is_empty(),
        "requested public barcode should resolve in this explicit probe"
    );
}

#[cfg(feature = "fetch")]
#[test]
fn identification_retries_one_busy_response_but_not_other_provider_refusals() {
    use aede_core::http::Error;
    let mut attempts = 0;
    let mut waits = 0;
    let out = request_identification(
        || {
            attempts += 1;
            if attempts == 1 {
                Err(Error::RateLimited)
            } else {
                Ok(aede_core::json::Json::Null)
            }
        },
        || waits += 1,
    );
    assert!(out.is_ok());
    assert_eq!((attempts, waits), (2, 1));
    for refusal in [
        Error::RateLimited,
        Error::Status(429),
        Error::Status(403),
        Error::Network("offline".into()),
        Error::NotJson("html".into()),
    ] {
        let mut attempts = 0;
        let out = request_identification(
            || {
                attempts += 1;
                Err(refusal.clone())
            },
            || {},
        );
        assert_eq!(out, Err(refusal.clone()));
        assert_eq!(attempts, if refusal == Error::RateLimited { 2 } else { 1 });
    }
    assert_eq!(
        identification_failure(Error::RateLimited).code,
        "physical_provider_busy"
    );
    assert_eq!(
        identification_failure(Error::Status(429)).code,
        "physical_provider_limited"
    );
    assert_eq!(
        identification_failure(Error::Network("secret".into())).code,
        "physical_provider_network"
    );
    assert!(
        !identification_failure(Error::Network("secret".into()))
            .message
            .contains("secret")
    );
}
