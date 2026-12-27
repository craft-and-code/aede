//! Tests for [`super`], split out of `wikipedia.rs`.
//!
//! The two fixtures below are abbreviated responses in the shape the two
//! endpoints answer with. They are here so that what the program *concludes*
//! from an answer is proven without a network — the same arrangement
//! `musicbrainz_tests.rs` uses.
//!
//! **Both have since been checked against the live endpoints**, which is not a
//! formality: they were written from the documented shape and nobody had ever
//! held them next to a real answer. The shape held. The *content* did not —
//! `Q11649` was labelled Marilyn Manson here and is in fact **Nirvana**, an
//! invention that would have sent the next reader looking for a bug in the
//! wrong place. The titles below are now what `Special:EntityData/Q11649.json`
//! actually answers. A fixture is a claim about somebody else's service, and a
//! claim nobody has checked is a guess with a test around it.

use super::*;
use crate::json::parse;

/// `Special:EntityData/Q11649.json`, cut down to the parts that are read.
///
/// The real document is large — every statement, every label, every sitelink —
/// and none of the rest is looked at. A fixture that reproduced all of it
/// would prove nothing extra and hide what is actually being asserted.
///
/// The two titles are what the live endpoint answered when this was checked;
/// the sister-project entries are kept because one test exists to prove that
/// `enwikiquote` is not mistaken for `enwiki`.
const ENTITY: &str = r#"{
  "entities": {
    "Q11649": {
      "type": "item",
      "id": "Q11649",
      "labels": { "en": { "language": "en", "value": "Nirvana" } },
      "sitelinks": {
        "commonswiki": { "site": "commonswiki", "title": "Category:Nirvana" },
        "enwiki": {
          "site": "enwiki",
          "title": "Nirvana (band)",
          "badges": []
        },
        "enwikiquote": { "site": "enwikiquote", "title": "Nirvana" },
        "frwiki": { "site": "frwiki", "title": "Nirvana (groupe)", "badges": [] }
      }
    }
  }
}"#;

/// `…/api/rest_v1/page/summary/Marilyn_Manson_(band)`, likewise abbreviated.
///
/// A different artist from [`ENTITY`] on purpose, and not an oversight: the two
/// endpoints are read by two functions with two tests, and these are the two
/// answers that were actually checked against the live services. Making them
/// one journey would have meant inventing half of one of them.
const SUMMARY: &str = r#"{
  "type": "standard",
  "title": "Marilyn Manson",
  "lang": "en",
  "extract": "Marilyn Manson is an American rock band formed in Fort Lauderdale, Florida, in 1989.",
  "content_urls": {
    "desktop": {
      "page": "https://en.wikipedia.org/wiki/Marilyn_Manson_(band)"
    },
    "mobile": {
      "page": "https://en.m.wikipedia.org/wiki/Marilyn_Manson_(band)"
    }
  }
}"#;

fn json(text: &str) -> crate::json::Json {
    parse(text).expect("the fixture is valid JSON")
}

#[test]
fn the_entity_id_is_read_from_the_end_of_whatever_shape_the_link_has() {
    for link in [
        "https://www.wikidata.org/wiki/Q11649",
        "https://www.wikidata.org/wiki/Q11649/",
        "http://www.wikidata.org/entity/Q11649",
    ] {
        assert_eq!(
            entity_id(link).as_deref(),
            Some("Q11649"),
            "MusicBrainz returns this relationship in more than one shape: {link}"
        );
    }
}

#[test]
fn a_link_that_is_not_an_entity_yields_nothing_rather_than_a_bad_request() {
    // Each of these would otherwise be sent out as a lookup that cannot
    // succeed, and a request that was never going to work reads, three steps
    // later, as the service refusing us.
    for link in [
        "https://www.wikidata.org/wiki/Property:P31",
        "https://www.wikidata.org/wiki/Special:EntityData",
        "https://en.wikipedia.org/wiki/Nirvana_(band)",
        "https://www.wikidata.org/wiki/Q",
        "https://www.wikidata.org/wiki/Q11a49",
        "https://example.org/wiki/Q11649",
        "https://www.wikidata.org.example.org/wiki/Q11649",
        "https://www.wikidata.org@localhost/wiki/Q11649",
        "",
    ] {
        assert_eq!(entity_id(link), None, "not an entity id: {link}");
    }
}

