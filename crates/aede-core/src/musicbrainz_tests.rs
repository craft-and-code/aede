//! Tests for [`super`], split out of `musicbrainz.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;

#[test]
fn m1_audit_unreadable_search_scores_cannot_win_or_hide_a_valid_candidate() {
    fn select(response: &Json, kind: &str) -> Result<(String, Confidence), NoMatch> {
        match kind {
            "artists" => best_match(&artists(response), "Example")
                .map(|(candidate, confidence)| (candidate.mbid, confidence)),
            "release-groups" => best_match(&release_groups(response), "Example")
                .map(|(candidate, confidence)| (candidate.mbid, confidence)),
            "labels" => best_match(&labels(response), "Example")
                .map(|(candidate, confidence)| (candidate.mbid, confidence)),
            _ => unreachable!(),
        }
    }
    let invalid_id = "11111111-1111-4111-8111-111111111111";
    let valid_id = "22222222-2222-4222-8222-222222222222";
    for (kind, name_field) in [
        ("artists", "name"),
        ("release-groups", "title"),
        ("labels", "name"),
    ] {
        for score in [
            "101",
            "4294967295",
            "4294967296",
            "-1",
            "90.5",
            r#""100""#,
            "false",
            "[]",
            "{}",
        ] {
            let invalid = parse(&format!(
                r#"{{"id":"{invalid_id}","{name_field}":"Example","score":{score}}}"#
            ));
            for (valid_name, valid_score, confidence) in [
                ("Example", 90, Confidence::matched(90)),
                ("Example", 100, Confidence::matched(95)),
                ("Example Ensemble", 90, Confidence::matched(65)),
            ] {
                let valid = parse(&format!(
                    r#"{{"id":"{valid_id}","{name_field}":"{valid_name}","score":{valid_score}}}"#
                ));
                for rows in [
                    vec![invalid.clone(), valid.clone()],
                    vec![valid.clone(), invalid.clone()],
                ] {
                    let mut response = Json::obj();
                    response.set(kind, Json::Arr(rows));
                    assert_eq!(
                        select(&response, kind),
                        Ok((valid_id.into(), confidence)),
                        "{kind}, invalid score={score}, valid={valid_name}/{valid_score}"
                    );
                }
            }
            let mut response = Json::obj();
            response.set(kind, Json::Arr(vec![invalid.clone()]));
            assert!(select(&response, kind).is_err(), "{kind}: {score}");
            let looked_up = match kind {
                "artists" => artist(&invalid).map(|candidate| candidate.mbid),
                "release-groups" => release_group(&invalid).map(|candidate| candidate.mbid),
                "labels" => label(&invalid).map(|candidate| candidate.mbid),
                _ => unreachable!(),
            };
            assert_eq!(
                looked_up.as_deref(),
                Some(invalid_id),
                "an exact lookup does not depend on a search score"
            );
        }
        for score in [0, 69, 70, 100] {
            let row = parse(&format!(
                r#"{{"id":"{valid_id}","{name_field}":"Example","score":{score}}}"#
            ));
            let mut response = Json::obj();
            response.set(kind, Json::Arr(vec![row]));
            assert_eq!(
                select(&response, kind),
                if score < 70 {
                    Err(NoMatch::TooWeak {
                        best: "Example".into(),
                        score,
                    })
                } else {
                    Ok((valid_id.into(), Confidence::matched(score.min(95))))
                },
                "{kind}: valid score {score} retains the existing floor"
            );
        }
        for legacy in ["", ",\"score\":null"] {
            let mut response = Json::obj();
            response.set(
                kind,
                Json::Arr(vec![parse(&format!(
                    r#"{{"id":"{valid_id}","{name_field}":"Example"{legacy}}}"#
                ))]),
            );
            assert_eq!(
                select(&response, kind),
                Err(NoMatch::TooWeak {
                    best: "Example".into(),
                    score: 0,
                }),
                "{kind}: absent/null legacy scores stay unranked"
            );
        }
    }
}

#[test]
fn album_classification_is_checked_in_searches_groups_and_folded_edition_answers() {
    let identity = "11111111-1111-4111-8111-111111111111";
    for (field, invalid) in [
        ("primary-type", "false"),
        ("primary-type", "{}"),
        ("secondary-types", "null"),
        ("secondary-types", "{}"),
        ("secondary-types", r#""Live""#),
        ("secondary-types", "[null]"),
        ("secondary-types", r#"["Live",7]"#),
        ("secondary-types", r#"[" "]"#),
    ] {
        let mut group = parse(&format!(
            r#"{{"id":"{identity}","title":"Example album","score":100,"primary-type":"Album","secondary-types":["Live"]}}"#
        ));
        group.set(field, parse(invalid));
        assert!(release_group(&group).is_none(), "lookup: {field}={invalid}");
        let mut search = Json::obj();
        search.set("release-groups", Json::Arr(vec![group.clone()]));
        assert!(
            release_groups(&search).is_empty(),
            "search: {field}={invalid}"
        );
        let mut edition = parse(&format!(
            r#"{{"id":"{identity}","title":"Example edition"}}"#
        ));
        edition.set("release-group", group);
        assert!(release(&edition).is_none(), "edition: {field}={invalid}");
    }
    for classification in [
        "",
        r#", "primary-type":null,"secondary-types":[]"#,
        r#", "primary-type":"Future type","secondary-types":["Future secondary type"]"#,
    ] {
        let group = parse(&format!(
            r#"{{"id":"{identity}","title":"Example album"{classification}}}"#
        ));
        assert!(release_group(&group).is_some());
        let mut edition = parse(&format!(r#"{{"id":"{identity}"}}"#));
        edition.set("release-group", group);
        assert!(release(&edition).is_some());
    }
}

#[test]
fn edition_timing_rejects_repeated_placements_before_checking_the_recording() {
    let edition = "11111111-1111-4111-8111-111111111111";
    let placement = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let recording = "33333333-3333-4333-8333-333333333333";
    let other = "44444444-4444-4444-8444-444444444444";
    for (duplicate_id, duplicate_position, selected_placement) in [
        (placement.to_uppercase(), 2, Some(placement)),
        (other.to_string(), 1, None),
    ] {
        let response = parse(&format!(
            r#"{{"id":"{edition}","media":[{{"position":1,"tracks":[
                {{"id":"{placement}","position":1,"recording":{{"id":"{recording}"}},"length":125000}},
                {{"id":"{duplicate_id}","position":{duplicate_position},"recording":{{"id":"{other}"}},"length":126000}}
            ]}}]}}"#
        ));
        assert_eq!(
            edition_track_length(
                &response,
                edition,
                selected_placement,
                Some(recording),
                1,
                Some(1)
            ),
            None
        );
    }
}

#[test]
fn merged_lookup_ids_supply_lyrics_lengths_without_widening_track_scope() {
    let original = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let recording = "33333333-3333-4333-8333-333333333333";
    let placement = "44444444-4444-4444-8444-444444444444";
    let other = "55555555-5555-4555-8555-555555555555";
    let response = parse(&format!(r#"{{"id":"{canonical}","length":120000}}"#));
    assert_eq!(recording_length(&response, original), Some(120000));
    let edition = parse(&format!(
        r#"{{"id":"{canonical}","media":[{{"position":1,"tracks":[{{"id":"{placement}","position":1,"recording":{{"id":"{recording}"}},"length":125000}}]}}]}}"#
    ));
    assert_eq!(
        edition_track_length(
            &edition,
            original,
            Some(placement),
            Some(recording),
            1,
            Some(1)
        ),
        Some(125000)
    );
    assert_eq!(
        edition_track_length(&edition, original, Some(other), Some(recording), 1, Some(1)),
        None
    );
    assert_eq!(
        edition_track_length(&edition, original, Some(placement), Some(other), 1, Some(1)),
        None
    );
    for invalid in ["", "not-a-uuid", "https://example.test/recording"] {
        let response = parse(&format!(
            r#"{{"id":"{invalid}","length":120000,"media":[]}}"#
        ));
        assert_eq!(recording_length(&response, original), None);
        assert_eq!(
            edition_track_length(
                &response,
                original,
                Some(placement),
                Some(recording),
                1,
                Some(1)
            ),
            None
        );
    }
}

#[test]
fn a_lyrics_length_prefers_the_exact_edition_placement() {
    let edition_id = "11111111-1111-4111-8111-111111111111";
    let edition = parse(
        r#"{"id":"11111111-1111-4111-8111-111111111111","media":[
      {"position":1,"tracks":[{"id":"first","position":1,"recording":{"id":"rec"},"length":145000}]},
      {"position":2,"tracks":[{"id":"second","position":1,"recording":{"id":"rec"},"length":150000}]}
    ]}"#,
    );
    assert_eq!(
        edition_track_length(&edition, edition_id, Some("second"), Some("rec"), 1, None),
        Some(150000)
    );
    assert_eq!(
        edition_track_length(&edition, edition_id, None, Some("rec"), 1, Some(1)),
        Some(145000)
    );
    assert_eq!(
        edition_track_length(&edition, "wrong", Some("first"), None, 1, None),
        None
    );
    assert_eq!(
        edition_track_length(
            &edition,
            edition_id,
            Some("first"),
            Some("other"),
            1,
            Some(1)
        ),
        None
    );
    assert_eq!(
        edition_track_length(&edition, edition_id, None, Some("rec"), 1, None),
        None
    );
}

