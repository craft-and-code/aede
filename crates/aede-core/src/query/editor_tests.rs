use super::*;

#[test]
fn a_quoted_leading_equal_sign_round_trips_as_contains_text() {
    let document = json!({
        "version": 1,
        "root": {"kind": "term", "field": "title", "operator": "contains", "value": "=Live"},
    });
    let compiled = compile(&document).unwrap();
    assert_eq!(compiled["document"], document);
    assert_eq!(compiled["expression"], r#"title:"=Live""#);

    let contains = Query::Term(Term {
        field: Field::Title,
        test: Test::Contains("=Live".into()),
    });
    let exact = Query::Term(Term {
        field: Field::Title,
        test: Test::Is("=Live".into()),
    });
    assert_eq!(parse("title:'=Live'").unwrap(), contains);
    assert_eq!(
        parse(r#"-title:"=Live""#).unwrap(),
        Query::Not(Box::new(contains))
    );
    assert_eq!(parse(r#"title:="=Live""#).unwrap(), exact);
    assert_eq!(
        parse("title:=Live").unwrap(),
        Query::Term(Term {
            field: Field::Title,
            test: Test::Is("Live".into())
        })
    );
}

#[test]
fn all_conditions_round_trip_inside_boolean_groups_and_browse_criteria() {
    let all = json!({"kind":"all"});
    let term = json!({"kind":"term","field":"title","operator":"contains","value":"Alpha"});
    let cases = [
        (all.clone(), vec![0, 1]),
        (json!({"kind":"and","children":[all,term]}), vec![0]),
        (json!({"kind":"or","children":[term,all]}), vec![0, 1]),
        (json!({"kind":"not","child":all}), vec![]),
        (
            json!({"kind":"not","child":{"kind":"not","child":all}}),
            vec![0, 1],
        ),
        (
            json!({"kind":"and","children":[term,{"kind":"not","child":all}]}),
            vec![],
        ),
    ];
    let built = crate::model::build(
        ["Alpha", "Beta"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                crate::model::tests::track(
                    &format!("/music/{index}.flac"),
                    &[
                        ("title", title),
                        ("artist", "Ensemble"),
                        ("album", "Selection"),
                    ],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        100,
        &[],
    );
    let original = crate::store::to_json(&built);
    let json_catalog = crate::store::from_json(&original).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("all_rule_conditions");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let data = crate::user::UserData::default();
    let mut failures = Vec::new();
    for (phase, catalog) in [
        ("built", &built),
        ("JSON", &json_catalog),
        ("SQLite", &sqlite),
    ] {
        let context = Context::new(catalog, &data, crate::user::LOCAL_USER);
        for (root, expected) in &cases {
            for browse in [false, true] {
                let root = if browse {
                    json!({"kind":"browse","filters":{"view":"tracks","mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":""},"criteria":root})
                } else {
                    root.clone()
                };
                let document = json!({"version":1,"root":root});
                match compile(&document) {
                    Ok(compiled) => {
                        assert_eq!(compiled["document"], document);
                        let query = parse(compiled["expression"].as_str().unwrap()).unwrap();
                        assert_eq!(run(&query, &context), *expected, "{phase}, browse={browse}");
                    }
                    Err(error) => failures.push(format!("{phase}, browse={browse}: all condition failed to compile: {error}; {document}")),
                }
            }
        }
        for (expression, expected) in [
            (r#"("")"#, vec![0, 1]),
            ("('')", vec![0, 1]),
            (r#"NOT ("")"#, vec![]),
            (r#"-"""#, vec![]),
            (r#"--"""#, vec![0, 1]),
            (r#"title:Alpha """#, vec![0]),
            (r#"title:Alpha OR """#, vec![0, 1]),
            (r#"title:"Al""pha""#, vec![0]),
        ] {
            match parse(expression) {
                Ok(query) => assert_eq!(run(&query, &context), expected, "{phase} {expression}"),
                Err(error) => failures.push(format!(
                    "{phase}: all predicate rejected {expression}: {error}"
                )),
            }
        }
        for invalid in [
            "()",
            "( )",
            "NOT",
            "title:Alpha AND",
            "title:Alpha OR",
            "title:\"\"",
            "rating:\"\"",
            "*:\"\"",
            "\"unterminated",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
        assert_eq!(crate::store::to_json(catalog), original);
    }
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn visual_documents_round_trip_every_condition_without_losing_scope_or_grouping() {
    for rule in [
        "genre:Jazz AND (album.rating:>=4 OR artist.loved:false)",
        "NOT (title:=\"A 'quoted' title\" OR note)",
        "duration:1000..90000 size:>=1048576 bitdepth:24",
        "composer:Bach performer:Gould instrument:piano",
        "album:13 OR work.mbid:=11111111-2222-4333-8444-555555555555",
        "ref:=\"track:/album/one.flac\"",
        "\"a bare phrase\"",
        "title:\"a\"'\"'\"b\"",
        "-lossless",
        "\"\"",
        "tag album.tag artist.tag note album.note artist.note loved track.loved:false album.loved:true",
        "track.album_hidden:true OR track.album_hidden:false",
        "samplerate:>=44100 bitrate:320 channels:2 duration:=0.001",
        "duration:3:45.123456789",
        "duration:=0.1234567890123456",
        "duration:1.001",
        "duration:1:00.001",
        "duration:0.00003",
        "duration:5e-324",
        "duration:=1.0000000000000001",
        "duration:1.001e0..1.0015e0",
        "duration:1e-9999 OR duration:0e9999",
        "(container:=flac OR container:=wav) rating:..5",
    ] {
        let inspected = inspect(rule).unwrap();
        let compiled = compile(&inspected["document"]).unwrap();
        assert_eq!(
            parse(rule).unwrap(),
            parse(compiled["expression"].as_str().unwrap()).unwrap(),
            "{rule}"
        );
    }
    for (expression, seconds) in [
        ("duration:1.001", "1.001"),
        ("duration:1:00.001", "60.001"),
        ("duration:0.00003", "0.00003"),
    ] {
        let inspected = inspect(expression).unwrap();
        assert_eq!(inspected["document"]["root"]["value"], seconds);
    }
}
#[test]
fn visual_size_bounds_keep_the_decimal_value_through_a_round_trip() {
    for (rule, key, expected) in [
        ("size:9007199254740993", "value", "9007199254740993"),
        (
            "size:..18446744073709551615.5",
            "high",
            "18446744073709551615.5",
        ),
    ] {
        let inspected = inspect(rule).unwrap();
        assert_eq!(inspected["document"]["root"][key], expected);
        let compiled = compile(&inspected["document"]).unwrap();
        assert_eq!(
            parse(rule).unwrap(),
            parse(compiled["expression"].as_str().unwrap()).unwrap()
        );
    }
}

#[test]
fn browse_documents_retain_every_original_filter_and_manual_membership_is_refused() {
    let rule = r#"browse-v1:{"view":"albums","mode":"both","years":[1990,2020],"alphabet":[1,20],"includeUnknownYear":false,"query":"live","countries":[null,"FR"],"genres":["Jazz"]}"#;
    let inspected = inspect(rule).unwrap();
    let compiled = compile(&inspected["document"]).unwrap();
    assert_eq!(
        parse(rule).unwrap(),
        parse(compiled["expression"].as_str().unwrap()).unwrap()
    );
    assert!(
        inspect(
            &crate::collections::ManualCollection::default()
                .encode()
                .unwrap()
        )
        .is_err()
    );
}

#[test]
fn new_conditions_keep_the_original_browse_filters_through_editing_and_removal() {
    let rule = r#"browse-v1:{"view":"albums","mode":"years","years":[1990,2020],"alphabet":[1,20],"includeUnknownYear":false,"query":"live"}"#;
    let mut document = inspect(rule).unwrap()["document"].clone();
    let original_filters = document["root"]["filters"].clone();
    let criteria = json!({"kind":"or","children":[
        {"kind":"term","field":"genre","operator":"contains","value":"Jazz"},
        {"kind":"not","child":{"kind":"term","field":"label","operator":"contains","value":"Example"}}
    ]});
    document["root"]["criteria"] = criteria.clone();
    let compiled = compile(&document).unwrap();
    assert_eq!(compiled["document"]["root"]["filters"], original_filters);
    assert_eq!(compiled["document"]["root"]["criteria"], criteria);
    assert!(
        compiled["expression"]
            .as_str()
            .unwrap()
            .contains("criteria")
    );

    document["root"]["criteria"] = Value::Null;
    let reverted = compile(&document).unwrap();
    assert_eq!(
        parse(reverted["expression"].as_str().unwrap()).unwrap(),
        parse(rule).unwrap()
    );
}
#[test]
fn invalid_or_ambiguous_visual_documents_are_not_silently_simplified() {
    for node in [
        serde_json::json!({"kind":"term","field":"bogus","operator":"contains","value":"x"}),
        serde_json::json!({"kind":"term","field":"title","operator":"is","value":""}),
        serde_json::json!({"kind":"term","field":"title","operator":"mbid","value":"123"}),
        serde_json::json!({"kind":"and","children":[]}),
        serde_json::json!({"kind":"term","field":"title","operator":"contains","value":"x","unknown":true}),
    ] {
        assert!(
            compile(&serde_json::json!({"version":1,"root":node})).is_err(),
            "{node}"
        );
    }
}

#[test]
fn free_text_conditions_keep_literal_colons_keywords_and_prefixes() {
    for text in ["AC:DC", "OR", "rating", "-live", "=live", "(live)"] {
        let condition = json!({"kind":"term","field":"*","operator":"contains","value":text});
        let compiled = compile(&json!({"version":1,"root":condition})).unwrap();
        assert_eq!(compiled["document"]["root"], condition);
        assert_eq!(
            parse(compiled["expression"].as_str().unwrap()).unwrap(),
            Query::Term(Term {
                field: Field::Anything,
                test: Test::Contains(text.into()),
            })
        );
    }
}

#[test]
fn graphical_documents_refuse_excessive_depth_size_and_hidden_json_payloads() {
    let mut root =
        serde_json::json!({"kind":"term","field":"title","operator":"contains","value":"track"});
    for _ in 0..33 {
        root = serde_json::json!({"kind":"not","child":root});
    }
    assert!(compile(&serde_json::json!({"version":1,"root":root})).is_err());
    assert!(compile(&serde_json::json!({"version":1,"root":{"kind":"term","field":"title","operator":"contains","value":"x".repeat(65536)}})).is_err());
    let mut hidden = serde_json::json!(null);
    for _ in 0..100 {
        hidden = serde_json::json!([hidden]);
    }
    assert!(
        compile(&serde_json::json!({"version":1,"root":{"kind":"all"},"unknown":hidden})).is_err()
    );
}

#[test]
fn quoted_rule_edits_preserve_valid_titles_within_the_original_rule_budget() {
    for text in ["\"".repeat(2000), "'".repeat(2000)] {
        let delimiter = if text.starts_with('"') { '\'' } else { '"' };
        let rule = format!("title:{delimiter}{text}{delimiter}");
        let projected = inspect(&rule).unwrap();
        let compiled = compile(&projected["document"]).unwrap();
        assert_eq!(
            parse(&rule).unwrap(),
            parse(compiled["expression"].as_str().unwrap()).unwrap()
        );
    }
}

#[test]
fn a_single_track_rating_equal_to_one_compiles_and_round_trips() {
    let document =
        json!({"version":1,"root":{"kind":"term","field":"rating","operator":"eq","value":"1"}});
    let compiled = compile(&document).unwrap();
    assert_eq!(compiled["expression"], "rating:=1");
    assert_eq!(compiled["document"], document);
}
