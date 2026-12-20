use super::*;
use crate::{
    model,
    user::{Play, Scrobble},
};
fn library() -> Catalog {
    let files = [
        ("/music/Alpha/01.flac", "First", "Alpha", "Example", "Rock"),
        ("/music/Alpha/02.flac", "Second", "Alpha", "Example", "Rock"),
        ("/music/Beta/01.flac", "Third", "Beta", "Other", "Jazz"),
    ]
    .into_iter()
    .map(|(path, title, album, artist, genre)| {
        model::tests::track(
            path,
            &[
                ("title", title),
                ("album", album),
                ("artist", artist),
                ("genre", genre),
            ],
            1000,
        )
    })
    .collect();
    model::build(files, vec!["/music".into()], 42, &[])
}
fn listen(catalog: &Catalog, owner: &str, id: u32, at: u64, ms: u64, completed: bool) -> Play {
    Play {
        owner: owner.into(),
        track: EntityRef::of(catalog, EntityKind::Track, id).unwrap(),
        at,
        ms_played: ms,
        position_ms: None,
        completed,
    }
}
#[test]
fn a_named_account_without_any_native_listens_has_measured_zero_today() {
    let catalog = library();
    let now = 1_796_208_000; // A fixed civil date; no wall-clock dependency.
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "other-owner", 0, now - 120, 90_000, true));
    let result = report(
        &catalog,
        &data,
        "new-owner",
        Some(now - 60),
        now,
        Options::default(),
    )
    .unwrap();
    assert_eq!(result["duration"]["recorded_native_ms"], 0);
    let days = result["daily"].as_array().unwrap();
    assert!(
        days.iter()
            .all(|day| day["native_ms"] == 0 && day["native_visits"] == 0)
    );
    assert!(days[..6].iter().all(|day| day["coverage"] == "not_started"));
    assert_eq!(
        days[6]["coverage"], "complete",
        "a known empty account must not acquire unknown listening"
    );
    assert_eq!(result["top_tracks"], json!([]));
}

#[test]
fn rankings_use_owner_counters_while_durations_and_completion_use_native_evidence() {
    let catalog = library();
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", 0, 10, 1000, true));
    data.record_play(listen(&catalog, "alice", 1, 20, 2000, true));
    data.record_scrobble(Scrobble {
        owner: "alice".into(),
        track: EntityRef::of(&catalog, EntityKind::Track, 0).unwrap(),
        at_ms: 30_000,
    })
    .unwrap();
    data.record_play(listen(&catalog, "bob", 2, 40, 90_000, true));
    let result = report(&catalog, &data, "alice", Some(1), 100, Options::default()).unwrap();
    assert_eq!(result["top_albums"][0]["title"], "Alpha");
    assert_eq!(result["top_albums"][0]["play_count"], 3);
    assert_eq!(result["top_tracks"][0]["play_count"], 2);
    assert_eq!(
        result["top_tracks"][0]["release"],
        result["top_albums"][0]["reference"]
    );
    assert!(result["top_artists"][0].get("release").is_none());
    assert_eq!(result["duration"]["recorded_native_ms"], 3000);
    assert_eq!(result["duration"]["since_account_creation_ms"], Value::Null);
    assert_eq!(result["completed_albums"].as_array().unwrap().len(), 1);
    assert_eq!(result["completed_albums"][0]["last_completed_track_at"], 20);
    assert_eq!(result["last_album"]["last_played_at"], 20);
    assert_eq!(result["personal_summary"]["unique_played_tracks"], 2);
    assert_eq!(result["top_genres"][0]["title"], "Rock");
    assert_eq!(
        result["top_genres"][0]["play_count"], 3,
        "repeated genre scopes must not multiply a track visit"
    );
    assert_eq!(result["coverage"]["retained_native_events"], 2);
    assert_eq!(result["coverage"]["retained_scrobbles"], 1);
    assert_eq!(result["external"]["radios"], json!([]));
}