#[test]
fn unreadable_artist_and_label_relationships_cannot_become_empty_facts() {
    for malformed in ["null", "false", "1", "\"relations\"", "{}", "[null]", "[1]"] {
        let response = parse(&format!(
            r#"{{"id":"fixture-id","name":"Example","score":100,"relations":{malformed}}}"#
        ));
        assert!(artist(&response).is_none(), "artist: {malformed}");
        assert!(label(&response).is_none(), "label: {malformed}");
        let mut search = Json::obj();
        search.set("artists", Json::Arr(vec![response]));
        assert!(artists(&search).is_empty(), "artist search: {malformed}");
    }
    for suffix in [
        "",
        r#", "relations":[]"#,
        r#", "relations":[{"target-type":"unknown","type":"future relationship"}]"#,
    ] {
        let response = parse(&format!(
            r#"{{"id":"fixture-id","name":"Example","score":100{suffix}}}"#
        ));
        assert!(artist(&response).is_some());
        assert!(label(&response).is_some());
        let mut search = Json::obj();
        search.set("artists", Json::Arr(vec![response]));
        assert_eq!(artists(&search).len(), 1);
    }
}

fn parse(text: &str) -> Json {
    crate::json::parse(text).expect("valid JSON")
}

#[test]
fn unreadable_consumed_credit_targets_do_not_complete_a_lookup() {
    let mut admitted = Vec::new();
    for target in [
        "null",
        "false",
        "1",
        "\"target\"",
        "[]",
        "{}",
        r#"{"id":null}"#,
        r#"{"id":1}"#,
        r#"{"id":"  "}"#,
    ] {
        let artist =
            format!(r#"[{{"target-type":"artist","type":"performer","artist":{target}}}]"#);
        let recording_answer = |relations: &str| {
            parse(&format!(
                r#"{{"id":"recording","title":"A song","relations":{relations}}}"#
            ))
        };
        if recording(&recording_answer(&artist)).is_some() {
            admitted.push(format!("recording artist: {target}"));
        }
        if release(&parse(&format!(
            r#"{{"id":"edition","relations":{artist}}}"#
        )))
        .is_some()
        {
            admitted.push(format!("edition artist: {target}"));
        }
        let work = format!(r#"[{{"target-type":"work","type":"performance","work":{target}}}]"#);
        if recording(&recording_answer(&work)).is_some() {
            admitted.push(format!("recording work: {target}"));
        }
        for (family, relations) in [
            ("work composer", artist),
            (
                "parent work",
                format!(
                    r#"[{{"target-type":"work","type":"parts","direction":"backward","work":{target}}}]"#
                ),
            ),
        ] {
            let works = format!(
                r#"[{{"target-type":"work","type":"performance","work":{{"id":"child","relations":{relations}}}}}]"#
            );
            if recording(&recording_answer(&works)).is_some() {
                admitted.push(format!("{family}: {target}"));
            }
        }
    }
    for role in ["", r#", "type":null"#, r#", "type":1"#, r#", "type":" ""#] {
        let response = parse(&format!(
            r#"{{"id":"recording-or-edition","relations":[{{"target-type":"artist","artist":{{"id":"person"}}{role}}}]}}"#
        ));
        if recording(&response).is_some() || release(&response).is_some() {
            admitted.push(format!("unreadable role: {role}"));
        }
    }
    assert!(
        admitted.is_empty(),
        "unreadable targets completed lookup: {admitted:?}"
    );

    for relations in [
        "[]",
        r#"[{"target-type":"place","place":null}]"#,
        r#"[{"target-type":"artist","type":"future role","artist":{"id":"person"}}]"#,
        r#"[{"target-type":"work","type":"performance","work":{"id":"child"}}]"#,
        r#"[{"target-type":"work","type":"performance","work":{"id":"child","relations":[{"target-type":"work","type":"derivative","direction":"forward","work":null}]}}]"#,
    ] {
        let response = parse(&format!(r#"{{"id":"recording","relations":{relations}}}"#));
        assert!(
            recording(&response).is_some(),
            "compatible relation: {relations}"
        );
    }
}

#[test]
fn an_artist_search_is_read_field_by_field() {
    // The spellings are MusicBrainz's, hyphens included. Getting one wrong
    // does not fail: it produces a record that is quietly empty, which is
    // exactly what a test has to catch.
    let response = parse(
        r#"{
          "created": "2026-09-01T12:00:00.000Z", "count": 2, "offset": 0,
          "artists": [
            { "id": "561d854a-6a28-4aa7-8c99-323e6ce46c2a", "score": 100,
              "name": "Miles Davis", "sort-name": "Davis, Miles",
              "type": "Person", "country": "US",
              "area": { "id": "489", "name": "United States" },
              "life-span": { "begin": "1926-05-26", "end": "1991-09-28",
                             "ended": true } },
            { "id": "aaaaaaa", "score": 61, "name": "Miles Davis Quintet",
              "type": "Group",
              "life-span": { "begin": "1955", "ended": false } }
          ]
        }"#,
    );
    let found = artists(&response);
    assert_eq!(found.len(), 2);

    assert_eq!(found[0].mbid, "561d854a-6a28-4aa7-8c99-323e6ce46c2a");
    assert_eq!(found[0].score, 100);
    assert_eq!(found[0].facts.kind.as_deref(), Some("Person"));
    assert_eq!(found[0].facts.area.as_deref(), Some("United States"));
    assert_eq!(found[0].facts.began.as_deref(), Some("1926-05-26"));
    assert_eq!(found[0].facts.ended.as_deref(), Some("1991-09-28"));

    // A group still going has a beginning and no end; `ended: false` must
    // not turn into an end date.
    assert_eq!(found[1].facts.began.as_deref(), Some("1955"));
    assert_eq!(found[1].facts.ended, None);
}

#[test]
fn a_missing_area_falls_back_to_the_country_code() {
    let response =
        parse(r#"{"artists":[{"id":"x","score":90,"name":"Kraftwerk","country":"DE"}]}"#);
    let found = artists(&response);
    assert_eq!(found[0].facts.area.as_deref(), Some("DE"));
}

#[test]
fn an_unusable_country_code_cannot_supply_a_missing_area() {
    let response = parse(
        r#"{"artists":[{"id":"one","score":90,"name":"Example","country":"DEU"},
            {"id":"two","score":90,"name":"Other","country":"DEU","area":{"name":"Berlin"}}]}"#,
    );
    let found = artists(&response);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].facts.country_code.as_deref(), Some("DEU"));
    assert_eq!(crate::places::artist_origin(&found[0].facts), (None, None));
    assert_eq!(
        crate::places::artist_origin(&found[1].facts),
        (Some("Berlin"), None)
    );
}

#[test]
fn an_entry_without_an_identifier_is_skipped() {
    // The identifier is what makes a second fetch an update. A record
    // without one would duplicate itself on every run.
    let response = parse(r#"{"artists":[{"score":100,"name":"Nobody"}]}"#);
    assert!(artists(&response).is_empty());
}

#[test]
fn a_recording_lookup_keeps_only_explicit_work_relationships() {
    let response = parse(
        r#"{
          "id":"recording-id", "title":"All Along the Watchtower",
          "relations":[
            {"id":"performance-rel", "type-id":"performance-type",
             "type":"performance", "target-type":"work", "direction":"forward",
             "attributes":["cover"], "attribute-ids":{"cover":"cover-type"},
             "work":{"id":"work-id", "title":"All Along the Watchtower",
               "relations":[
                 {"id":"composer-rel", "type-id":"composer-type", "type":"composer",
                  "target-type":"artist", "direction":"backward", "ordering-key":1,
                  "target-credit":"Robert Dylan", "begin":"1967", "end":null,
                  "ended":false, "attributes":[],
                  "artist":{"id":"dylan-id", "name":"Bob Dylan"}}
               ]}},
            {"id":"guitar-rel", "type-id":"instrument-type", "type":"instrument",
             "target-type":"artist", "direction":"backward",
             "target-credit":"Jimi Hendrix",
             "attributes":["guitar"],
             "attribute-ids":{"guitar":"guitar-type"},
             "attribute-values":{"guitar":"electric guitar"},
             "attribute-credits":{"guitar":"Fender Stratocaster"},
             "artist":{"id":"hendrix-id", "name":"Jimi Hendrix"}}
          ]
        }"#,
    );
    let found = recording(&response).expect("recording");
    assert_eq!(found.mbid, "recording-id");
    assert_eq!(found.facts.recording.as_deref(), Some("recording-id"));
    assert_eq!(found.facts.works.len(), 1);
    assert_eq!(found.facts.works[0].mbid, "work-id");
    assert_eq!(found.facts.works[0].title, "All Along the Watchtower");
    assert_eq!(
        found.facts.works[0].relation_id.as_deref(),
        Some("performance-rel")
    );
    assert_eq!(
        found.facts.works[0].relation_type_id.as_deref(),
        Some("performance-type")
    );
    assert_eq!(found.facts.works[0].direction.as_deref(), Some("forward"));
    assert_eq!(found.facts.works[0].attributes[0].name, "cover");
    assert_eq!(
        found.facts.works[0].attributes[0].id.as_deref(),
        Some("cover-type")
    );
    assert_eq!(found.facts.works[0].credits.len(), 1);
    let composer = &found.facts.works[0].credits[0];
    assert_eq!(composer.role, "composer");
    assert_eq!(composer.artist_mbid, "dylan-id");
    assert_eq!(composer.credited_as.as_deref(), Some("Robert Dylan"));
    assert_eq!(composer.began.as_deref(), Some("1967"));
    assert_eq!(composer.order, Some(1));

    assert_eq!(found.facts.credits.len(), 1);
    let performer = &found.facts.credits[0];
    assert_eq!(performer.role, "instrument");
    assert_eq!(performer.direction.as_deref(), Some("backward"));
    assert_eq!(performer.relation_id.as_deref(), Some("guitar-rel"));
    assert_eq!(performer.attributes[0].name, "guitar");
    assert_eq!(performer.attributes[0].id.as_deref(), Some("guitar-type"));
    assert_eq!(
        performer.attributes[0].value.as_deref(),
        Some("electric guitar")
    );
    assert_eq!(
        performer.attributes[0].credited_as.as_deref(),
        Some("Fender Stratocaster")
    );
    assert!(found.facts.relationships_complete);
}

