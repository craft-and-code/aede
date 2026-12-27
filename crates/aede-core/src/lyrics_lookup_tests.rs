use super::*;
fn json(value: &str) -> Json {
    crate::json::parse(value).unwrap()
}
#[test]
fn direct_answers_retain_legacy_words_clearing_cues_and_duration_tolerance() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    for (text, synced) in [
        ("Plain words", false),
        ("[02:02]Last cue", true),
        ("[00:01]", true),
    ] {
        let mut answer = json(r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":null}"#);
        answer.set("syncedLyrics", text.into());
        let Found::Words(words) = read_direct(&answer, &query).unwrap() else {
            panic!("legacy answer lost");
        };
        assert_eq!(words.text, text);
        assert_eq!(words.synced, synced);
    }
    let mut answer = json(
        r#"{"artistName":" Artist ","trackName":"song","duration":122,"instrumental":true,"plainLyrics":null,"syncedLyrics":null}"#,
    );
    assert_eq!(read_direct(&answer, &query).unwrap(), Found::Instrumental);
    for invalid in [Json::from(122.001), Json::from(117u64), Json::Null] {
        answer.set("duration", invalid);
        assert!(read_direct(&answer, &query).is_err());
    }
    let partial = json(
        r#"{"artistName":"Artist","instrumental":false,"plainLyrics":"Words","syncedLyrics":null}"#,
    );
    assert!(read_direct(&partial, &query).is_err());
    let late =
        json(r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":"[02:02.001]Late"}"#);
    assert_eq!(read_direct(&late, &query).unwrap(), Found::Nothing);
}

#[test]
fn clearing_only_timings_do_not_hide_readable_plain_lyrics() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    let answer = json(
        r#"{"instrumental":false,"plainLyrics":"Lyrics to read","syncedLyrics":"[00:01]\n[00:02]"}"#,
    );
    assert_eq!(
        read_direct(&answer, &query),
        Ok(Found::Words(Words {
            text: "Lyrics to read".into(),
            synced: false,
        }))
    );
}

#[test]
fn direct_answers_keep_plain_text_in_the_synced_field_when_other_cues_cannot_be_used() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    for cues in ["[03:00]Too late", "[00:03]"] {
        let mut answer = json(
            r#"{"artistName":"Artist","trackName":"Song","duration":120,"instrumental":false,
                 "plainLyrics":null,"syncedLyrics":"Readable plain words"}"#,
        );
        answer.set("plainLyrics", cues.into());
        assert_eq!(
            read_direct(&answer, &query),
            Ok(Found::Words(Words {
                text: "Readable plain words".into(),
                synced: false,
            }))
        );
    }
}

#[test]
fn usable_timed_words_in_either_field_survive_clearings_and_an_out_of_range_timeline() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    let expected = Words {
        text: "[00:04]Synthetic timed line".into(),
        synced: true,
    };
    for rejected in ["[03:00]Too late", "[00:01]\n[00:02]"] {
        let mut answer = json(
            r#"{"id":24,"artistName":"Artist","trackName":"Song","albumName":"Album","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":null}"#,
        );
        answer.set("syncedLyrics", rejected.into());
        answer.set("plainLyrics", expected.text.clone().into());
        assert_eq!(
            read_direct(&answer, &query),
            Ok(Found::Words(expected.clone()))
        );
        assert_eq!(read_candidate(&answer, &query).unwrap().words, expected);
        assert_eq!(
            read_search(&Json::Arr(vec![answer]), &query),
            Some(expected.clone())
        );
    }
}

#[test]
fn identical_search_rows_may_repeat_without_an_ambiguous_version_identifier() {
    let row = json(
        r#"{"id":7,"artistName":"Artist","trackName":"Song","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Synthetic line"}"#,
    );
    let answer = Json::Arr(vec![row.clone(), row]);
    validate_search(&answer).unwrap();
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "",
        duration_ms: 120_000,
    };
    let versions = candidates(&answer, &query);
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].id, 7);
}