#[test]
fn a_completion_proof_without_visits_counts_only_toward_album_completion() {
    let catalog = library();
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", 0, 10, 1000, false));
    let id = catalog.releases[1].track_ids[0];
    let file = catalog.file(catalog.track(id).unwrap().file_id).unwrap();
    data.listen_later
        .completed
        .push(crate::listen_later::Completion {
            owner: "alice".into(),
            reference: EntityRef::of(&catalog, EntityKind::Track, id)
                .unwrap()
                .to_token(),
            revision: format!("{}:{}:0:0", file.size, file.mtime),
            at: 30,
        });

    let answer = report(&catalog, &data, "alice", Some(1), 100, Options::default()).unwrap();
    assert_eq!(answer["completed_albums"].as_array().unwrap().len(), 1);
    assert_eq!(answer["completed_albums"][0]["title"], "Beta");
    assert_eq!(answer["completed_albums"][0]["last_completed_track_at"], 30);
    assert_eq!(answer["coverage"]["native_duration_complete"], true);
    assert_eq!(answer["duration"]["recorded_native_ms"], 1000);
    assert_eq!(answer["personal_summary"]["unique_played_tracks"], 1);
    assert_eq!(answer["personal_summary"]["unique_played_albums"], 1);
    assert_eq!(answer["personal_summary"]["unique_played_artists"], 1);

    data.listen_later.completed[0].at = 0;
    let answer = report(&catalog, &data, "alice", Some(1), 100, Options::default()).unwrap();
    assert_eq!(answer["completed_albums"][0]["title"], "Beta");
    assert_eq!(
        answer["completed_albums"][0]["last_completed_track_at"],
        Value::Null
    );
}