#[test]
fn malformed_relationship_lists_are_not_completed_empty_credit_answers() {
    for malformed in ["null", "false", "1", "\"relations\"", "{}", "[null]", "[1]"] {
        let response = parse(&format!(
            r#"{{"id":"edition-or-recording","title":"A title","relations":{malformed}}}"#
        ));
        assert!(recording(&response).is_none(), "recording: {malformed}");
        assert!(release(&response).is_none(), "edition: {malformed}");

        let nested = parse(&format!(
            r#"{{"id":"recording","title":"A title","relations":[{{"target-type":"work","type":"performance","work":{{"id":"work","title":"A work","relations":{malformed}}}}}]}}"#
        ));
        assert!(recording(&nested).is_none(), "linked work: {malformed}");
    }

    for response in [
        r#"{"id":"resolved-id","title":"A title"}"#,
        r#"{"id":"resolved-id","title":"A title","relations":[]}"#,
        r#"{"id":"resolved-id","title":"A title","relations":[{"target-type":"url","url":{"resource":"https://example.invalid/"}}]}"#,
    ] {
        let response = parse(response);
        let found = recording(&response).expect("a compatible completed recording answer");
        assert_eq!(found.mbid, "resolved-id");
        assert!(found.facts.relationships_complete);
        assert!(found.facts.credits.is_empty());
        let found = release(&response).expect("a compatible completed edition answer");
        assert_eq!(found.facts.edition_mbid.as_deref(), Some("resolved-id"));
        assert!(found.facts.relationships_complete);
        assert!(found.facts.credits.is_empty());
    }

    for suffix in ["", ",\"relations\":[]"] {
        let response = parse(&format!(
            r#"{{"id":"recording","title":"A title","relations":[{{"target-type":"work","type":"performance","work":{{"id":"work","title":"A work"{suffix}}}}}]}}"#
        ));
        let found = recording(&response).expect("a work without artist relationships");
        assert_eq!(found.facts.works.len(), 1);
        assert_eq!(found.facts.works[0].mbid, "work");
        assert!(found.facts.works[0].credits.is_empty());
    }
}

#[test]
fn recording_retains_only_explicit_parent_work_relations() {
    let response = parse(
        r#"{
          "id":"recording-id","title":"Allegro",
          "relations":[{"target-type":"work","id":"performed","type":"performance",
            "work":{"id":"movement-id","title":"Symphony: I. Allegro",
              "relations":[
                {"target-type":"work","type":"parts",
                 "type-id":"ca8d3642-ce5f-49f8-91f2-125d72524e6a",
                 "direction":"backward","id":"part-rel","ordering-key":1,
                 "attributes":["movement"],
                 "work":{"id":"symphony-id","title":"Symphony"}},
                {"target-type":"work","type":"parts",
                 "type-id":"ca8d3642-ce5f-49f8-91f2-125d72524e6a",
                 "direction":"forward","id":"child-rel",
                 "work":{"id":"smaller-part","title":"A child"}},
                {"target-type":"work","type":"based on","direction":"backward",
                 "work":{"id":"other-id","title":"Not a parent"}}
              ]}}
          ]
        }"#,
    );
    let work = &recording(&response).unwrap().facts.works[0];
    assert_eq!(work.parents.len(), 1);
    assert_eq!(work.parents[0].mbid, "symphony-id");
    assert_eq!(work.parents[0].title, "Symphony");
    assert_eq!(work.parents[0].relation_id.as_deref(), Some("part-rel"));
    assert_eq!(work.parents[0].order, Some(1));
    assert_eq!(work.parents[0].attributes[0].name, "movement");
}

#[test]
fn a_release_group_carries_its_types_and_not_a_label() {
    let response = parse(
        r#"{
          "release-groups": [
            { "id": "c9fdb94c", "score": 100, "title": "The Lost Tape",
              "first-release-date": "2012-05-22", "primary-type": "Album",
              "secondary-types": ["Mixtape/Street", "Live"] }
          ]
        }"#,
    );
    let found = release_groups(&response);
    assert_eq!(found[0].facts.primary_type.as_deref(), Some("Album"));
    assert_eq!(
        found[0].facts.secondary_types,
        vec!["Mixtape/Street", "Live"]
    );
    assert_eq!(found[0].facts.first_released.as_deref(), Some("2012-05-22"));
    // A group has no label: filling it from an edition would attribute one
    // pressing's label to the album itself.
    assert_eq!(found[0].facts.label, None);
}

#[test]
fn a_label_comes_from_a_release_and_not_from_the_group() {
    let response = parse(
        r#"{"id":"59211ea4","title":"x","date":"2003-12-04",
            "label-info":[{"label":{"name":"Phonometrography"}}]}"#,
    );
    let found = label_of_release(&response).expect("a label");
    assert_eq!(found.name, "Phonometrography");
    assert_eq!(found.mbid, None, "this answer named no identifier");
    assert!(label_of_release(&parse(r#"{"id":"x"}"#)).is_none());
}

#[test]
fn a_label_brings_its_musicbrainz_identifier_when_the_answer_carries_one() {
    let response = parse(
        r#"{"id":"59211ea4","title":"x","date":"2003-12-04",
            "label-info":[{"label":{"id":"c029628b","name":"Columbia"}}]}"#,
    );
    let found = label_of_release(&response).expect("a label");
    assert_eq!(found.name, "Columbia");
    assert_eq!(found.mbid.as_deref(), Some("c029628b"));
}

#[test]
fn the_name_and_the_identifier_never_come_from_two_different_labels() {
    // The first `label-info` entry names no label at all; the second does,
    // with an identifier. The name and the identifier read back must both
    // belong to that second entry — never the first entry's (absent) name
    // paired with the second entry's identifier, or vice versa.
    let response = parse(
        r#"{"id":"59211ea4","title":"x",
            "label-info":[
              {"catalog-number":"CAT-1"},
              {"label":{"id":"c029628b","name":"Columbia"}}
            ]}"#,
    );
    let found = label_of_release(&response).expect("a label");
    assert_eq!(found.name, "Columbia");
    assert_eq!(found.mbid.as_deref(), Some("c029628b"));
}

#[test]
fn a_release_lookup_brings_the_edition_and_the_album_in_one_answer() {
    // The shape `inc=labels+release-groups` returns: the edition at the top,
    // the album folded in. Two facts on opposite sides of that line — the
    // label is the pressing's, the type and the first date are the album's —
    // and this is what makes them one request instead of two.
    let response = parse(
        r#"{
          "id": "59211ea4", "title": "Kind of Blue", "date": "1997-01-01",
          "label-info": [ { "label": { "name": "Columbia" } } ],
          "release-group": {
            "id": "c9fdb94c", "title": "Kind of Blue",
            "primary-type": "Album", "secondary-types": [],
            "first-release-date": "1959-08-17"
          }
        }"#,
    );
    let found = release(&response).expect("a release");
    assert_eq!(
        found.mbid, "c9fdb94c",
        "keyed on the album, not the pressing: two editions of one album are \
         one answer, and the edition id would file a second copy the day a CD \
         rip is replaced by a vinyl one"
    );
    assert_eq!(found.facts.label.as_deref(), Some("Columbia"));
    assert_eq!(found.facts.primary_type.as_deref(), Some("Album"));
    assert_eq!(
        found.facts.first_released.as_deref(),
        Some("1959-08-17"),
        "the album's date, not the reissue's — which is the fact a DATE tag \
         most often contradicts"
    );
}

#[test]
fn edition_credits_keep_their_own_scope_and_relationship_details() {
    let response = parse(
        r#"{
      "id":"edition-id","title":"An Album",
      "release-group":{"id":"group-id","title":"An Album"},
      "relations":[{"id":"producer-rel","type-id":"producer-type",
        "type":"producer","target-type":"artist","direction":"backward",
        "target-credit":"J. Producer","attributes":["executive"],
        "artist":{"id":"artist-id","name":"Jane Producer"}}]
    }"#,
    );
    let found = release(&response).expect("release");
    assert_eq!(found.facts.edition_mbid.as_deref(), Some("edition-id"));
    assert!(found.facts.relationships_complete);
    assert_eq!(found.facts.credits.len(), 1);
    assert_eq!(
        found.facts.credits[0].relation_id.as_deref(),
        Some("producer-rel")
    );
    assert_eq!(
        found.facts.credits[0].credited_as.as_deref(),
        Some("J. Producer")
    );
    assert_eq!(found.facts.credits[0].attributes[0].name, "executive");
    let group = release_group(&parse(r#"{"id":"group-id","title":"An Album"}"#)).unwrap();
    assert!(group.facts.credits.is_empty());
    assert!(!group.facts.relationships_complete);
}

#[test]
fn a_release_that_answers_without_its_group_is_still_kept() {
    // A lookup that succeeded is an answer. Dropping it because one requested
    // include did not come back would throw away a label for nothing.
    let response = parse(r#"{"id":"59211ea4","title":"Kind of Blue"}"#);
    let found = release(&response).expect("a release");
    assert_eq!(found.mbid, "59211ea4");
    assert_eq!(found.facts.primary_type, None);
    assert!(release(&parse(r#"{"title":"no identifier"}"#)).is_none());
}

#[test]
fn a_group_lookup_is_a_certainty_and_a_search_result_is_not() {
    let lookup = parse(
        r#"{"id":"c9fdb94c","title":"Kind of Blue","primary-type":"Album",
            "first-release-date":"1959-08-17"}"#,
    );
    let found = release_group(&lookup).expect("a group");
    assert_eq!(found.mbid, "c9fdb94c");
    assert_eq!(found.facts.first_released.as_deref(), Some("1959-08-17"));
    // The same fields, read by the same extractor, whichever request they
    // arrived in: one album read in two places is how two of them drift.
    let searched = parse(
        r#"{"release-groups":[{"id":"c9fdb94c","score":97,"title":"Kind of Blue",
            "primary-type":"Album","first-release-date":"1959-08-17"}]}"#,
    );
    assert_eq!(release_groups(&searched)[0].facts, found.facts);
}

#[test]
fn a_discography_page_carries_its_total_so_the_caller_knows_to_ask_again() {
    let response = parse(
        r#"{
          "release-group-count": 142,
          "release-group-offset": 0,
          "release-groups": [
            { "id": "c9fdb94c", "title": "Kind of Blue",
              "first-release-date": "1959-08-17",
              "primary-type": "Album", "secondary-types": [] },
            { "id": "aa11", "title": "Live at the Plugged Nickel",
              "first-release-date": "1976",
              "primary-type": "Album", "secondary-types": ["Live"] },
            { "title": "This row has no identifier" }
          ]
        }"#,
    );
    let (page, total) = discography(&response);
    assert_eq!(total, 142, "there is more than this page");
    assert_eq!(page.len(), 2, "the row with no identifier was dropped");
    assert!(page[0].is_studio_album());
    assert!(
        !page[1].is_studio_album(),
        "a live record is an Album with a secondary type, and a shelf is not \
         incomplete for lacking it"
    );
    assert_eq!(page[0].year(), Some("1959"));
    assert_eq!(
        page[1].year(),
        Some("1976"),
        "a bare year is already a year"
    );
}