#[test]
fn the_first_language_that_has_an_article_wins() {
    let doc = json(ENTITY);
    assert_eq!(
        article(&doc, "Q11649", &["fr", "en"]),
        Some(Article {
            lang: "fr".to_string(),
            title: "Nirvana (groupe)".to_string(),
        }),
        "the reader's own language is preferred when it has an article"
    );
    assert_eq!(
        article(&doc, "Q11649", &["de", "en"]),
        Some(Article {
            lang: "en".to_string(),
            title: "Nirvana (band)".to_string(),
        }),
        "and the chain falls through to the next language, not to nothing"
    );
    assert_eq!(
        article(&doc, "Q11649", &["de", "es"]),
        None,
        "no article in any language asked for is an answer, not a failure"
    );
}

#[test]
fn a_sister_project_is_not_mistaken_for_an_encyclopaedia_article() {
    // `enwikiquote` sits in the same list and holds quotations, not a
    // description. Matching on a prefix rather than on the exact site name is
    // how a summary ends up being someone's collected sayings.
    let doc = json(ENTITY);
    let found = article(&doc, "Q11649", &["en"]).expect("an article");
    assert_eq!(found.title, "Nirvana (band)");
}

#[test]
fn a_sitelink_cannot_claim_a_different_site_from_its_index_key() {
    let body =
        r#"{"entities":{"Q1":{"sitelinks":{"frwiki":{"site":"frwiki","title":"Exemple"}}}}}"#;
    let matching = json(body);
    assert!(validate_entity(&matching, "Q1").is_ok());
    assert_eq!(article(&matching, "Q1", &["fr"]).unwrap().title, "Exemple");

    for site in [r#""enwiki""#, r#""frwikiquote""#, "null"] {
        let response = json(&body.replace(r#""site":"frwiki""#, &format!(r#""site":{site}"#)));
        assert!(validate_entity(&response, "Q1").is_err());
        assert!(article(&response, "Q1", &["fr"]).is_none());
    }
}

#[test]
fn an_answer_about_another_id_is_still_read_when_it_is_unambiguous() {
    // Wikidata answers a redirected entity under the target's id. One entity
    // in the document means there is no question which one was meant.
    let doc = json(ENTITY);
    assert!(validate_entity(&doc, "Q99999").is_ok());
    assert_eq!(
        article(&doc, "Q99999", &["en"]).map(|a| a.title),
        Some("Nirvana (band)".to_string()),
        "a redirect is followed rather than reported as nothing"
    );
}

#[test]
fn an_unreadable_entity_identity_cannot_supply_a_biography_or_an_image() {
    for (key, declared) in [("Q1", r#""Q42""#), ("P18", r#""P18""#), ("Q1", "null")] {
        let response = json(&format!(
            r#"{{"entities":{{"{key}":{{
                "id":{declared},
                "sitelinks":{{"enwiki":{{"title":"Unrelated"}}}},
                "claims":{{"P18":[{{"mainsnak":{{"datavalue":{{"value":"Unrelated.png"}}}}}}]}}
            }}}}}}"#
        ));
        assert!(validate_entity(&response, "Q1").is_err());
        assert!(article(&response, "Q1", &["en"]).is_none());
        assert!(validate_portrait(&response, "Q1").is_err());
        assert!(portrait_file(&response, "Q1").is_none());
    }
}

#[test]
fn wikidata_missing_items_cannot_confirm_biographies_or_image_absences() {
    for body in [
        r#"{"entities":{"Q42":{"id":"Q42","missing":""}}}"#,
        r#"{"entities":{"Q43":{"id":"Q43","missing":"","sitelinks":{"enwiki":{"title":"Obsolete"}}}}}"#,
    ] {
        let response = json(body);
        assert!(validate_entity(&response, "Q42").is_err());
        assert!(article(&response, "Q42", &["en"]).is_none());
        assert!(validate_portrait(&response, "Q42").is_err());
        assert!(validate_logo(&response, "Q42").is_err());
    }
}