#[test]
fn sqlite_home_uses_only_owner_evidence_and_matches_the_complete_report() {
    let directory = crate::store_lock::test_support::Directory::new("sqlite_home");
    let data_dir = directory.path();
    let mut catalog = library();
    let first = catalog.releases[0].track_ids[0];
    let second = catalog.releases[0].track_ids[1];
    let unrelated = catalog.releases[1].track_ids[0];
    let artist = catalog.releases[0].album_artist_id.take().unwrap();
    // Exercise performing-credit attribution and a sparse, nonzero genre ID.
    catalog
        .credits
        .retain(|credit| credit.entity_kind != EntityKind::Track);
    catalog.credits.push(model::Credit {
        entity_kind: EntityKind::Track,
        entity_id: first,
        artist_id: artist,
        role: "main".into(),
        credited_as: None,
        attributes: Vec::new(),
        began: None,
        ended: None,
        order: None,
        source: "test".into(),
        source_id: None,
    });
    let genre = catalog.genres.last().unwrap().id;
    assert_ne!(genre, 0);
    catalog.genre_links = vec![model::GenreLink {
        entity_kind: EntityKind::Recording,
        entity_id: catalog.track(first).unwrap().recording_id,
        genre_id: genre,
    }];
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", first, 10, 1000, true));
    data.record_play(listen(&catalog, "bob", unrelated, 20, 2000, true));
    data.remember_played_file(catalog.file(catalog.track(first).unwrap().file_id).unwrap());
    data.annotations.push(crate::user::Annotation {
        owner: "alice".into(),
        target: EntityRef::of(&catalog, EntityKind::Release, 1).unwrap(),
        loved: true,
        ..Default::default()
    });
    crate::store::save_catalog_only(&catalog, &crate::store::catalog_path(data_dir)).unwrap();
    crate::store::sqlite::migrate(data_dir).unwrap();
    let reader = crate::store::sqlite::browse::Reader::open(&crate::store::catalog_path(data_dir))
        .unwrap()
        .unwrap();
    let expected = |catalog: &Catalog, data: &UserData| {
        report(catalog, data, "alice", Some(1), 100, Options::default()).unwrap()
    };
    let projected = reader
        .home_statistics_evidence(&data, "alice")
        .unwrap()
        .unwrap();
    assert_eq!(projected.tracks.len(), 1);
    assert_eq!(projected.releases.len(), 2);
    let answer = expected(&projected, &data);
    assert_eq!(answer, expected(&catalog, &data));
    assert_eq!(answer["top_genres"].as_array().unwrap().len(), 1);
    assert_eq!(answer["top_artists"].as_array().unwrap().len(), 1);
    assert_eq!(answer["completed_albums"], json!([]));
    assert_eq!(answer["personal_summary"]["favourite_albums"], 1);

    let file = catalog
        .file(catalog.track(second).unwrap().file_id)
        .unwrap();
    data.listen_later
        .completed
        .push(crate::listen_later::Completion {
            owner: "alice".into(),
            reference: EntityRef::of(&catalog, EntityKind::Track, second)
                .unwrap()
                .to_token(),
            revision: format!("{}:{}:0:0", file.size, file.mtime),
            at: 30,
        });
    let projected = reader
        .home_statistics_evidence(&data, "alice")
        .unwrap()
        .unwrap();
    let answer = expected(&projected, &data);
    assert_eq!(answer, expected(&catalog, &data));
    assert_eq!(answer["completed_albums"].as_array().unwrap().len(), 1);
    assert_eq!(answer["completed_albums"][0]["last_completed_track_at"], 30);

    let previous = data.track_identities[0].path.clone();
    let missing = "/moved/01.flac";
    data.track_identities[0].path = missing.into();
    for count in &mut data.counts {
        if count.track.key == previous {
            count.track.key = missing.into();
        }
    }
    assert!(
        reader
            .home_statistics_evidence(&data, "alice")
            .unwrap()
            .is_none()
    );
}
#[test]
fn legacy_counts_keep_unknown_duration_and_retention_does_not_invent_complete_days() {
    let catalog = library();
    let mut data = UserData::default();
    for index in 0..501 {
        data.record_play(listen(&catalog, "alice", 0, 7 * 86400 + index, 1000, false));
    }
    data.counts[0].native_count = None;
    data.counts[0].native_ms = None;
    let result = report(
        &catalog,
        &data,
        "alice",
        Some(1),
        8 * 86400,
        Options::default(),
    )
    .unwrap();
    assert_eq!(result["top_tracks"][0]["play_count"], 501);
    assert_eq!(result["duration"]["recorded_native_ms"], Value::Null);
    assert_eq!(result["duration"]["known_native_ms"], 500_000);
    assert_eq!(result["daily"][5]["coverage"], "partial");
    assert_eq!(result["daily"][6]["coverage"], "unknown");
    assert_eq!(result["daily"][4]["coverage"], "unknown");
}
#[test]
fn explicit_local_offset_changes_day_labels_and_boundaries_without_using_host_locale() {
    let catalog = library();
    let mut data = UserData::default();
    let now = 7 * 86400 + 1800;
    data.record_play(listen(&catalog, "alice", 0, 7 * 86400 + 900, 1000, true));
    for (offset, date) in [(-60, "1970-01-07"), (60, "1970-01-08")] {
        let options = Options {
            timezone_offset_minutes: offset,
            ..Options::default()
        };
        let result = report(&catalog, &data, "alice", Some(1), now, options).unwrap();
        assert_eq!(result["daily"].as_array().unwrap().len(), 7);
        assert_eq!(result["daily"][6]["date"], date);
        assert_eq!(result["daily"][6]["native_visits"], 1);
        assert_eq!(result["daily"][6]["coverage"], "complete");
    }
    assert!(
        report(
            &catalog,
            &data,
            "alice",
            None,
            now,
            Options {
                timezone_offset_minutes: 841,
                ..Options::default()
            }
        )
        .is_err()
    );
    assert!(
        report(
            &catalog,
            &data,
            "alice",
            None,
            now,
            Options {
                tracks_limit: 101,
                ..Options::default()
            }
        )
        .is_err()
    );
}
#[test]
fn owner_summary_favourites_remain_direct_and_owner_tags_are_distinct() {
    let catalog = library();
    let mut data = UserData::default();
    let artist = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let own = data.entry("alice", &artist, 1);
    own.loved = true;
    own.rating = Some(4);
    own.note = Some("A personal note".into());
    own.tags.insert("Evening".into());
    data.entry("bob", &artist, 1).tags.insert("Foreign".into());
    let result = report(&catalog, &data, "alice", Some(1), 100, Options::default()).unwrap();
    assert_eq!(result["personal_summary"]["favourite_albums"], 0);
    assert_eq!(result["personal_summary"]["favourite_artists"], 1);
    assert_eq!(result["personal_summary"]["favourites"], 1);
    assert_eq!(result["personal_summary"]["average_rating"], 4.0);
    assert_eq!(result["personal_summary"]["tags"], 1);
    assert_eq!(result["personal_summary"]["rated_items"], 1);
    assert_eq!(result["personal_summary"]["noted_items"], 1);
}