#[test]
fn a_page_with_no_total_is_taken_to_be_the_whole_answer() {
    // Paging forever on a field that was never there would be one request a
    // second with no end. Stopping is the safe reading of a missing count.
    let response = parse(r#"{"release-groups":[{"id":"a","title":"One"}]}"#);
    let (page, total) = discography(&response);
    assert_eq!((page.len(), total), (1, 1));
}

#[test]
fn discography_pages_distinguish_a_complete_empty_answer_from_unreadable_data() {
    let empty = parse(r#"{"release-groups":[],"release-group-count":0}"#);
    assert_eq!(discography_page(&empty), Some((vec![], 0)));
    for malformed in [
        r#"{}"#,
        r#"{"release-groups":{},"release-group-count":0}"#,
        r#"{"release-groups":[]}"#,
        r#"{"release-groups":[],"release-group-count":-1}"#,
        r#"{"release-groups":[],"release-group-count":1.5}"#,
        r#"{"release-groups":[{"title":"No identity"}],"release-group-count":1}"#,
        r#"{"release-groups":[{"id":" "}],"release-group-count":1}"#,
        r#"{"release-groups":[{"id":"not-a-release-group-uuid","title":"Unreadable identity"}],"release-group-count":1}"#,
    ] {
        assert_eq!(discography_page(&parse(malformed)), None, "{malformed}");
    }
}

#[test]
fn unreadable_discography_classification_cannot_become_a_completed_studio_album() {
    for (field, invalid) in [
        ("primary-type", "false"),
        ("primary-type", "[]"),
        ("secondary-types", "null"),
        ("secondary-types", "false"),
        ("secondary-types", r#""Live""#),
        ("secondary-types", "{}"),
        ("secondary-types", "[null]"),
        ("secondary-types", r#"[" "]"#),
        ("secondary-types", r#"["Live",1]"#),
    ] {
        let mut row = parse(
            r#"{"id":"11111111-1111-4111-8111-111111111111","title":"A missing album","primary-type":"Album","secondary-types":[]}"#,
        );
        row.set(field, parse(invalid));
        let mut reply = Json::obj();
        reply.set("release-group-count", 1u32.into());
        reply.set("release-groups", Json::Arr(vec![row]));
        assert!(discography_page(&reply).is_none(), "{field}={invalid}");
    }
    for (types, studio) in [
        ("[]", true),
        (r#"["Live"]"#, false),
        (r#"["Future type"]"#, false),
    ] {
        let reply = parse(&format!(
            r#"{{"release-group-count":1,"release-groups":[{{"id":"11111111-1111-4111-8111-111111111111","title":"A missing album","primary-type":"Album","secondary-types":{types}}}]}}"#
        ));
        let (page, total) = discography_page(&reply).unwrap();
        assert_eq!(total, 1);
        assert_eq!(page[0].is_studio_album(), studio);
    }
}

#[test]
fn a_browse_asks_by_identifier_and_never_by_name() {
    let url = discography_url("561d854a", 0);
    assert!(url.contains("/release-group?artist=561d854a"), "{url}");
    assert!(!url.contains("query="), "a browse, not a search: {url}");
    assert!(url.contains("offset=0"), "{url}");
    assert!(
        discography_url("561d854a", 100).contains("offset=100"),
        "the second page asks for the second page"
    );
}

fn candidate(name: &str, score: u8) -> Candidate<ArtistFacts> {
    Candidate {
        mbid: format!("id-{name}"),
        name: name.to_string(),
        score,
        facts: ArtistFacts::default(),
    }
}

#[test]
fn a_name_is_a_name_and_not_an_expression() {
    // Found the hard way: a whole-library run failed on its first request
    // while naming one artist worked, because the search server parses the
    // query and an unescaped `/` or `:` makes it unparseable. The failure
    // arrives as 503, which reads as "you are going too fast".
    assert_eq!(escape_query("AC/DC"), r"AC\/DC");
    assert_eq!(
        escape_query("Godspeed You! Black Emperor"),
        r"Godspeed You\! Black Emperor"
    );
    assert_eq!(escape_query("Sunn O)))"), r"Sunn O\)\)\)");
    assert_eq!(
        escape_query("Emerson, Lake & Palmer"),
        r"Emerson, Lake \& Palmer"
    );
    assert_eq!(escape_query("X-Ray Spex"), r"X\-Ray Spex");
    assert_eq!(
        escape_query("Miles Davis"),
        "Miles Davis",
        "an ordinary name is untouched"
    );
}

#[test]
fn a_lookup_carries_the_genres_the_aliases_and_the_links() {
    // All of it from the same request: `inc=genres+tags+aliases+url-rels`
    // costs no extra call, which is what makes it worth doing at all when
    // the service allows one request per second.
    let response = parse(
        r#"{
          "id": "c98ff0e1", "name": "Marilyn Manson", "type": "Group",
          "disambiguation": "US industrial metal band",
          "area": { "name": "United States" },
          "life-span": { "begin": "1989", "ended": false },
          "genres": [ { "name": "industrial metal", "count": 12 },
                      { "name": "shock rock", "count": 4 } ],
          "tags": [ { "name": "ignored when genres exist", "count": 99 } ],
          "aliases": [ { "name": "Marilyn Manson and the Spooky Kids" } ],
          "relations": [
            { "type": "wikidata",
              "url": { "resource": "https://www.wikidata.org/wiki/Q152388" } },
            { "type": "official homepage",
              "url": { "resource": "https://www.marilynmanson.com/" } },
            { "type": "discogs",
              "url": { "resource": "https://www.discogs.com/artist/12345" } }
          ]
        }"#,
    );
    let found = artist(&response).expect("an artist");
    assert_eq!(found.facts.genres, vec!["industrial metal", "shock rock"]);
    assert_eq!(
        found.facts.aliases,
        vec!["Marilyn Manson and the Spooky Kids"]
    );
    assert_eq!(
        found.facts.wikidata.as_deref(),
        Some("https://www.wikidata.org/wiki/Q152388"),
        "the link the next milestone is built on"
    );
    assert_eq!(
        found.facts.homepage.as_deref(),
        Some("https://www.marilynmanson.com/")
    );
    assert!(found.facts.discogs.is_some());
}

#[test]
fn tags_stand_in_only_where_no_genre_was_voted() {
    // Genres are the curated half of the same list. Merging the two would
    // put "seen live" beside "industrial metal" as though a crowd had
    // meant the same kind of thing by both.
    let tagged = parse(
        r#"{"id":"x","name":"Someone",
            "tags":[{"name":"seen live","count":3},{"name":"folk","count":7}]}"#,
    );
    assert_eq!(
        artist(&tagged).unwrap().facts.genres,
        vec!["folk", "seen live"]
    );

    // And an absent list is not an artist nobody tagged: it is a question
    // that was not asked.
    let bare = parse(r#"{"id":"y","name":"Someone"}"#);
    assert!(artist(&bare).unwrap().facts.genres.is_empty());
}

#[test]
fn a_relationship_of_another_kind_is_not_mistaken_for_a_link() {
    let response = parse(
        r#"{"id":"x","name":"Someone","relations":[
            {"type":"free streaming","url":{"resource":"https://example.org/s"}}]}"#,
    );
    let found = artist(&response).expect("an artist");
    assert_eq!(found.facts.wikidata, None);
    assert_eq!(found.facts.discogs, None);
    assert_eq!(found.facts.homepage, None);
}

#[test]
fn a_band_that_never_split_says_so() {
    // `ended: false` is the answer a reader looking at a band wants most,
    // and dropping it leaves "formed 1989" saying neither that they split
    // nor that they did not.
    let still = parse(
        r#"{"artists":[{"id":"x","score":100,"name":"Marilyn Manson",
            "life-span":{"begin":"1989","ended":false}}]}"#,
    );
    let found = artists(&still);
    assert_eq!(found[0].facts.active, Some(true));
    assert_eq!(found[0].facts.ended, None);

    let gone = parse(
        r#"{"artists":[{"id":"y","score":100,"name":"Miles Davis",
            "life-span":{"begin":"1926","end":"1991-09-28","ended":true}}]}"#,
    );
    assert_eq!(artists(&gone)[0].facts.active, Some(false));

    // No `life-span` at all is a silence, not an answer.
    let silent = parse(r#"{"artists":[{"id":"z","score":100,"name":"Someone"}]}"#);
    assert_eq!(artists(&silent)[0].facts.active, None);
}

