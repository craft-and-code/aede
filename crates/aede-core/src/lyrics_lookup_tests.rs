use super::*;
fn json(value: &str) -> Json {
    crate::json::parse(value).unwrap()
}
#[test]
fn search_refuses_other_recordings_and_prefers_the_matching_release() {
    let q = Query {
        artist: "Artist",
        title: "Song",
        album: "Album",
        duration_secs: 120,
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
        duration_secs: 120,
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
