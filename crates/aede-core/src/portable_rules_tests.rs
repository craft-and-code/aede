use super::*;

#[test]
fn a_completed_empty_answer_is_not_an_unfilled_template_row() {
    let prior = sources::SourceRecord {
        key: "example artist".into(),
        source: sources::MUSICBRAINZ.into(),
        source_id: None,
        fetched_at: 4,
        confidence: sources::Confidence::Identified,
        facts: sources::Facts::Artist(sources::ArtistFacts {
            discography_fetched_at: Some(4),
            ..Default::default()
        }),
    };
    let completed = sources::SourceRecord {
        fetched_at: 5,
        facts: sources::Facts::Artist(sources::ArtistFacts {
            discography_fetched_at: Some(5),
            ..Default::default()
        }),
        ..prior.clone()
    };
    let mut held = Sources::default();
    held.set(prior);
    let incoming = Sources {
        records: vec![completed.clone()],
        ..Default::default()
    };
    assert_eq!(merge_sources(&mut held, incoming), (0, 1, 0));
    assert_eq!(held.records, [completed]);
}

#[test]
fn a_rules_bundle_refuses_malformed_source_decision_dates() {
    for (table, field, fields) in [
        (
            "reviews",
            "reviewed_at",
            r#""entity":"artist:example","source":"manual","decision":"accepted""#,
        ),
        (
            "credit_exclusions",
            "excluded_at",
            r#""source":"artist:example","target":"track:/music/example.flac","relation":"credit:performer","provenance":"manual""#,
        ),
    ] {
        let bundle = |date: Option<&str>| {
            let mut root = to_json(&UserData::default(), &Sources::default());
            let row = format!(
                "{{{fields}{}}}",
                date.map(|value| format!(",\"{field}\":{value}"))
                    .unwrap_or_default()
            );
            let mut evidence = root.get("sources").unwrap().clone();
            evidence.set(table, Json::Arr(vec![crate::json::parse(&row).unwrap()]));
            root.set("sources", evidence);
            root
        };
        for invalid in ["false", "-1", "1.5", "\"12\"", "{}"] {
            let error = parse(&bundle(Some(invalid))).unwrap_err();
            assert!(error.contains("date"), "{table}: {error}");
        }
        for (value, expected) in [
            (None, 0),
            (Some("null"), 0),
            (Some("0"), 0),
            (Some("12"), 12),
        ] {
            let (_, evidence) = parse(&bundle(value)).unwrap();
            let actual = if table == "reviews" {
                evidence.reviews[0].reviewed_at
            } else {
                evidence.credit_exclusions[0].excluded_at
            };
            assert_eq!(actual, expected, "{table}");
        }
    }
}

#[test]
fn rules_publication_stages_both_stores_before_replacing_either() {
    let directory = crate::store_lock::test_support::Directory::new("rules-store-preflight");
    let data = directory.path();
    let user_path = user::user_path(data);
    let sources_path = sources::sources_path(data);
    user::save(&UserData::default(), &user_path).unwrap();
    let previous = std::fs::read(&user_path).unwrap();
    let mut personal = UserData::default();
    personal.set_aside.push(user::SetAside {
        owner: user::LOCAL_USER.into(),
        release_group: "example-release".into(),
        title: "A saved release".into(),
        created_at: 20,
    });
    let evidence = Sources::default();

    std::fs::create_dir(&sources_path).unwrap();
    assert!(save(data, &personal, &evidence).is_err());
    assert_eq!(std::fs::read(&user_path).unwrap(), previous);
    assert!(sources_path.is_dir());
    assert_eq!(std::fs::read_dir(data).unwrap().count(), 2);

    std::fs::remove_dir(&sources_path).unwrap();
    save(data, &personal, &evidence).unwrap();
    let restored = user::load(&user_path).unwrap().unwrap();
    assert_eq!(restored.set_aside[0].release_group, "example-release");
    assert!(sources::load_all(&sources_path).unwrap().is_some());
}