#[test]
fn personal_summary_uses_the_same_legacy_annotation_as_the_entity() {
    let catalog = library();
    let mut data = UserData::default();
    let album = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
    let current = data.entry("alice", &album, 1);
    current.rating = Some(2);
    let mut duplicate = current.clone();
    duplicate.loved = true;
    duplicate.rating = Some(5);
    duplicate.note = Some("Older note".into());
    duplicate.tags.insert("Older tag".into());
    data.annotations.push(duplicate);
    data.entry("bob", &album, 1).loved = true;

    let result = report(&catalog, &data, "alice", Some(1), 100, Options::default()).unwrap();
    let summary = &result["personal_summary"];
    assert_eq!(summary["favourite_albums"], 0);
    assert_eq!(summary["favourites"], 0);
    assert_eq!(summary["average_rating"], 2.0);
    assert_eq!(summary["rated_items"], 1);
    assert_eq!(summary["noted_items"], 0);
    assert_eq!(summary["tags"], 0);
}

#[test]
fn iana_civil_days_keep_the_short_and_long_dst_days_and_repeated_hour() {
    let catalog = library();
    for (day, now_text, events, hours) in [
        (
            "2026-03-29",
            "2026-03-29T12:00:00Z",
            ["2026-03-28T23:30:00Z", "2026-03-29T01:30:00Z"],
            23,
        ),
        (
            "2026-10-25",
            "2026-10-25T12:00:00Z",
            ["2026-10-25T00:30:00Z", "2026-10-25T01:30:00Z"],
            25,
        ),
    ] {
        let timestamp = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_second() as u64;
        let mut data = UserData::default();
        for at in events {
            data.record_play(listen(&catalog, "alice", 0, timestamp(at), 1000, true));
        }
        let options = Options {
            timezone: Some("Europe/Paris".into()),
            timezone_offset_minutes: -840,
            ..Options::default()
        };
        let result = report(
            &catalog,
            &data,
            "alice",
            Some(1),
            timestamp(now_text),
            options,
        )
        .unwrap();
        let today = &result["daily"][6];
        assert_eq!(today["date"], day);
        assert_eq!(
            today["end_at"].as_i64().unwrap() - today["start_at"].as_i64().unwrap(),
            hours * 3600
        );
        assert_eq!(today["native_visits"], 2);
        assert_eq!(today["native_ms"], 2000);
        assert_eq!(today["coverage"], "complete");
    }
    assert!(
        !Options {
            timezone: Some("missing/zone".into()),
            ..Options::default()
        }
        .valid()
    );
}

#[test]
fn completed_album_state_survives_retention_without_fabricating_a_completion_date() {
    let catalog = library();
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", 0, 10, 1000, true));
    data.record_play(listen(&catalog, "alice", 1, 20, 1000, true));
    data.plays.clear();
    let result = report(&catalog, &data, "alice", Some(1), 100, Options::default()).unwrap();
    assert_eq!(result["completed_albums"].as_array().unwrap().len(), 1);
    assert_eq!(
        result["completed_albums"][0]["last_completed_track_at"],
        Value::Null
    );
    assert_eq!(result["last_album"], Value::Null);
    assert_eq!(result["duration"]["recorded_native_ms"], 2000);
}

