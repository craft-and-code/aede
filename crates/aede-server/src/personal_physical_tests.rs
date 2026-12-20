use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
use serde_json::json;

#[test]
fn m2_nested_object_audit_physical_edits_reject_positional_objects_without_writing() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (addr, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(addr, "alice");
    let endpoint = "/api/me/v1/physical-items";
    let path = aede_core::user::user_path(&fixture.0.data_dir);
    let item = serde_json::to_value(aede_core::physical::Item {
        title: "Physical copy".into(),
        format: "cd".into(),
        status: "owned".into(),
        ..Default::default()
    })
    .unwrap();
    let fields = [
        "artist",
        "title",
        "format",
        "edition",
        "barcode",
        "year",
        "label",
        "catalogue_number",
        "country",
        "matrix",
        "location",
        "notes",
        "tags",
        "status",
        "parent",
        "condition",
        "wear",
        "acquisition",
        "expected",
        "details",
        "musicbrainz",
        "discogs",
        "digital_reference",
        "estimated",
        "asking",
        "sold",
        "sold_at",
    ];
    let positional = fields
        .iter()
        .map(|field| item[*field].clone())
        .collect::<Vec<_>>();
    let mut failures = Vec::new();
    for (index, (pointer, value)) in [
        ("", json!(positional)),
        ("/condition", json!([])),
        ("/wear", json!([])),
        ("/acquisition", json!([])),
        ("/acquisition/paid", json!([123, "EUR"])),
        ("/acquisition/shipping", json!([123, "EUR"])),
        ("/estimated", json!([123, "EUR"])),
        ("/asking", json!([123, "EUR"])),
        ("/sold", json!([123, "EUR"])),
        ("/expected", json!([["Disc", 1, 1]])),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("{:064x}", index + 10);
        let mut malformed = item.clone();
        *malformed.pointer_mut(pointer).unwrap() = value;
        let before = std::fs::read(&path).ok();
        let (status, reply, _) = http(
            addr,
            "POST",
            endpoint,
            Some(&alice),
            &json!({"action":"save","id":id,"expected":0,"item":malformed}).to_string(),
        );
        if status != 400 || std::fs::read(&path).ok() != before {
            failures.push(format!("{pointer:?}: status={status}, reply={reply}"));
        }
    }
    let id = "f".repeat(64);
    let (status, reply, _) = http(
        addr,
        "POST",
        endpoint,
        Some(&alice),
        &json!({"action":"save","id":id,"expected":0,"item":item}).to_string(),
    );
    assert_eq!(status, 200, "object item remains valid: {reply}");
    for (action, field, value) in [
        (
            "lend",
            "loan",
            json!(["", "Morgan", "", "2026-11-26", "", null, ""]),
        ),
        (
            "photo",
            "photo",
            json!(["e".repeat(64), "cover", "Original", "png", null, ""]),
        ),
    ] {
        let revision = http(
            addr,
            "GET",
            &format!("{endpoint}?id={id}"),
            Some(&alice),
            "",
        )
        .1["item"]["revision"]
            .clone();
        let mut body = json!({"action":action,"id":id,"expected":revision});
        body[field] = value;
        if action == "photo" {
            body["hex"] = json!(aede_core::physical::assets::encode(include_bytes!(
                "../../aede-core/tests/fixtures/images/rgba.png"
            )));
        }
        let before = std::fs::read(&path).unwrap();
        let (status, reply, _) = http(addr, "POST", endpoint, Some(&alice), &body.to_string());
        if status != 400 || std::fs::read(&path).unwrap() != before {
            failures.push(format!("{field}: status={status}, reply={reply}"));
        }
    }
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn inventory_values_keep_currencies_separate_and_count_a_box_only_once() {
    use aede_core::physical::{self, Item, Money};
    let mut data = aede_core::user::UserData::default();
    let root = format!("{:064x}", 1);
    for (n, currency, minor, parent) in [
        (1, "EUR", 10_000, None),
        (2, "EUR", 5_000, Some(root.clone())),
        (3, "USD", 2_000, None),
    ] {
        physical::put(
            &mut data,
            "example",
            &format!("{n:064x}"),
            0,
            Item {
                title: "Example copy".into(),
                format: "cd".into(),
                status: "owned".into(),
                parent,
                estimated: Some(Money {
                    minor,
                    currency: currency.into(),
                }),
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }
    let value = super::view(&data.physical_items, &super::Filter::default()).unwrap();
    assert_eq!(
        value["statistics"]["values"],
        json!({"EUR":10_000,"USD":2_000})
    );
    assert_eq!(value["statistics"]["valued"], 2);
    assert_eq!(value["statistics"]["roots"], 2);
    assert_eq!(value["statistics"]["copies"], 3);
    let empty = super::view(
        &data.physical_items,
        &super::Filter {
            barcode: "unknown".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(empty["total"], 0);
    assert_eq!(
        empty["statistics"], value["statistics"],
        "filtering a page does not change whole-inventory accounting"
    );
}
#[test]
fn physical_collection_search_matches_symbolic_names_and_preserves_normalized_text_search() {
    use super::{Filter, view};
    use aede_core::physical::Item;

    let mut data = aede_core::user::UserData::default();
    for (number, artist, title) in [(1, "!!!", "Louden Up Now"), (2, "Björk", "Homogenic")] {
        aede_core::physical::put(
            &mut data,
            "example",
            &format!("{number:064x}"),
            0,
            Item {
                artist: artist.into(),
                title: title.into(),
                format: "cd".into(),
                status: "owned".into(),
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }
    for (query, expected) in [
        (" !!! ", Some("!!!")),
        ("bjork", Some("Björk")),
        ("???", None),
    ] {
        let page = view(
            &data.physical_items,
            &Filter {
                q: query.into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page["total"], usize::from(expected.is_some()), "{query}");
        if let Some(artist) = expected {
            assert_eq!(page["items"][0]["item"]["artist"], artist);
        }
        assert_eq!(page["statistics"]["copies"], 2);
    }
}

#[test]
fn physical_copies_are_private_revision_checked_and_kept_without_a_digital_release() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (addr, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(addr, "alice");
    let bob = login(addr, "bob");
    let auditor = login(addr, "auditor");
    let endpoint = "/api/me/v1/physical-items";
    let id = "1".repeat(64);
    let save=json!({"action":"save","id":id,"expected":0,"item":{"artist":"Example Artist","title":"Physical copy","format":"cassette","status":"owned","barcode":"036000291452"}}).to_string();
    assert_eq!(http(addr, "GET", endpoint, None, "").0, 401);
    assert_eq!(http(addr, "POST", endpoint, Some(&auditor), &save).0, 403);
    let (status, value, _) = http(addr, "POST", endpoint, Some(&alice), &save);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["item"]["revision"], 1);
    assert_eq!(http(addr, "GET", endpoint, Some(&bob), "").1["total"], 0);
    assert_eq!(
        http(addr, "GET", endpoint, Some(&alice), "").1["items"][0]["item"]["title"],
        "Physical copy"
    );
    assert_eq!(http(addr, "POST", endpoint, Some(&alice), &save).0, 409);
    assert_eq!(
        http(
            addr,
            "GET",
            &format!("{endpoint}?owner=bob"),
            Some(&alice),
            ""
        )
        .0,
        400
    );
    let loan=json!({"action":"lend","id":id,"expected":1,"loan":{"borrower":"Morgan","contact":"","started":"2026-11-26","due":"2026-12-10","returned":null,"notes":""}}).to_string();
    assert_eq!(http(addr, "POST", endpoint, Some(&alice), &loan).0, 200);
    assert_eq!(
        http(
            addr,
            "POST",
            endpoint,
            Some(&alice),
            &json!({"action":"delete","id":id,"expected":2}).to_string()
        )
        .0,
        400
    );
    assert_eq!(
        http(
            addr,
            "POST",
            endpoint,
            Some(&alice),
            &json!({"action":"return","id":id,"expected":2,"date":"2026-12-01"}).to_string()
        )
        .0,
        200
    );
    let held = aede_core::user::load(&aede_core::user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    assert_eq!(held.physical_items.len(), 1);
    assert!(held.physical_items[0].loans[0].returned.is_some());
    assert_eq!(
        http(
            addr,
            "GET",
            &format!("/api/me/v1/physical-photo?item={id}&id={id}"),
            Some(&bob),
            ""
        )
        .0,
        404
    );
    let account = fixture.accounts().find("alice").unwrap().id.clone();
    let mut rules = aede_core::parental::ParentalStore::default();
    rules
        .set_policy(
            &account,
            serde_json::from_value(crate::parental_test_support::policy(vec![])).unwrap(),
            0,
        )
        .unwrap();
    rules
        .save(&aede_core::parental::path(&fixture.0.data_dir))
        .unwrap();
    let (status, value, _) = http(addr, "GET", endpoint, Some(&alice), "");
    assert_eq!(status, 403, "{value}");
    assert_eq!(value["error"]["code"], "physical_unavailable");
    server.abort();
}
#[test]
fn private_photos_are_decoded_copied_reordered_and_removed_with_revision_guards() {
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (addr, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(addr, "alice");
    let bob = login(addr, "bob");
    let endpoint = "/api/me/v1/physical-items";
    let id = "2".repeat(64);
    let save=json!({"action":"save","id":id,"expected":0,"item":{"title":"Photographed copy","format":"cd","status":"owned"}}).to_string();
    assert_eq!(http(addr, "POST", endpoint, Some(&alice), &save).0, 200);
    let bytes = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    let first = "3".repeat(64);
    let second = "4".repeat(64);
    for (revision, photo) in [(1, &first), (2, &second)] {
        let body=json!({"action":"photo","id":id,"expected":revision,"photo":{"id":photo,"kind":"cover","caption":"My original","extension":"png"},"hex":aede_core::physical::assets::encode(bytes)}).to_string();
        let (status, value, _) = http(addr, "POST", endpoint, Some(&alice), &body);
        assert_eq!(status, 200, "{value}");
    }
    let query = format!("/api/me/v1/physical-photo?item={id}&id={first}&size=100");
    let (status, value, _) = http(addr, "GET", &query, Some(&alice), "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["extension"], "png");
    assert!(value["hex"].as_str().unwrap().starts_with("89504e47"));
    assert_eq!(http(addr, "GET", &query, Some(&bob), "").0, 404);
    let main = json!({"action":"primary_photo","id":id,"expected":3,"photo":second}).to_string();
    let (status, value, _) = http(addr, "POST", endpoint, Some(&alice), &main);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["item"]["photos"][0]["id"], second);
    let remove = json!({"action":"remove_photo","id":id,"expected":4,"photo":first}).to_string();
    assert_eq!(http(addr, "POST", endpoint, Some(&alice), &remove).0, 200);
    assert_eq!(http(addr, "GET", &query, Some(&alice), "").0, 404);
    let bad=json!({"action":"photo","id":id,"expected":5,"photo":{"id":first,"kind":"cover","caption":"Corrupt","extension":"png"},"hex":"0000"}).to_string();
    assert_eq!(http(addr, "POST", endpoint, Some(&alice), &bad).0, 400);
    let held = http(
        addr,
        "GET",
        &format!("{endpoint}?id={id}"),
        Some(&alice),
        "",
    )
    .1;
    assert_eq!(held["item"]["revision"], 5);
    assert_eq!(held["item"]["photos"].as_array().unwrap().len(), 1);
    assert_eq!(
        http(
            addr,
            "GET",
            &format!("{endpoint}?format=invalid"),
            Some(&alice),
            ""
        )
        .0,
        400
    );
    assert_eq!(
        http(
            addr,
            "GET",
            &format!("{endpoint}?id={id}&q=ignored"),
            Some(&alice),
            ""
        )
        .0,
        400
    );
    server.abort();
}

#[cfg(feature = "fetch")]
#[test]
#[ignore = "explicit MusicBrainz and Cover Art Archive network acceptance"]
fn physical_cover_provider_round_trip() {
    let mbid = std::env::var("AEDE_PHYSICAL_COVER_PROBE").expect("supply a public edition MBID");
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let (addr, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(addr, "alice");
    let id = "1".repeat(64);
    let items = "/api/me/v1/physical-items";
    let save = json!({"action":"save","id":id,"expected":0,"item":{
        "title":"Example CD","format":"cd","status":"owned","musicbrainz":mbid
    }});
    let (status, _, _) = http(addr, "POST", items, Some(&alice), &save.to_string());
    assert_eq!(status, 200);
    let (status, cover, _) = http(
        addr,
        "POST",
        "/api/me/v1/physical-cover",
        Some(&alice),
        &json!({"id":id,"expected":1}).to_string(),
    );
    assert_eq!(status, 200, "{cover}");
    let photo = &cover["item"]["photos"][0];
    assert_eq!(cover["item"]["revision"], 2);
    let persisted = http(addr, "GET", &format!("{items}?id={id}"), Some(&alice), "").1;
    assert_eq!(persisted, cover);
    let held = aede_core::user::load(&aede_core::user::user_path(&fixture.0.data_dir))
        .unwrap()
        .unwrap();
    let row = &held.physical_items[0];
    let bytes =
        aede_core::physical::assets::read(&fixture.0.data_dir, &row.owner, &row.id, &row.photos[0])
            .unwrap();
    assert!(aede_core::coverart::render_image(&bytes, Some(128)).is_ok());
    println!(
        "stored {} bytes with source {}",
        bytes.len(),
        photo["source"]
    );
    server.abort();
}
