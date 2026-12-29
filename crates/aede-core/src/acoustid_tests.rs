//! Tests for [`super`], split out of `acoustid.rs`.
//!
//! The fixture below follows the shape published on
//! <https://acoustid.org/webservice>. These offline fixtures cover parser
//! behavior independently of the optional manual check with an application key.

use super::*;
use crate::json::parse;

fn json(text: &str) -> Json {
    parse(text).expect("the fixture is valid JSON")
}

#[test]
fn an_unknown_status_or_malformed_result_table_is_not_a_successful_lookup() {
    for text in [
        r#"{"status":"pending","results":[]}"#,
        r#"{"status":"ok"}"#,
        r#"{"status":"ok","results":{}}"#,
        r#"{"status":"ok","results":[null]}"#,
        r#"{"status":"ok","results":[{"id":"track","score":-0.1}]}"#,
        r#"{"status":"ok","results":[{"id":"track","score":1.1}]}"#,
        r#"{"status":"ok","results":[{"id":"track"}]}"#,
        r#"{"status":"ok","results":[{"score":0.9}]}"#,
    ] {
        assert!(refused(&json(text)).is_some(), "{text}");
    }
    let error_with_results =
        json(r#"{"status":"error","results":[{"score":1,"recordings":[{"id":"wrong"}]}]}"#);
    assert_eq!(best(&error_with_results), None);
}

#[test]
fn m1_audit_acoustic_candidates_keep_one_recording_across_uuid_case_variants() {
    let recording = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let other = "99999999-9999-4999-8999-999999999999";
    for upper_wins in [false, true] {
        let upper = recording.to_uppercase();
        let (preferred, duplicate) = if upper_wins {
            (upper.as_str(), recording)
        } else {
            (recording, upper.as_str())
        };
        for reverse in [false, true] {
            let mut rows = vec![
                json(&format!(
                    r#"{{"id":"first-acoustic-result","score":0.8,"recordings":[{{"id":"{duplicate}","title":"Earlier metadata"}}]}}"#
                )),
                json(&format!(
                    r#"{{"id":"preferred-acoustic-result","score":0.95,"recordings":[{{"id":"{preferred}","title":"Preferred metadata"}}]}}"#
                )),
                json(&format!(
                    r#"{{"id":"another-acoustic-result","score":0.9,"recordings":[{{"id":"{other}","title":"A distinct recording"}}]}}"#
                )),
            ];
            if reverse {
                rows.reverse();
            }
            let mut response = Json::obj();
            response.set("status", "ok".into());
            response.set("results", Json::Arr(rows));
            assert_eq!(refused(&response), None);
            let found = candidates(&response);
            assert_eq!(found.len(), 2, "one recording must occupy only one choice");
            assert_eq!(
                found[0].recording, preferred,
                "preserve the preferred response's spelling"
            );
            assert_eq!(found[0].score, 0.95);
            assert_eq!(found[0].title.as_deref(), Some("Preferred metadata"));
            assert_eq!(found[1].recording, other);
            assert_eq!(best(&response), Some(found[0].clone()));
        }
    }
    for (first, second) in [
        (
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB",
        ),
        (
            "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        ),
    ] {
        let response = json(&format!(
            r#"{{"status":"ok","results":[{{"id":"tied-result","score":0.9,"recordings":[{{"id":"{second}"}},{{"id":"{first}"}}]}}]}}"#
        ));
        assert_eq!(
            best(&response).unwrap().recording,
            first,
            "UUID case cannot change the tied recording order"
        );
    }
}

#[test]
fn malformed_musicbrainz_recording_ids_cannot_be_acoustic_candidates() {
    for invalid in [
        "not-a-recording-id",
        "11111111-1111-4111-8111-11111111111g",
        "https://musicbrainz.org/recording/11111111-1111-4111-8111-111111111111",
        "11111111-1111-4111-8111-111111111111?query=another",
    ] {
        let reply = json(&format!(
            r#"{{"status":"ok","results":[{{"id":"acoustic-track","score":1,"recordings":[{{"id":"{invalid}","title":"False candidate"}}]}}]}}"#
        ));
        assert!(refused(&reply).is_some(), "{invalid}");
        assert!(candidates(&reply).is_empty(), "{invalid}");
        assert_eq!(best(&reply), None, "{invalid}");
    }
}

#[test]
fn malformed_metadata_cannot_silently_change_a_recording_candidate() {
    let id = "11111111-1111-4111-8111-111111111111";
    for fields in [
        r#""title":17"#,
        r#""artists":{"name":"Artist"}"#,
        r#""artists":[false]"#,
        r#""artists":[{"name":17}]"#,
        r#""releasegroups":"Album""#,
        r#""releasegroups":[{},{"title":17}]"#,
    ] {
        let response = json(&format!(
            r#"{{"status":"ok","results":[{{"id":"hit","score":0.95,"recordings":[{{"id":"{id}",{fields}}}]}}]}}"#
        ));
        assert!(
            matches!(
                checked_candidates(&response),
                Err(LookupFailure::Malformed(_))
            ),
            "{fields}"
        );
        assert!(best(&response).is_none());
    }

    let response = json(&format!(
        r#"{{"status":"ok","results":[{{"id":"hit","score":0.95,"recordings":[{{"id":"{id}","title":null,"artists":null,"releasegroups":[{{}},{{"title":"Album"}}]}}]}}]}}"#
    ));
    let candidate = checked_candidates(&response).unwrap().pop().unwrap();
    assert_eq!(candidate.album.as_deref(), Some("Album"));
    assert!(candidate.title.is_none() && candidate.artists.is_empty());
}

#[test]
fn equally_scored_duplicates_keep_the_more_complete_metadata() {
    let id = "11111111-1111-4111-8111-111111111111";
    let sparse = format!(r#"{{"id":"earlier","score":0.9,"recordings":[{{"id":"{id}"}}]}}"#);
    let complete = format!(
        r#"{{"id":"later","score":0.9,"recordings":[{{"id":"{id}","title":"Title","artists":[{{"name":"Artist"}}],"releasegroups":[{{"title":"Album"}}]}}]}}"#
    );
    for rows in [
        format!("{sparse},{complete}"),
        format!("{complete},{sparse}"),
    ] {
        let response = json(&format!(r#"{{"status":"ok","results":[{rows}]}}"#));
        let found = checked_candidates(&response).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title.as_deref(), Some("Title"));
        assert_eq!(found[0].artists, ["Artist"]);
        assert_eq!(found[0].album.as_deref(), Some("Album"));
    }
}

#[test]
fn duplicate_recording_metadata_is_stable_when_scores_and_completeness_tie() {
    let first = r#"{"id":"first","score":0.9,"recordings":[{"id":"abcdefab-cdef-4abc-8def-abcdefabcdef","title":"Track title"}]}"#;
    let second = r#"{"id":"second","score":0.9,"recordings":[{"id":"ABCDEFAB-CDEF-4ABC-8DEF-ABCDEFABCDEF","title":"Other title"}]}"#;
    let answer = |a, b| json(&format!(r#"{{"status":"ok","results":[{a},{b}]}}"#));
    let expected = checked_candidates(&answer(first, second)).unwrap();
    assert_eq!(expected.len(), 1);
    assert_eq!(
        checked_candidates(&answer(second, first)).unwrap(),
        expected
    );
}

#[test]
fn a_score_outside_the_services_range_is_not_an_identification() {
    for score in ["-0.1", "1.1", "null", "\"0.9\""] {
        let response = json(&format!(
            r#"{{"status":"ok","results":[{{"id":"track","score":{score},"recordings":[{{"id":"wrong"}}]}}]}}"#
        ));
        assert_eq!(best(&response), None, "score: {score}");
    }
    let missing =
        json(r#"{"status":"ok","results":[{"id":"track","recordings":[{"id":"wrong"}]}]}"#);
    assert_eq!(best(&missing), None);
}

/// Two results, the better one second, each with a recording.
const ANSWER: &str = r#"{
  "status": "ok",
  "results": [
    { "id": "9ff43b6a", "score": 0.71,
      "recordings": [
        { "id": "b1a9c0de-2222-4222-8222-222222222222", "title": "So What (live)", "duration": 545,
          "artists": [{ "id": "561d854a", "name": "Miles Davis" }] } ] },
    { "id": "5c1b3f77", "score": 0.98,
      "recordings": [
        { "id": "a3e4f5c6-1111-4111-8111-111111111111", "title": "So What", "duration": 545,
          "artists": [{ "id": "561d854a", "name": "Miles Davis" },
                      { "id": "0f1e2d3c", "name": "John Coltrane" }],
          "releasegroups": [{ "id": "c9fdb94c", "title": "Kind of Blue",
                              "type": "Album" }] } ] }
  ]
}"#;

#[test]
fn the_best_score_wins_whatever_order_the_answer_came_in() {
    let heard = best(&json(ANSWER)).expect("a match");
    assert_eq!(heard.recording, "a3e4f5c6-1111-4111-8111-111111111111");
    assert_eq!(heard.score, 0.98);
    assert_eq!(heard.title.as_deref(), Some("So What"));
    assert_eq!(heard.artists, vec!["Miles Davis", "John Coltrane"]);
    assert_eq!(heard.album.as_deref(), Some("Kind of Blue"));
}

#[test]
fn a_result_with_no_recording_is_not_an_answer() {
    // The service replies with its own track identifiers even when it knows
    // nothing else about them. A caller taking the first result would file a
    // record naming a track nobody can look up — true, useless, and
    // indistinguishable from a real identification at a glance.
    let bare = json(r#"{"status":"ok","results":[{"id":"9ff43b6a","score":1.0}]}"#);
    assert_eq!(best(&bare), None);
    assert_eq!(refused(&bare), None, "recording metadata is optional");
    let empty =
        json(r#"{"status":"ok","results":[{"id":"9ff43b6a","score":1.0,"recordings":[]}]}"#);
    assert_eq!(best(&empty), None);
    assert_eq!(
        refused(&empty),
        None,
        "an empty recording table is a genuine miss"
    );

    // Nor is a recording with no identifier.
    let nameless = json(
        r#"{"status":"ok","results":[{"id":"x","score":1.0,
             "recordings":[{"title":"So What"}]}]}"#,
    );
    assert_eq!(best(&nameless), None);
    assert!(
        refused(&nameless).is_some(),
        "present metadata must be readable"
    );

    // And a service that found nothing answers with an empty list, which is
    // an answer — "asked, and it does not know" — not a failure.
    let nothing = json(r#"{"status":"ok","results":[]}"#);
    assert_eq!(best(&nothing), None);
    assert_eq!(refused(&nothing), None);
}

#[test]
fn two_runs_over_one_unchanged_file_answer_the_same_thing() {
    // Ties broken by identifier: a match that changes between runs cannot be
    // compared with the one stored last time, which is the whole point of
    // storing it.
    let tied = json(
        r#"{"status":"ok","results":[
             {"id":"x","score":0.9,"recordings":[{"id":"ffffffff-ffff-4fff-8fff-ffffffffffff","title":"B"}]},
             {"id":"y","score":0.9,"recordings":[{"id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","title":"A"}]}]}"#,
    );
    assert_eq!(
        best(&tied).expect("a match").recording,
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    );
    assert_eq!(best(&tied), best(&tied));
}

#[test]
fn an_error_answered_with_two_hundred_is_still_an_error() {
    // A bad key answers `200 OK` with `"status": "error"`. A client reading
    // only the HTTP code would file "this file is unknown" for every file in
    // the library, and the reader would conclude their music is unidentifiable.
    let bad = json(r#"{"status":"error","error":{"message":"lookup refused"}}"#);
    assert_eq!(refused(&bad).as_deref(), Some("lookup refused"));
    assert_eq!(best(&bad), None);

    // An answer with no status at all is not trusted either.
    assert!(refused(&json(r#"{"results":[]}"#)).is_some());
    assert_eq!(refused(&json(r#"{"status":"ok","results":[]}"#)), None);
}

#[test]
fn a_lookup_carries_the_two_keys_only_in_headers() {
    let lookup = Lookup::new("application-fixture", Some("user-fixture"), "AQ+/=", 183);
    assert_eq!(
        lookup.fields(),
        [
            ("meta", "recordings releasegroups"),
            ("duration", "183"),
            ("fingerprint", "AQ+/=")
        ]
    );
    assert_eq!(
        lookup.headers(),
        [
            ("Acoustid-App-Key", "application-fixture"),
            ("Acoustid-User-Key", "user-fixture")
        ]
    );
    assert_eq!(
        Lookup::new("application-fixture", None, "AQ+/=", 183).headers(),
        [("Acoustid-App-Key", "application-fixture")]
    );
}

#[test]
fn credential_errors_cannot_be_taken_for_empty_results_or_echo_provider_details() {
    for (code, expected) in [
        (4, LookupFailure::InvalidApplicationKey),
        (6, LookupFailure::InvalidUserKey),
        (21, LookupFailure::UserKeyRequired),
    ] {
        let response = json(&format!(
            r#"{{"status":"error","error":{{"code":{code},"message":"provider detail"}}}}"#
        ));
        let actual = checked_candidates(&response).unwrap_err();
        assert_eq!(actual, expected);
        assert!(!actual.to_string().contains("provider detail"));
    }
}

#[test]
fn an_installation_can_override_a_distributors_application_key() {
    let default = Some("bundled-fixture");
    assert_eq!(
        application_key(Some(" local-fixture "), default),
        Some("local-fixture")
    );
    for runtime in [None, Some(""), Some(" "), Some("bad\nheader")] {
        assert_eq!(application_key(runtime, default), default);
    }
    assert_eq!(application_key(None, Some("bad\nheader")), None);
    assert_eq!(application_key(None, None), None);
}

#[test]
fn the_message_for_a_missing_key_explains_rather_than_orders() {
    let said = no_key();
    assert!(said.contains(KEY_VARIABLE));
    assert!(said.contains("acoustid.org/new-application"), "{said}");
    assert!(said.contains("default application key"), "{said}");
    assert!(said.contains("Nothing else in Aède needs it"));
}

#[test]
fn interactive_candidates_keep_distinct_recordings_in_confidence_order() {
    let response = json(ANSWER);
    let values = candidates(&response);
    assert_eq!(values.len(), 2);
    assert_eq!(values[0], best(&response).unwrap());
    assert_eq!(values[1].recording, "b1a9c0de-2222-4222-8222-222222222222");
    assert!(candidates(&json(r#"{"status":"error","results":[]}"#)).is_empty());
}