#[test]
fn source_selection_recognizes_uuid_case_variants_as_one_search_candidate() {
    let id = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for score in [80, 100] {
        let mut lower = candidate("Example Player", score);
        lower.mbid = id.into();
        let mut upper = lower.clone();
        upper.mbid = id.to_uppercase();
        let mut found = vec![lower, upper];
        for _ in 0..2 {
            let before = found.clone();
            let (selected, confidence) = best_match(&found, "Example Player")
                .expect("a UUID case change is not a second candidate");
            assert!(same_id(&selected.mbid, id));
            assert_eq!(confidence, Confidence::matched(score.min(95)));
            assert_eq!(found, before, "search evidence keeps its supplied spelling");
            found.reverse();
        }
    }
    for (first, second) in [
        (id, "99999999-9999-4999-8999-999999999999"),
        ("legacy-id", "LEGACY-ID"),
    ] {
        let mut first_candidate = candidate("Example Player", 100);
        first_candidate.mbid = first.into();
        let mut second_candidate = first_candidate.clone();
        second_candidate.mbid = second.into();
        assert!(matches!(
            best_match(&[first_candidate, second_candidate], "Example Player"),
            Err(NoMatch::Ambiguous(_))
        ));
    }
}

#[test]
fn punctuation_only_release_titles_keep_their_literal_spelling() {
    let response = parse(
        r#"{"release-groups":[{"id":"other","score":100,"title":"???"},{"id":"wanted","score":81,"title":"!!!"}]}"#,
    );
    let (selected, confidence) = best_match(&release_groups(&response), " !!! ").unwrap();
    assert_eq!(selected.mbid, "wanted");
    assert_eq!(confidence, Confidence::matched(81));
    let (selected, confidence) = best_match(&release_groups(&response), "...").unwrap();
    assert_eq!(selected.mbid, "other");
    assert_eq!(confidence, Confidence::matched(75));
}

#[test]
fn ambiguous_release_search_lists_each_identity_once() {
    let response = parse(
        r#"{"release-groups":[
          {"id":"abcdefab-cdef-4abc-8abc-abcdefabcdef","score":100,"title":"Shared title"},
          {"id":"ABCDEFAB-CDEF-4ABC-8ABC-ABCDEFABCDEF","score":100,"title":"Shared title"},
          {"id":"44444444-4444-4444-8444-444444444444","score":100,"title":"Shared title"}
        ]}"#,
    );
    let mut candidates = release_groups(&response);
    let forward = best_match(&candidates, "Shared title").unwrap_err();
    candidates.reverse();
    assert_eq!(
        best_match(&candidates, "Shared title").unwrap_err(),
        forward
    );
    let NoMatch::Ambiguous(names) = forward else {
        panic!("different editions of this search name remain ambiguous");
    };
    assert_eq!(names.len(), 2);
    assert!(
        names
            .iter()
            .any(|name| name.contains("44444444-4444-4444-8444-444444444444"))
    );
    assert!(names.iter().any(|name| {
        name.to_ascii_lowercase()
            .contains("abcdefab-cdef-4abc-8abc-abcdefabcdef")
    }));
}

#[test]
fn an_exact_name_wins_over_a_higher_ranked_one() {
    // The rule `find_releases` already follows: an exact match ends the
    // search, and only its absence widens it. MusicBrainz ranking a
    // longer name higher must not rename the artist being asked about.
    let found = [
        candidate("Miles Davis Quintet", 100),
        candidate("Miles Davis", 88),
    ];
    let (best, confidence) = best_match(&found, "Miles Davis").expect("a match");
    assert_eq!(best.name, "Miles Davis");
    assert_eq!(confidence, Confidence::matched(88));
}

#[test]
fn a_search_never_produces_a_certainty() {
    // The roadmap's rule: a value reached by matching is never treated as
    // identified, however well it scored.
    let found = [candidate("Miles Davis", 100)];
    let (_, confidence) = best_match(&found, "Miles Davis").expect("a match");
    assert!(!confidence.is_certain(), "confidence: {confidence:?}");
    assert_eq!(confidence, Confidence::matched(95), "and it is capped");
}

#[test]
fn a_name_that_only_ranked_well_is_trusted_less() {
    let found = [candidate("Miles Davis Quintet", 90)];
    let (best, confidence) = best_match(&found, "Miles Davis").expect("a match");
    assert_eq!(best.name, "Miles Davis Quintet");
    assert_eq!(
        confidence,
        Confidence::matched(65),
        "ranked well, but it is not the name that was asked about"
    );
}

#[test]
fn two_equally_good_answers_are_refused_rather_than_arbitrated() {
    // Returning the first is an arbitrary answer given without saying so —
    // the fault `find_releases` and the moved-file rescue were both fixed
    // for. Here it would file one band's country onto another.
    let found = [candidate("Nirvana", 90), candidate("Nirvana (UK)", 90)];
    let refused = best_match(&found, "grunge band").expect_err("no arbitration");
    match refused {
        NoMatch::Ambiguous(names) => {
            assert_eq!(names, vec!["Nirvana", "Nirvana (UK)"], "both are named");
        }
        other => panic!("expected an ambiguity, got {other:?}"),
    }
}

#[test]
fn equally_ranked_namesakes_with_different_identifiers_are_ambiguous() {
    let mut other = candidate("Nirvana", 100);
    other.mbid = "another-nirvana".into();
    let found = [candidate("Nirvana", 100), other];
    for candidates in [found.to_vec(), found.into_iter().rev().collect()] {
        let Err(NoMatch::Ambiguous(names)) = best_match(&candidates, "Nirvana") else {
            panic!("namesakes remain ambiguous");
        };
        assert_eq!(
            names,
            vec!["Nirvana (another-nirvana)", "Nirvana (id-Nirvana)"]
        );
    }
}

#[test]
fn a_weak_best_answer_is_no_answer() {
    // MusicBrainz answers something for almost any query. Without a floor,
    // a misspelt folder name attaches a stranger's discography.
    let found = [candidate("Someone Else Entirely", 42)];
    assert_eq!(
        best_match(&found, "Miles Davis"),
        Err(NoMatch::TooWeak {
            best: "Someone Else Entirely".to_string(),
            score: 42
        })
    );
    assert_eq!(
        best_match::<ArtistFacts>(&[], "Miles Davis"),
        Err(NoMatch::Nothing)
    );
}

#[test]
fn two_spellings_of_one_name_are_not_an_ambiguity() {
    let first = candidate("The Beatles", 100);
    let mut spelling = candidate("Beatles, The", 100);
    spelling.mbid = first.mbid.clone();
    let found = [first, spelling];
    let (best, _) = best_match(&found, "The Beatles").expect("a match");
    assert!(best.name.contains("Beatles"));
}

/// Two relations copied out of a live answer for **Ozzy Osbourne**
/// (`8aa5b65a-5b3c-4029-92bf-47a544356934`), `inc=artist-rels`, verbatim but
/// for the fields this program does not read.
///
/// A person, and the point of keeping it: his record holds **no** `member of
/// band` at all — a solo artist is not a band — and every musician who played
/// with him is an `instrumental supporting musician`. A parser that only knew
/// the obvious relationship would have shown him an empty line-up while
/// MusicBrainz plainly holds his band.
const OZZY_RELATIONS: &str = r#"{
  "id": "8aa5b65a-5b3c-4029-92bf-47a544356934",
  "name": "Ozzy Osbourne",
  "relations": [
    { "id": "ozzy-randy-relation",
      "type": "instrumental supporting musician",
      "type-id": "ed6a7891-ce70-4e08-9839-1f2f62270497",
      "target-type": "artist",
      "direction": "backward",
      "target-credit": "Randy Rhoads",
      "begin": "1979-11",
      "end": "1982-03-19",
      "ended": true,
      "attributes": ["guitar"],
      "artist": { "type": "Person", "country": "US", "name": "Randy Rhoads",
                  "id": "19dccaac-efa8-413f-9042-28006792e0f2",
                  "sort-name": "Rhoads, Randy" } },
    { "type": "instrumental supporting musician",
      "type-id": "ed6a7891-ce70-4e08-9839-1f2f62270497",
      "target-type": "artist",
      "direction": "backward",
      "begin": "1979",
      "end": "1981",
      "ended": true,
      "attributes": ["bass guitar"],
      "artist": { "type": "Person", "country": "AU", "name": "Bob Daisley",
                  "id": "af49ecbb-a0b9-4805-9cec-f97eac794c81",
                  "sort-name": "Daisley, Bob" } }
  ]
}"#;

/// Two relations copied out of a live answer for **Judas Priest**
/// (`6b335658-22c8-485d-93de-0bc29a1d0349`), the same way.
///
/// A band this time, and it answers the question the two responses were fetched
/// to settle: the direction. Both a person's record and a band's say
/// `"backward"`, so backward cannot mean "this record is the person".
const PRIEST_RELATIONS: &str = r#"{
  "id": "6b335658-22c8-485d-93de-0bc29a1d0349",
  "name": "Judas Priest",
  "relations": [
    { "type": "instrumental supporting musician",
      "type-id": "ed6a7891-ce70-4e08-9839-1f2f62270497",
      "target-type": "artist",
      "direction": "backward",
      "begin": "2018",
      "end": null,
      "ended": false,
      "attributes": ["electric guitar"],
      "artist": { "type": "Person", "country": "GB", "name": "Andy Sneap",
                  "id": "2b9aed4d-769e-4c38-96e4-586ac59ce668",
                  "sort-name": "Sneap, Andy" } },
    { "type": "member of band",
      "type-id": "5be4c609-9afa-4ea0-910b-12ffb71e3821",
      "target-type": "artist",
      "direction": "backward",
      "begin": "1969",
      "end": "1970",
      "ended": true,
      "attributes": ["guitar family", "original"],
      "artist": { "type": "Person", "country": "GB", "name": "Ernie Chataway",
                  "id": "3651334d-6513-40e1-adbb-423acf0ad3d6",
                  "sort-name": "Chataway, Ernie" } }
  ]
}"#;