#[test]
fn requested_widget_maxima_and_equal_count_order_are_independent_of_counter_order() {
    let files = (0..120)
        .map(|index| {
            let title = format!("Example {index:03}");
            let artist = format!("Artist {index:03}");
            let genre = format!("Genre {index:03}");
            model::tests::track(
                &format!("/music/{index:03}/01.flac"),
                &[
                    ("title", title.as_str()),
                    ("album", title.as_str()),
                    ("artist", artist.as_str()),
                    ("genre", genre.as_str()),
                ],
                1000,
            )
        })
        .collect();
    let catalog = model::build(files, vec!["/music".into()], 1, &[]);
    let mut data = UserData::default();
    for track in &catalog.tracks {
        data.record_play(listen(
            &catalog,
            "alice",
            track.id,
            10 + u64::from(track.id),
            1000,
            false,
        ));
    }
    let options = Options {
        albums_limit: 100,
        tracks_limit: 10,
        artists_limit: 50,
        genres_limit: 20,
        ..Options::default()
    };
    let first = report(&catalog, &data, "alice", Some(1), 1000, options.clone()).unwrap();
    data.counts.reverse();
    let next = report(&catalog, &data, "alice", Some(1), 1000, options).unwrap();
    for (field, limit) in [
        ("top_albums", 100),
        ("top_tracks", 10),
        ("top_artists", 50),
        ("top_genres", 20),
    ] {
        assert_eq!(first[field].as_array().unwrap().len(), limit);
        assert_eq!(first[field], next[field]);
    }
    assert_eq!(first["top_albums"][0]["title"], "Example 000");
}

#[test]
fn undated_legacy_visits_never_certify_old_daily_windows_or_invent_last_album_dates() {
    let catalog = library();
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", 0, 0, 1000, true));
    data.record_play(listen(&catalog, "alice", 1, 0, 1000, true));
    for count in &mut data.counts {
        count.native_count = None;
        count.native_ms = None;
    }
    let result = report(
        &catalog,
        &data,
        "alice",
        Some(1),
        8 * 86400,
        Options::default(),
    )
    .unwrap();
    assert!(
        result["daily"]
            .as_array()
            .unwrap()
            .iter()
            .all(|day| day["coverage"] == "unknown")
    );
    assert_eq!(
        result["completed_albums"][0]["last_completed_track_at"],
        Value::Null
    );
    assert_eq!(result["last_album"], Value::Null);
}

#[test]
fn an_evicted_undated_legacy_visit_cannot_certify_a_later_empty_day() {
    let catalog = library();
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", 0, 0, 1000, false));
    for index in 0..500 {
        data.record_play(listen(&catalog, "alice", 0, 7 * 86400 + index, 1000, false));
    }
    assert!(data.plays.iter().all(|play| play.at > 0));
    // An old store has neither cumulative duration coverage nor collector markers.
    data.counts[0].native_count = None;
    data.counts[0].native_ms = None;
    data.native_coverage.clear();
    let result = report(
        &catalog,
        &data,
        "alice",
        Some(1),
        8 * 86400,
        Options::default(),
    )
    .unwrap();
    assert_eq!(result["daily"][6]["native_visits"], 0);
    assert_eq!(result["daily"][6]["coverage"], "unknown");
}

#[test]
fn latest_compilation_is_separate_and_all_rankings_admit_the_same_expanded_windows() {
    let mut catalog = library();
    let beta = catalog
        .releases
        .iter()
        .find(|row| row.title == "Beta")
        .unwrap()
        .id;
    catalog.releases[beta as usize].is_compilation = true;
    let mut data = UserData::default();
    data.record_play(listen(&catalog, "alice", 0, 10, 1000, false));
    let track = catalog.releases[beta as usize].track_ids[0];
    data.record_play(listen(&catalog, "alice", track, 20, 1000, false));
    for size in [5, 10, 25, 50, 100] {
        let result = report(
            &catalog,
            &data,
            "alice",
            Some(1),
            100,
            Options {
                albums_limit: size,
                tracks_limit: size,
                artists_limit: size,
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(result["last_album"]["title"], "Alpha");
        assert_eq!(result["last_compilation"]["title"], "Beta");
        assert_eq!(result["last_compilation"]["last_played_at"], 20);
    }
}