#[test]
fn catalog_versions_compare_chronological_cues_and_keep_simultaneous_line_order() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    let record = |id: u64, text: &str| {
        let mut row = json(
            r#"{"artistName":"Artist","trackName":"Song","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":null}"#,
        );
        row.set("id", id.into());
        row.set("syncedLyrics", text.into());
        row
    };
    let versions = Json::Arr(vec![
        record(
            1,
            "[00:05][00:30]Chorus\n[00:15]First line\n[00:15]Second line\n[00:35]",
        ),
        record(
            2,
            "[00:05]Chorus\n[00:15]First line\n[00:15]Second line\n[00:30]Chorus\n[00:35]",
        ),
        record(
            3,
            "[00:05]Chorus\n[00:15]Second line\n[00:15]First line\n[00:30]Chorus\n[00:35]",
        ),
        record(
            4,
            "[00:05]Chorus\n[00:15]First line\n[00:15]Second line\n[00:30]Chorus",
        ),
    ]);
    assert_eq!(
        candidates(&versions, &query)
            .iter()
            .map(|candidate| candidate.id)
            .collect::<Vec<_>>(),
        [1, 3, 4]
    );
}

#[test]
fn search_refuses_other_recordings_and_prefers_the_matching_release() {
    let q = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    let record = |title: &str, duration: u64, album: &str, cue: &str| {
        json(&format!(
            r#"{{"artistName":"Artist","trackName":"{title}","albumName":"{album}","duration":{duration},"instrumental":false,"plainLyrics":null,"syncedLyrics":"{cue}"}}"#
        ))
    };
    let wrong = record("Song (Live)", 120, "Album", "[00:01]live");
    let long = record("Song", 123, "Album", "[00:01]extended");
    let plain = record("Song", 120, "Album", "no timing");
    assert!(
        read_search(
            &Json::Arr(vec![wrong.clone(), long.clone(), plain.clone()]),
            &q
        )
        .is_none()
    );
    let exact = record("Song", 120, "Album", "[00:02]exact");
    let other = record("Song", 121, "Compilation", "[00:01]other");
    assert_eq!(
        read_search(&Json::Arr(vec![wrong, long, plain, exact, other]), &q)
            .unwrap()
            .text,
        "[00:02]exact"
    );
    assert!(q.search_url().contains("track_name=Song"));
    assert!(q.better_url().ends_with("&d=120"));
}
#[test]
fn public_cache_requires_real_timings_and_a_compatible_timeline() {
    let q = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    assert!(
        read_better(&json(r#"{"provider":"kugou","lyrics":"[00:01]Words"}"#), &q)
            .unwrap()
            .synced
    );
    for text in [
        r#"{"provider":"kugou","lyrics":"Words without timing"}"#,
        r#"{"provider":"kugou","lyrics":"[03:00]Wrong version"}"#,
        r#"{"error":"authentication required"}"#,
        r#"{"provider":"other","lyrics":"[00:01]Words"}"#,
    ] {
        assert!(read_better(&json(text), &q).is_none());
    }
}
#[test]
fn a_provider_field_name_does_not_turn_plain_text_into_synchronized_lyrics() {
    let Found::Words(words) = lrclib::read_checked(&json(
        r#"{"instrumental":false,"plainLyrics":"words","syncedLyrics":"actually plain"}"#,
    ))
    .unwrap() else {
        panic!()
    };
    assert!(!words.synced);
    let Found::Words(words) = lrclib::read_checked(&json(
        r#"{"instrumental":false,"plainLyrics":"[00:01]actually timed","syncedLyrics":"plain"}"#,
    ))
    .unwrap() else {
        panic!()
    };
    assert!(words.synced);
}

#[test]
fn fetched_words_must_remain_completely_readable_after_sidecar_serialization() {
    assert!(
        Words::parse("x".repeat(256 * 1024)).is_none(),
        "the required trailing newline must fit"
    );
    let expanded = format!("{}{}", "[00:01]".repeat(2049), "x".repeat(512));
    assert!(
        Words::parse(expanded).is_none(),
        "do not persist timestamp expansion the complete reader must refuse"
    );
    let text = format!("{}\n", "x".repeat(256 * 1024 - 1));
    assert!(Words::parse(text).is_some());
}

#[test]
fn catalog_versions_collapse_duplicate_words_but_keep_distinct_timing() {
    let q = Query {
        artist: "Artist",
        title: "Song",
        album: "Original",
        duration_ms: 120_000,
    };
    let fixture = json(
        r#"[
      {"id":4,"artistName":"Artist","trackName":"Song","albumName":"Compilation","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[ar:Artist]\r\n[00:10.00]Line\r\n"},
      {"id":3,"artistName":"Artist","trackName":"Song","albumName":"Original","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:10]Line"},
      {"id":8,"artistName":"Artist","trackName":"Song","albumName":"Reissue","duration":121,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:11]Line"},
      {"id":9,"artistName":"Artist","trackName":"Song","albumName":"Reissue","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:11]"},
      {"id":6,"artistName":"Artist","trackName":"Song","albumName":"Outside duration","duration":150,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:18]Line"},
      {"id":5,"artistName":"Artist","trackName":"Song (Live)","albumName":"Live","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:44]Live"},
      {"id":2,"artistName":"Artist","trackName":"Song","albumName":"Invalid cue","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[02:04]Misaligned"}
    ]"#,
    );
    assert_eq!(
        candidates(&fixture, &q)
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [3, 8]
    );
    assert!(
        candidates(
            &fixture,
            &Query {
                duration_ms: 0,
                ..q
            }
        )
        .iter()
        .any(|row| row.id == 6)
    );
}

#[test]
fn fractional_track_duration_is_checked_before_candidate_rounding() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_900,
    };
    let version = |seconds: &str| {
        json(&format!(
            r#"{{"id":1,"artistName":"Artist","trackName":"Song","duration":{seconds},"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:10]Line"}}"#
        ))
    };
    assert!(read_candidate(&version("122.9"), &query).is_some());
    assert!(read_candidate(&version("118.9"), &query).is_some());
    assert!(read_candidate(&version("118.899"), &query).is_none());
    assert!(read_candidate(&version("122.901"), &query).is_none());
}