#[test]
fn a_backward_relation_names_the_player_whichever_record_it_came_from() {
    // **The question these two fixtures were fetched to answer.** One relation
    // is stated once and returned on both artists with a direction, and reading
    // it wrongly does not lose data — it inverts it. The first version of the
    // parser assumed a person's own record would read "forward"; both live
    // answers say "backward", so the direction is about the relationship's
    // definition (musician towards group) and not about which record you asked
    // for.
    for (who, json) in [("Ozzy", OZZY_RELATIONS), ("Judas Priest", PRIEST_RELATIONS)] {
        let found = artist(&parse(json)).expect("an artist");
        assert!(
            found.facts.bands().next().is_none(),
            "{who}: a backward relation is not a band this artist joined"
        );
        assert_eq!(
            found.facts.line_up().count(),
            2,
            "{who}: both relations name a player"
        );
    }
}

#[test]
fn a_solo_artist_has_supporting_musicians_and_no_members() {
    // Ozzy Osbourne's record holds not one `member of band`: he is a person,
    // not a group. Reading only the obvious relationship would have shown him
    // an empty line-up while MusicBrainz holds his whole band.
    let found = artist(&parse(OZZY_RELATIONS)).expect("an artist");
    let rows: Vec<&Membership> = found.facts.line_up().collect();
    assert!(
        rows.iter()
            .all(|m| m.kind == "instrumental supporting musician"),
        "{:?}",
        rows.iter().map(|m| &m.kind).collect::<Vec<_>>()
    );
    let randy = rows
        .iter()
        .find(|m| m.name == "Randy Rhoads")
        .expect("Randy");
    assert_eq!(randy.mbid, "19dccaac-efa8-413f-9042-28006792e0f2");
    assert_eq!(randy.relation_id.as_deref(), Some("ozzy-randy-relation"));
    assert_eq!(
        randy.role_id.as_deref(),
        Some("ed6a7891-ce70-4e08-9839-1f2f62270497")
    );
    assert_eq!(randy.direction.as_deref(), Some("backward"));
    assert_eq!(randy.credited_as.as_deref(), Some("Randy Rhoads"));
    assert_eq!(randy.attributes, vec!["guitar"]);
    // A partial date is a date: `1979-11` places him in 1980 as surely as
    // `1979` would, because only the year is ever compared.
    assert_eq!(randy.began.as_deref(), Some("1979-11"));
    assert_eq!(randy.covers(1980), Some(true));
    assert_eq!(randy.covers(1983), Some(false));
}

#[test]
fn an_attribute_is_not_always_an_instrument() {
    // Measured, and it is why the field is not called `instruments`: Judas
    // Priest's line-up carries `["guitar family", "original"]`, where
    // `original` marks an original member and is not an instrument at all.
    let found = artist(&parse(PRIEST_RELATIONS)).expect("an artist");
    let ernie = found
        .facts
        .line_up()
        .find(|m| m.name == "Ernie Chataway")
        .expect("Ernie");
    assert_eq!(ernie.kind, "member of band");
    assert_eq!(ernie.attributes, vec!["guitar family", "original"]);
    assert_eq!(ernie.years(), "1969–1970");
}

#[test]
fn a_null_end_beside_ended_false_is_a_current_member() {
    // The two fields arrive together — `"end": null, "ended": false` — and only
    // reading both says "still in the band" rather than "nobody filled it in".
    let found = artist(&parse(PRIEST_RELATIONS)).expect("an artist");
    let andy = found
        .facts
        .line_up()
        .find(|m| m.name == "Andy Sneap")
        .expect("Andy");
    assert_eq!(andy.ended, None);
    assert_eq!(andy.over, Some(false));
    assert_eq!(andy.years(), "2018–");
    assert_eq!(andy.covers(2024), Some(true));
}

#[test]
fn a_relationship_of_another_kind_is_not_a_membership() {
    // The list of relationships read is a filter, and everything else on an
    // artist's record — the URLs, a teacher, a marriage — must fall through it.
    let response = parse(
        r#"{"id":"x","name":"Someone","relations":[
            {"type":"teacher","direction":"backward",
             "artist":{"id":"t","name":"A Teacher"}},
            {"type":"wikidata","url":{"resource":"https://www.wikidata.org/wiki/Q1"}}]}"#,
    );
    let found = artist(&response).expect("an artist");
    assert!(found.facts.members.is_empty());
    assert_eq!(
        found.facts.wikidata.as_deref(),
        Some("https://www.wikidata.org/wiki/Q1"),
        "and the link relations still work"
    );
}

#[test]
fn a_label_lookup_keeps_its_external_links() {
    let response = parse(
        r#"{"id":"label-id","name":"Roadracer Records","relations":[
            {"type":"wikidata","url":{"resource":"https://www.wikidata.org/wiki/Q123"}},
            {"type":"discogs","url":{"resource":"https://www.discogs.com/label/33088"}}]}"#,
    );
    let found = label(&response).expect("a label");
    assert_eq!(
        found.facts.wikidata.as_deref(),
        Some("https://www.wikidata.org/wiki/Q123")
    );
    assert_eq!(
        found.facts.discogs.as_deref(),
        Some("https://www.discogs.com/label/33088")
    );
}

#[test]
fn musicbrainz_entity_ids_are_path_components_not_urls_or_queries() {
    assert!(valid_id("11111111-1111-4111-8111-111111111111"));
    assert!(valid_id("ABCDEF01-ABCD-ABCD-ABCD-ABCDEF012345"));
    for value in [
        "",
        "11111111-1111-4111-8111-111111111111/",
        "11111111-1111-4111-8111-111111111111?inc=url-rels",
        "../artist",
        "not-an-id",
        "11111111-1111-4111-8111-11111111111é",
    ] {
        assert!(!valid_id(value), "{value}");
    }
}