#[test]
fn a_title_becomes_an_address_without_leaving_anything_raw() {
    let url = summary_url(&Article {
        lang: "en".to_string(),
        title: "Marilyn Manson (band)".to_string(),
    });
    assert_eq!(
        url,
        "https://en.wikipedia.org/api/rest_v1/page/summary/Marilyn_Manson_%28band%29"
    );

    // Titles are not ASCII, and a raw byte in a path is where a request stops
    // being the one that was intended.
    let url = summary_url(&Article {
        lang: "fr".to_string(),
        title: "Édith Piaf".to_string(),
    });
    assert_eq!(
        url, "https://fr.wikipedia.org/api/rest_v1/page/summary/%C3%89dith_Piaf",
        "and the language chooses the host, not just the text"
    );
}

#[test]
fn the_paragraph_arrives_with_its_credit_or_not_at_all() {
    // Asked about one article and answered about another, which is the redirect
    // case this function exists for — and no longer a contrived one, since the
    // two fixtures are two real answers about two different artists.
    let asked = Article {
        lang: "en".to_string(),
        title: "Nirvana (band)".to_string(),
    };
    let found = prose(&json(SUMMARY), &asked).expect("an extract");
    assert!(
        found
            .text
            .starts_with("Marilyn Manson is an American rock band")
    );
    assert_eq!(
        found.url, "https://en.wikipedia.org/wiki/Marilyn_Manson_(band)",
        "the canonical address is preferred over the one asked for: a title may \
         have been redirected, and a credit has to point where the reader will \
         land rather than where we knocked"
    );
    assert_eq!(found.lang, "en");
    assert_eq!(found.licence, LICENCE);
}