#[test]
fn automatic_and_explicit_version_rankings_use_the_unrounded_duration() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_400,
    };
    let record = |id, duration, words: &str| {
        json(&format!(
            r#"{{"id":{id},"artistName":"Artist","trackName":"Song","albumName":"Album","duration":{duration},"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:10]{words}"}}"#
        ))
    };
    let exact = record(2, 120.4, "Exact");
    let more_distant = record(1, 120.01, "More distant");
    for rows in [
        vec![exact.clone(), more_distant.clone()],
        vec![more_distant.clone(), exact.clone()],
    ] {
        let response = Json::Arr(rows);
        assert_eq!(read_search(&response, &query).unwrap().text, "[00:10]Exact");
        let choices = candidates(&response, &query);
        assert_eq!(choices[0].id, 2);
        assert_eq!(choices[0].duration_secs, choices[1].duration_secs);
    }

    let unknown = Query {
        duration_ms: 0,
        ..query
    };
    let response = Json::Arr(vec![exact, more_distant]);
    assert!(read_search(&response, &unknown).is_none());
    assert_eq!(candidates(&response, &unknown)[0].id, 1);
}

#[test]
fn m1_audit_global_lrc_offsets_govern_version_compatibility_and_deduplication() {
    let query = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_ms: 120_000,
    };
    let record = |id: u64, text: &str| {
        let mut row = json(
            r#"{"artistName":"Artist","trackName":"Song","albumName":"Album","duration":120,"instrumental":false,"plainLyrics":"Plain fallback","syncedLyrics":null}"#,
        );
        row.set("id", id.into());
        row.set("syncedLyrics", text.into());
        row
    };
    for (stamp, offset, permitted, at) in [
        ("02:00", 2000, true, 122_000),
        ("02:00", 2001, false, 122_001),
        ("02:03", -1000, true, 122_000),
        ("02:03", -999, false, 122_001),
    ] {
        for text in [
            format!("[offset:{offset}]\n[{stamp}]Words"),
            format!("[{stamp}]Words\n[offset:{offset}]"),
        ] {
            let row = record(1, &text);
            let candidate = read_candidate(&row, &query);
            assert_eq!(
                candidate.is_some(),
                permitted,
                "the shifted timeline governs compatibility: {text}"
            );
            if let Some(candidate) = candidate {
                assert_eq!(
                    crate::lyrics::parse(&candidate.words.text)[0].at_ms,
                    Some(at)
                );
            }
            let Found::Words(direct) = read_direct(&row, &query).unwrap() else {
                panic!("the matching record retains readable words");
            };
            assert_eq!(direct.synced, permitted, "{text}");
            assert_eq!(
                direct.text,
                if permitted {
                    text.as_str()
                } else {
                    "Plain fallback"
                }
            );
        }
    }
    let versions = Json::Arr(vec![
        record(1, "[offset:500]\n[00:01]Same timing"),
        record(2, "[00:01]Same timing\n[offset:500]"),
        record(3, "[00:02]Different timing"),
    ]);
    assert_eq!(
        candidates(&versions, &query)
            .iter()
            .map(|candidate| candidate.id)
            .collect::<Vec<_>>(),
        [1, 3],
        "moving global metadata cannot invent an additional lyrics version"
    );
}