fn m1_audit_recording_with_relationship(scope: &str, relation: Json) -> Json {
    let rows = match scope {
        "recording" | "work link" => vec![relation],
        "work" | "parent work" => vec![{
            let mut work = parse(r#"{"id":"work-id","title":"A work"}"#);
            work.set("relations", Json::Arr(vec![relation]));
            let mut performance = parse(r#"{"target-type":"work","type":"performance"}"#);
            performance.set("work", work);
            performance
        }],
        _ => panic!("unknown test scope"),
    };
    let mut response = parse(r#"{"id":"recording-id","title":"A recording"}"#);
    response.set("relations", Json::Arr(rows));
    response
}

#[test]
fn m1_audit_unreadable_attributes_cannot_complete_recording_work_or_edition_credits() {
    for malformed in [
        "null",
        "false",
        "{}",
        r#""guitar""#,
        "[null]",
        r#"["guitar",null]"#,
        r#"[""]"#,
        r#"[" "]"#,
    ] {
        for scope in ["recording", "work", "work link", "parent work"] {
            let mut relation = parse(match scope {
                "work link" => {
                    r#"{"target-type":"work","type":"performance","work":{"id":"work-id"}}"#
                }
                "parent work" => {
                    r#"{"target-type":"work","type":"parts","direction":"backward","work":{"id":"parent-id"}}"#
                }
                _ => {
                    r#"{"target-type":"artist","type":"instrument","artist":{"id":"artist-id","name":"A player"}}"#
                }
            });
            relation.set("attributes", parse(malformed));
            let response = m1_audit_recording_with_relationship(scope, relation);
            assert!(recording(&response).is_none(), "{scope}: {malformed}");
            if scope == "recording" {
                assert!(release(&response).is_none(), "edition: {malformed}");
            }
        }
    }
}

#[test]
fn m1_audit_unreadable_attribute_details_cannot_complete_recording_work_or_edition_credits() {
    for key in ["attribute-ids", "attribute-values", "attribute-credits"] {
        for malformed in ["null", "false", "[]", r#"{"guitar":17}"#] {
            for scope in ["recording", "work", "work link", "parent work"] {
                let mut relation = parse(match scope {
                    "work link" => {
                        r#"{"target-type":"work","type":"performance","work":{"id":"work-id"}}"#
                    }
                    "parent work" => {
                        r#"{"target-type":"work","type":"parts","direction":"backward","work":{"id":"parent-id"}}"#
                    }
                    _ => {
                        r#"{"target-type":"artist","type":"instrument","artist":{"id":"artist-id","name":"A player"}}"#
                    }
                });
                relation.set("attributes", parse(r#"["guitar"]"#));
                relation.set(key, parse(malformed));
                let response = m1_audit_recording_with_relationship(scope, relation);
                assert!(recording(&response).is_none(), "{scope}: {key}={malformed}");
                if scope == "recording" {
                    assert!(release(&response).is_none(), "edition: {key}={malformed}");
                }
            }
        }
    }
}

#[test]
fn m1_audit_unreadable_recognized_memberships_cannot_become_completed_absences_or_inverted_links() {
    for (key, malformed) in [
        ("artist", "null"),
        ("artist", "{}"),
        ("artist", r#"{"id":17,"name":"A player"}"#),
        ("artist", r#"{"id":" ","name":"A player"}"#),
        ("direction", "null"),
        ("direction", "17"),
        ("direction", r#""sideways""#),
        ("attributes", r#""guitar""#),
        ("attributes", "[null]"),
        ("attributes", r#"["guitar",null]"#),
    ] {
        for kind in MEMBER_RELATIONS {
            let mut relation =
                parse(r#"{"direction":"backward","artist":{"id":"artist-id","name":"A player"}}"#);
            relation.set("type", kind.into());
            relation.set(key, parse(malformed));
            let mut response = parse(r#"{"id":"group-id","name":"A group","score":100}"#);
            response.set("relations", Json::Arr(vec![relation]));
            assert!(artist(&response).is_none(), "{kind}: {key}={malformed}");
            let mut search = Json::obj();
            search.set("artists", Json::Arr(vec![response]));
            assert!(
                artists(&search).is_empty(),
                "search {kind}: {key}={malformed}"
            );
        }
    }
}

#[test]
fn a_membership_requires_an_explicit_direction() {
    let response = |direction: &str| {
        parse(&format!(
            r#"{{"id":"artist-id","name":"An artist","relations":[{{"type":"member of band","artist":{{"id":"related-id"}}{direction}}}]}}"#
        ))
    };
    assert!(artist(&response("")).is_none());
    for (direction, expected) in [
        (r#","direction":"forward""#, Side::Group),
        (r#","direction":"backward""#, Side::Player),
    ] {
        assert_eq!(
            artist(&response(direction)).unwrap().facts.members[0].side,
            expected
        );
    }
}

#[test]
fn m1_audit_optional_attributes_and_unconsumed_relationships_remain_compatible() {
    for attributes in [
        "",
        r#", "attributes":[]"#,
        r#", "attributes":["guitar"],"attribute-ids":{},"attribute-values":{},"attribute-credits":{}"#,
        r#", "attributes":["guitar"],"attribute-ids":{"guitar":null},"attribute-values":{"guitar":null},"attribute-credits":{"guitar":null}"#,
    ] {
        let response = parse(&format!(
            r#"{{"id":"recording-id","title":"A recording","relations":[{{"target-type":"artist","type":"instrument","artist":{{"id":"artist-id"}}{attributes}}}]}}"#
        ));
        assert!(recording(&response).unwrap().facts.relationships_complete);
        assert!(release(&response).unwrap().facts.relationships_complete);
        let response = parse(&format!(
            r#"{{"id":"group-id","name":"A group","relations":[{{"type":"member of band","direction":"backward","artist":{{"id":"artist-id"}}{attributes}}}]}}"#
        ));
        let found = artist(&response).unwrap();
        assert!(found.facts.relationships_complete);
        assert_eq!(found.facts.members.len(), 1);
    }

    let response = parse(
        r#"{"id":"entity-id","name":"An entity","relations":[{"target-type":"unknown","type":"future relation","attributes":false,"artist":null},{"target-type":"work","type":"parts","direction":"forward","attributes":false,"work":null}]}"#,
    );
    assert!(artist(&response).unwrap().facts.members.is_empty());
    let mut work = parse(r#"{"target-type":"work","type":"performance","work":{"id":"work-id"}}"#);
    let mut target = parse(r#"{"id":"work-id"}"#);
    target.set("relations", response.get("relations").unwrap().clone());
    work.set("work", target);
    let response = m1_audit_recording_with_relationship("work link", work);
    let found = recording(&response).unwrap();
    assert!(found.facts.relationships_complete);
    assert!(found.facts.works[0].parents.is_empty());
}

#[test]
fn m1_audit_unreadable_recognized_urls_cannot_complete_artist_or_label_details() {
    for kind in ["wikidata", "discogs", "official homepage"] {
        for malformed in [
            "null",
            "false",
            "[]",
            "{}",
            r#"{"resource":17}"#,
            r#"{"resource":null}"#,
            r#"{"resource":" "}"#,
        ] {
            let mut relation = Json::obj();
            relation.set("type", kind.into());
            relation.set("url", parse(malformed));
            let mut response = parse(r#"{"id":"entity-id","name":"An entity","score":100}"#);
            response.set("relations", Json::Arr(vec![relation]));
            assert!(artist(&response).is_none(), "artist {kind}: {malformed}");
            if kind != "official homepage" {
                assert!(label(&response).is_none(), "label {kind}: {malformed}");
            }
            let mut search = Json::obj();
            search.set("artists", Json::Arr(vec![response]));
            assert!(artists(&search).is_empty(), "search {kind}: {malformed}");
        }
    }
    let response = parse(
        r#"{"id":"entity-id","name":"An entity","relations":[{"type":"future URL relation","url":null}]}"#,
    );
    assert!(artist(&response).unwrap().facts.relationships_complete);
    assert_eq!(label(&response).unwrap().facts.wikidata, None);
}

#[test]
fn m1_audit_unreadable_edition_label_info_cannot_erase_retained_label_facts() {
    for malformed in [
        "null",
        "false",
        "{}",
        r#""a label""#,
        "[null]",
        "[17]",
        r#"[{"label":17}]"#,
        r#"[{"label":{}}]"#,
        r#"[{"label":{"name":17}}]"#,
        r#"[{"label":{"name":" "}}]"#,
        r#"[{"label":{"name":"A label","id":17}}]"#,
        r#"[{"label":{"name":"A label"}},null]"#,
    ] {
        let mut response = parse(r#"{"id":"edition-id","title":"An edition"}"#);
        response.set("label-info", parse(malformed));
        assert!(release(&response).is_none(), "{malformed}");
    }
    for label_info in [
        "[]",
        r#"[{}]"#,
        r#"[{"catalog-number":"CAT-1"}]"#,
        r#"[{"label":null}]"#,
        r#"[{"label":{"name":"A label"}}]"#,
        r#"[{"label":{"name":"A label","id":null}}]"#,
    ] {
        let mut response = parse(r#"{"id":"edition-id","title":"An edition"}"#);
        response.set("label-info", parse(label_info));
        assert!(release(&response).is_some(), "compatible: {label_info}");
    }
}

#[test]
fn m1_audit_unreadable_consumed_relationship_metadata_cannot_complete_credits_or_memberships() {
    for (key, malformed) in [
        ("id", "17"),
        ("type-id", "[]"),
        ("target-credit", "false"),
        ("direction", "17"),
        ("begin", "17"),
        ("end", "false"),
        ("ended", r#""false""#),
        ("ordering-key", "1.5"),
        ("ordering-key", "-1"),
    ] {
        for scope in ["recording", "work"] {
            let mut relation = parse(
                r#"{"target-type":"artist","type":"instrument","direction":"backward","artist":{"id":"artist-id","name":"A player"}}"#,
            );
            relation.set(key, parse(malformed));
            let response = m1_audit_recording_with_relationship(scope, relation.clone());
            assert!(recording(&response).is_none(), "{scope}: {key}={malformed}");
            if scope == "recording" {
                assert!(release(&response).is_none(), "edition: {key}={malformed}");
                if key != "ordering-key" {
                    relation.set("type", "member of band".into());
                    let mut artist_response = parse(r#"{"id":"group-id","name":"A group"}"#);
                    artist_response.set("relations", Json::Arr(vec![relation]));
                    assert!(
                        artist(&artist_response).is_none(),
                        "membership: {key}={malformed}"
                    );
                }
            }
        }
    }
    for scope in ["recording", "work"] {
        let response = m1_audit_recording_with_relationship(
            scope,
            parse(
                r#"{"target-type":"artist","type":"instrument","id":null,"type-id":null,"direction":null,"target-credit":null,"begin":null,"end":null,"ended":null,"ordering-key":null,"artist":{"id":"artist-id","name":null}}"#,
            ),
        );
        assert!(recording(&response).is_some(), "nullable {scope}");
        if scope == "recording" {
            assert!(release(&response).is_some());
        }
    }
    let response = parse(
        r#"{"id":"group-id","name":"A group","relations":[{"type":"member of band","id":null,"type-id":null,"direction":"backward","target-credit":null,"begin":null,"end":null,"ended":null,"artist":{"id":"artist-id","name":null}}]}"#,
    );
    assert_eq!(artist(&response).unwrap().facts.members.len(), 1);
}

#[test]
fn m1_audit_unreadable_work_link_and_parent_metadata_cannot_drop_completed_evidence() {
    for scope in ["work link", "parent work"] {
        for (key, malformed) in [
            ("id", "17"),
            ("type-id", "17"),
            ("direction", "17"),
            ("direction", r#""sideways""#),
            ("type", "17"),
            ("ordering-key", "1.5"),
        ] {
            if (scope == "work link" && key == "ordering-key")
                || (scope == "parent work" && key == "type")
            {
                continue;
            }
            let mut relation = parse(match scope {
                "work link" => {
                    r#"{"target-type":"work","type":"performance","direction":"forward","work":{"id":"work-id"}}"#
                }
                _ => {
                    r#"{"target-type":"work","type":"parts","direction":"backward","work":{"id":"parent-id"}}"#
                }
            });
            relation.set(key, parse(malformed));
            let response = m1_audit_recording_with_relationship(scope, relation);
            assert!(recording(&response).is_none(), "{scope}: {key}={malformed}");
        }
    }
}

#[test]
fn m1_audit_unreadable_supplied_credit_names_cannot_erase_display_evidence() {
    for scope in ["recording", "work", "work link", "parent work"] {
        let relation = parse(match scope {
            "work link" => {
                r#"{"target-type":"work","type":"performance","work":{"id":"work-id","title":17}}"#
            }
            "parent work" => {
                r#"{"target-type":"work","type":"parts","direction":"backward","work":{"id":"parent-id","title":17}}"#
            }
            _ => {
                r#"{"target-type":"artist","type":"instrument","artist":{"id":"artist-id","name":17}}"#
            }
        });
        let response = m1_audit_recording_with_relationship(scope, relation.clone());
        assert!(recording(&response).is_none(), "{scope}");
        if scope == "recording" {
            assert!(release(&response).is_none());
            let mut relation = relation;
            relation.set("type", "member of band".into());
            let mut artist_response = parse(r#"{"id":"group-id","name":"A group"}"#);
            artist_response.set("relations", Json::Arr(vec![relation]));
            assert!(artist(&artist_response).is_none());
        }
    }
}

#[test]
fn m1_audit_unreadable_relationship_discriminators_cannot_hide_consumed_targets() {
    for relation in [
        r#"{"target-type":17,"type":"instrument","artist":{"id":"artist-id"}}"#,
        r#"{"target-type":[],"type":"performance","work":{"id":"work-id"}}"#,
        r#"{"target-type":"unknown","type":17}"#,
    ] {
        let response = m1_audit_recording_with_relationship("recording", parse(relation));
        assert!(recording(&response).is_none(), "recording: {relation}");
        assert!(release(&response).is_none(), "edition: {relation}");
    }
    let response = parse(
        r#"{"id":"artist-id","name":"An artist","relations":[{"type":17,"artist":{"id":"player-id"}}]}"#,
    );
    assert!(artist(&response).is_none());
    assert!(label(&response).is_none());

    for relation in [
        r#"{"target-type":null,"type":null}"#,
        r#"{"target-type":"future target","type":"future relation","artist":null,"attributes":false}"#,
    ] {
        let response = m1_audit_recording_with_relationship("recording", parse(relation));
        assert!(recording(&response).is_some(), "compatible: {relation}");
        assert!(release(&response).is_some(), "compatible: {relation}");
    }
}

#[test]
fn m1_audit_unreadable_consumed_artist_facts_cannot_replace_retained_lists_or_dates() {
    let mut invalid_fields = Vec::new();
    for key in ["genres", "tags", "aliases"] {
        for malformed in [
            "null",
            "false",
            "{}",
            r#""a name""#,
            "[null]",
            "[17]",
            "[{}]",
            r#"[{"name":17}]"#,
            r#"[{"name":" "}]"#,
            r#"[{"name":"A name"},null]"#,
        ] {
            invalid_fields.push((key, malformed));
        }
    }
    for key in ["genres", "tags"] {
        invalid_fields.push((key, r#"[{"name":"A genre","count":"ten"}]"#));
    }
    invalid_fields.extend([
        ("area", "17"),
        ("area", "false"),
        ("area", "[]"),
        ("area", r#"{"name":17}"#),
        ("life-span", "17"),
        ("life-span", "false"),
        ("life-span", "[]"),
        ("life-span", r#"{"begin":17}"#),
        ("life-span", r#"{"end":false}"#),
        ("life-span", r#"{"ended":"false"}"#),
    ]);
    for (key, malformed) in invalid_fields {
        let mut response = parse(r#"{"id":"artist-id","name":"An artist","score":100}"#);
        response.set(key, parse(malformed));
        assert!(artist(&response).is_none(), "lookup {key}={malformed}");
        let mut search = Json::obj();
        search.set("artists", Json::Arr(vec![response]));
        assert!(artists(&search).is_empty(), "search {key}={malformed}");
    }

    for compatible in [
        "",
        r#", "genres":[],"tags":[],"aliases":[],"area":null,"life-span":null"#,
        r#", "genres":[],"tags":false,"area":{},"life-span":{}"#,
        r#", "genres":[{"name":"Rock","count":null,"future":[]}],"tags":[null],"aliases":[{"name":"An alias","future":null}],"area":{"name":null},"life-span":{"begin":null,"end":null,"ended":null}"#,
        r#", "tags":[{"name":"Rock","count":-1}],"future-field":false"#,
    ] {
        let response = parse(&format!(
            r#"{{"id":"artist-id","name":"An artist"{compatible}}}"#
        ));
        assert!(artist(&response).is_some(), "compatible: {compatible}");
    }
}

#[test]
fn m1_audit_parent_relation_type_uuid_casing_does_not_remove_the_parent() {
    for type_id in [
        "ca8d3642-ce5f-49f8-91f2-125d72524e6a",
        "CA8D3642-CE5F-49F8-91F2-125D72524E6A",
    ] {
        let response = m1_audit_recording_with_relationship(
            "parent work",
            parse(&format!(
                r#"{{"target-type":"work","type":"parts","type-id":"{type_id}","direction":"backward","work":{{"id":"parent-id","title":"A parent"}}}}"#
            )),
        );
        let found = recording(&response).unwrap();
        assert_eq!(found.facts.works[0].parents.len(), 1, "{type_id}");
        assert_eq!(found.facts.works[0].parents[0].mbid, "parent-id");
    }
}

#[test]
fn m1_followup_edition_timing_treats_zero_as_the_first_disc() {
    let edition = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let recording = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let reply = parse(&format!(
        r#"{{"id":"{edition}","media":[
            {{"position":1,"tracks":[{{"position":2,"recording":{{"id":"{recording}"}},"length":121000}}]}},
            {{"position":2,"tracks":[{{"position":2,"recording":{{"id":"{recording}"}},"length":124000}}]}}
        ]}}"#
    ));
    assert_eq!(
        edition_track_length(&reply, edition, None, Some(recording), 0, Some(2)),
        Some(121_000)
    );
    assert_eq!(
        edition_track_length(&reply, edition, None, Some(recording), 2, Some(2)),
        Some(124_000)
    );
    assert_eq!(
        edition_track_length(&reply, edition, None, Some(recording), 0, Some(0)),
        None
    );
}

#[test]
fn m1_audit_edition_timing_keeps_opaque_legacy_selectors_literal() {
    let edition_id = "11111111-1111-4111-8111-111111111111";
    let response = parse(&format!(
        r#"{{"id":"{edition_id}","media":[{{"position":1,"tracks":[{{"id":"placement","position":1,"recording":{{"id":"recording"}},"length":120000}}]}}]}}"#
    ));
    assert_eq!(
        edition_track_length(
            &response,
            edition_id,
            Some("PLACEMENT"),
            Some("recording"),
            1,
            Some(1)
        ),
        None
    );
    assert_eq!(
        edition_track_length(
            &response,
            edition_id,
            Some("placement"),
            Some("RECORDING"),
            1,
            Some(1)
        ),
        None
    );
    assert_eq!(
        edition_track_length(&response, edition_id, None, Some("RECORDING"), 1, Some(1)),
        None
    );
    assert_eq!(
        edition_track_length(
            &response,
            edition_id,
            Some("placement"),
            Some("recording"),
            1,
            Some(1)
        ),
        Some(120000)
    );
    let uuid_response = parse(&format!(
        r#"{{"id":"{edition_id}","media":[{{"position":1,"tracks":[{{"id":"abcdef01-abcd-abcd-abcd-abcdef012345","position":1,"recording":{{"id":"abcdef02-abcd-abcd-abcd-abcdef012345"}},"length":120000}}]}}]}}"#
    ));
    assert_eq!(
        edition_track_length(
            &uuid_response,
            edition_id,
            Some("ABCDEF01-ABCD-ABCD-ABCD-ABCDEF012345"),
            Some("ABCDEF02-ABCD-ABCD-ABCD-ABCDEF012345"),
            1,
            Some(1)
        ),
        Some(120000)
    );
}

#[test]
fn m1_audit_unreadable_consumed_entity_text_cannot_replace_retained_facts() {
    for malformed in ["17", "false", "[]", "{}"] {
        for key in ["name", "country", "type", "disambiguation", "sort-name"] {
            let mut response = parse(r#"{"id":"artist-id","name":"An artist","score":100}"#);
            response.set(key, parse(malformed));
            assert!(artist(&response).is_none(), "artist {key}={malformed}");
            let mut search = Json::obj();
            search.set("artists", Json::Arr(vec![response]));
            assert!(
                artists(&search).is_empty(),
                "artist search {key}={malformed}"
            );
        }
        for key in ["title", "first-release-date"] {
            let mut group = parse(
                r#"{"id":"11111111-1111-4111-8111-111111111111","title":"An album","score":100}"#,
            );
            group.set(key, parse(malformed));
            assert!(release_group(&group).is_none(), "group {key}={malformed}");
            let mut search = Json::obj();
            search.set("release-groups", Json::Arr(vec![group.clone()]));
            assert!(release_groups(&search).is_empty());
            let mut edition = parse(r#"{"id":"edition-id","title":"An edition"}"#);
            edition.set("release-group", group);
            assert!(
                release(&edition).is_none(),
                "nested group {key}={malformed}"
            );
            search.set("release-group-count", 1u32.into());
            assert!(discography_page(&search).is_none());
        }
        let response = parse(&format!(
            r#"{{"id":"recording-or-edition","title":{malformed}}}"#
        ));
        assert!(
            recording(&response).is_none(),
            "recording title={malformed}"
        );
        assert!(release(&response).is_none(), "edition title={malformed}");
        let response = parse(&format!(
            r#"{{"id":"label-id","name":{malformed},"score":100}}"#
        ));
        assert!(label(&response).is_none(), "label name={malformed}");
        let mut search = Json::obj();
        search.set("labels", Json::Arr(vec![response]));
        assert!(labels(&search).is_empty());
    }
    assert!(artist(&parse(r#"{"id":"artist-id","name":null,"country":null,"type":null,"disambiguation":null,"sort-name":null}"#)).is_some());
    assert!(recording(&parse(r#"{"id":"recording-id","title":null}"#)).is_some());
    assert!(
        release_group(&parse(
            r#"{"id":"group-id","title":null,"first-release-date":null}"#
        ))
        .is_some()
    );
    assert!(release(&parse(r#"{"id":"edition-id","title":null,"date":17}"#)).is_some());
    assert!(label(&parse(r#"{"id":"label-id","name":null}"#)).is_some());
    let response = parse(
        r#"{"id":"edition-id","title":17,"date":false,"release-group":{"id":"group-id","title":"A readable group"}}"#,
    );
    assert_eq!(release(&response).unwrap().name, "A readable group");
}