#[test]
fn a_response_with_no_canonical_url_is_still_credited() {
    // The type cannot hold the words without the attribution, so a response
    // missing `content_urls` must produce an address rather than a `None` that
    // silently loses the paragraph.
    let asked = Article {
        lang: "fr".to_string(),
        title: "Édith Piaf".to_string(),
    };
    let found = prose(
        &json(r#"{"lang":"fr","extract":"Chanteuse française."}"#),
        &asked,
    )
    .expect("an extract");
    assert_eq!(found.url, "https://fr.wikipedia.org/wiki/%C3%89dith_Piaf");
    assert_eq!(found.licence, LICENCE);
}

#[test]
fn an_unusable_canonical_url_keeps_the_queried_article_attribution() {
    let asked = Article {
        lang: "fr".into(),
        title: "Édith Piaf".into(),
    };
    for url in [
        "",
        " ",
        "\t\r\n",
        "https://en.wikipedia.org/wiki/Edith_Piaf",
        "https://fr.wikipedia.org/wiki/",
        "https://fr.wikipedia.org/wiki/Édith Piaf",
    ] {
        let mut response = json(r#"{"lang":"fr","extract":"Chanteuse française."}"#);
        let mut desktop = Json::obj();
        desktop.set("page", url.into());
        let mut content_urls = Json::obj();
        content_urls.set("desktop", desktop);
        response.set("content_urls", content_urls);
        let found = prose(&response, &asked).unwrap();
        assert_eq!(found.url, "https://fr.wikipedia.org/wiki/%C3%89dith_Piaf");
        assert_eq!(found.lang, "fr");
        assert_eq!(found.licence, LICENCE);
    }
}

#[test]
fn a_page_with_nothing_to_say_says_nothing() {
    let asked = Article {
        lang: "en".to_string(),
        title: "Manson".to_string(),
    };
    for body in [
        r#"{"type":"disambiguation","title":"Manson"}"#,
        r#"{"extract":"   "}"#,
        r#"{"extract":""}"#,
    ] {
        assert_eq!(
            prose(&json(body), &asked),
            None,
            "an empty extract is an absence, not a paragraph: {body}"
        );
    }
}

#[test]
fn a_null_extract_requires_a_recognized_summary_type() {
    assert!(validate_summary(&json(r#"{"type":"standard","extract":null}"#)).is_ok());
    assert!(validate_summary(&json(r#"{"extract":null}"#)).is_err());
    assert!(validate_summary(&json(r#"{"type":"standard","extract":[]}"#)).is_err());
}

#[test]
fn the_language_of_the_answer_beats_the_language_that_was_asked() {
    // Asking a language edition can land on an article that declares another;
    // storing the one that was asked would label the text wrongly, and the
    // label is what tells a reader what they are about to read.
    let asked = Article {
        lang: "en".to_string(),
        title: "Whatever".to_string(),
    };
    let found = prose(&json(r#"{"lang":"fr","extract":"Un texte."}"#), &asked).expect("an extract");
    assert_eq!(found.lang, "fr");
}

/// `Special:EntityData/Q11649.json`, checked on 2026-10-03 and reduced to P18.
/// Qualifiers, references and other properties do not affect this selection.
const ENTITY_WITH_PORTRAIT: &str = r#"{
  "entities": {
    "Q11649": {
      "type": "item",
      "id": "Q11649",
      "claims": {
        "P18": [
          {
            "mainsnak": {
              "snaktype": "value",
              "property": "P18",
              "datavalue": {
                "value": "Nirvana around 1992.jpg",
                "type": "string"
              },
              "datatype": "commonsMedia"
            },
            "type": "statement",
            "rank": "normal"
          }
        ]
      },
      "sitelinks": {}
    }
  }
}"#;

#[test]
fn the_portrait_is_read_from_the_p18_claim() {
    assert_eq!(
        portrait_file(&json(ENTITY_WITH_PORTRAIT), "Q11649").as_deref(),
        Some("Nirvana around 1992.jpg")
    );
}

fn portrait_claim() -> Json {
    json(ENTITY_WITH_PORTRAIT)
        .get("entities")
        .unwrap()
        .get("Q11649")
        .unwrap()
        .get("claims")
        .unwrap()
        .get("P18")
        .unwrap()
        .as_arr()
        .unwrap()[0]
        .clone()
}

fn with_portraits(statements: Vec<Json>) -> Json {
    let mut claims = Json::obj();
    claims.set("P18", Json::Arr(statements));
    let mut entity = Json::obj();
    entity.set("claims", claims);
    let mut entities = Json::obj();
    entities.set("Q11649", entity);
    let mut response = Json::obj();
    response.set("entities", entities);
    response
}

#[test]
fn unusable_portrait_statements_do_not_hide_a_valid_later_image() {
    let valid = portrait_claim();
    let mut deprecated = valid.clone();
    deprecated.set("rank", "deprecated".into());
    let mut missing = valid.clone();
    let mut snak = Json::obj();
    snak.set("snaktype", "novalue".into());
    missing.set("mainsnak", snak);
    assert_eq!(
        portrait_file(&with_portraits(vec![deprecated.clone()]), "Q11649"),
        None
    );
    let response = with_portraits(vec![deprecated, missing, valid]);
    assert_eq!(
        portrait_file(&response, "Q11649").as_deref(),
        Some("Nirvana around 1992.jpg")
    );
}

#[test]
fn unreadable_image_statement_values_are_failures_instead_of_cached_absences() {
    for property in ["P18", "P154"] {
        for statements in [
            "[null]",
            "[{}]",
            r#"[{"rank":false,"mainsnak":{"datavalue":{"value":"Example.jpg"}}}]"#,
            r#"[{"rank":"unknown","mainsnak":{"datavalue":{"value":"Example.jpg"}}}]"#,
            r#"[{"mainsnak":false}]"#,
            r#"[{"mainsnak":{"snaktype":false}}]"#,
            r#"[{"mainsnak":{"snaktype":"unknown"}}]"#,
            r#"[{"mainsnak":{"property":"P999","snaktype":"novalue"}}]"#,
            r#"[{"mainsnak":{}}]"#,
            r#"[{"mainsnak":{"datavalue":false}}]"#,
            r#"[{"mainsnak":{"datavalue":{"value":1}}}]"#,
            r#"[{"mainsnak":{"datavalue":{"value":"Example.jpg","type":false}}}]"#,
        ] {
            let reply = json(&format!(
                r#"{{"entities":{{"Q1":{{"claims":{{"{property}":{statements}}}}}}}}}"#
            ));
            let result = if property == "P18" {
                validate_portrait(&reply, "Q1")
            } else {
                validate_logo(&reply, "Q1")
            };
            assert!(result.is_err(), "{property}: {statements}");
        }
        for statements in [
            "[]",
            r#"[{"rank":"deprecated"}]"#,
            r#"[{"mainsnak":{"snaktype":"novalue"}}]"#,
            r#"[{"mainsnak":{"snaktype":"somevalue"}}]"#,
            r#"[{"mainsnak":{"datavalue":{"value":""}}}]"#,
            r#"[{"rank":"preferred","mainsnak":{"snaktype":"value","datavalue":{"value":"Example.jpg","type":"string"}}}]"#,
        ] {
            let reply = json(&format!(
                r#"{{"entities":{{"Q1":{{"claims":{{"{property}":{statements}}}}}}}}}"#
            ));
            let result = if property == "P18" {
                validate_portrait(&reply, "Q1")
            } else {
                validate_logo(&reply, "Q1")
            };
            assert!(result.is_ok(), "{property}: {statements}");
        }
    }
}

#[test]
fn a_preferred_portrait_wins_over_an_earlier_normal_statement() {
    // Mutate the verified statement to exercise ranking independently of the
    // current live entity's editorial choices.
    let normal = portrait_claim();
    let mut preferred = normal.clone();
    preferred.set("rank", "preferred".into());
    let mut snak = preferred.get("mainsnak").unwrap().clone();
    let mut value = snak.get("datavalue").unwrap().clone();
    value.set("value", "Preferred portrait.jpg".into());
    snak.set("datavalue", value);
    preferred.set("mainsnak", snak);
    let response = with_portraits(vec![normal, preferred]);
    assert_eq!(
        portrait_file(&response, "Q11649").as_deref(),
        Some("Preferred portrait.jpg")
    );
}

#[test]
fn a_disambiguation_extract_is_not_an_artist_biography() {
    let asked = Article {
        lang: "en".into(),
        title: "Nirvana".into(),
    };
    for kind in [
        "disambiguation",
        "mainpage",
        "no-extract",
        "wikidata_preview",
    ] {
        let mut response = json(SUMMARY);
        response.set("type", kind.into());
        assert_eq!(prose(&response, &asked), None, "{kind}");
    }
}

#[test]
fn an_entity_with_no_p18_has_no_portrait() {
    // `ENTITY` carries labels and sitelinks and no claims at all — the shape
    // most artists actually answer with, since most have never had an image
    // linked on Wikidata.
    assert_eq!(portrait_file(&json(ENTITY), "Q11649"), None);
    assert_eq!(
        portrait_file(&json(r#"{"entities":{"Q1":{"claims":{}}}}"#), "Q1"),
        None
    );
}

#[test]
fn a_redirected_entity_is_still_read() {
    // The same reasoning `article`'s own redirect test proves: Wikidata
    // answers a redirected entity under the target's id, and one entity in
    // the document is no ambiguity about which that is.
    let redirected = json(
        r#"{"entities":{"Q99999999":{"claims":{"P18":[
            {"mainsnak":{"datavalue":{"value":"Redirected.jpg"}}}
        ]}}}}"#,
    );
    assert_eq!(
        portrait_file(&redirected, "Q123").as_deref(),
        Some("Redirected.jpg"),
        "a redirect is followed rather than reported as nothing"
    );
}

#[test]
fn commons_file_url_encodes_the_filename_like_an_article_title() {
    assert_eq!(
        commons_file_url("Nirvana in Rome 1994.jpg", 1000),
        "https://commons.wikimedia.org/wiki/Special:FilePath/\
         Nirvana_in_Rome_1994.jpg?width=1000"
    );
}
