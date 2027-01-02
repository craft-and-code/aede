use super::*;
#[path = "listen_later_test_support.rs"]
mod fixtures;

#[test]
fn an_edition_with_every_track_hidden_stays_selected_with_no_playable_tracks() {
    let (catalog, first, second, album) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &album, true, 1).unwrap();
    for reference in [&first, &second] {
        data.entry("owner", reference, 1).album_hidden = true;
    }
    let page = project(&catalog, &data, "owner");
    assert_eq!(page["items"][0]["reference"], album.to_token());
    assert_eq!(page["items"][0]["title"], "Example");
    assert_eq!(page["items"][0]["track_count"], 0);
    assert_eq!(page["items"][0]["available"], false);
    assert_eq!(page["artists"][0]["selected"], true);
    assert_eq!(page["artists"][0]["partial"], false);
}

#[test]
fn new_album_members_can_reuse_a_full_entrys_obsolete_coverage_slots() {
    let (mut catalog, first, second, album) = fixtures::library();
    let second_id = second.resolve(&catalog).unwrap();
    let album_id = album.resolve(&catalog).unwrap() as usize;
    catalog.releases[album_id]
        .track_ids
        .retain(|&id| id != second_id);
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &album, true, 1).unwrap();
    observe(&catalog, &mut data, "owner", &first, 2, &[[0, 500]], None);
    let saved = data.listen_later[0].tracks[0].clone();
    data.listen_later[0]
        .tracks
        .extend((1..MAX_ENTRY_TRACKS).map(|id| TrackCoverage {
            reference: format!("track:/old/removed-{id}.flac"),
            ..saved.clone()
        }));
    catalog.releases[album_id].track_ids.push(second_id);

    observe(
        &catalog,
        &mut data,
        "owner",
        &second,
        3,
        &[[0, 1000]],
        Some(1000),
    );
    let coverage = &data.listen_later[0].tracks;
    assert_eq!(coverage.len(), 2);
    assert_eq!(coverage[0], saved);
    assert_eq!(coverage[1].reference, second.to_token());
    assert!(complete(&coverage[1]));
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        4,
        &[[500, 1000]],
        Some(1000),
    );
    assert!(data.listen_later.is_empty());
}

#[test]
fn projection_appends_entries_in_insertion_order_even_with_equal_timestamps() {
    let catalog = fixtures::collection_library();
    let mut refs: Vec<_> = catalog
        .tracks
        .iter()
        .map(|track| EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap())
        .collect();
    refs.sort_by_key(|reference| std::cmp::Reverse(reference.to_token()));
    let mut data = UserData::default();
    for (target, stamp) in refs
        .iter()
        .zip([1_000_000_002, 1_000_000_001, 1_000_000_003])
    {
        set(&catalog, &mut data, "alice", target, true, stamp).unwrap();
    }
    let result = project(&catalog, &data, "alice");
    assert_eq!(result["order"], "insertion");
    assert_eq!(
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["reference"].as_str().unwrap())
            .collect::<Vec<_>>(),
        refs.iter()
            .take(3)
            .map(EntityRef::to_token)
            .collect::<Vec<_>>()
    );
}

#[test]
fn collection_groups_complete_eligible_editions_and_keeps_partial_tracks_explicit() {
    let catalog = fixtures::collection_library();
    let complete = catalog
        .releases
        .iter()
        .find(|row| row.title == "Complete")
        .unwrap();
    let partial = catalog
        .releases
        .iter()
        .find(|row| row.title == "Partial")
        .unwrap();
    let release = EntityRef::of(&catalog, EntityKind::Release, complete.id).unwrap();
    let track = |id| EntityRef::of(&catalog, EntityKind::Track, id).unwrap();
    let hidden = track(complete.track_ids[2]);
    let first = track(complete.track_ids[0]);
    let second = track(complete.track_ids[1]);
    let single = track(partial.track_ids[0]);
    let another = track(partial.track_ids[1]);
    let mut data = UserData::default();
    data.entry("alice", &hidden, 1).album_hidden = true;
    let matched = [
        complete.track_ids[0],
        complete.track_ids[1],
        partial.track_ids[0],
        partial.track_ids[1],
    ];
    set_collection(&catalog, &mut data, "alice", &matched, true, 2).unwrap();

    let refs = |data: &UserData| {
        data.listen_later
            .entries
            .iter()
            .map(|entry| entry.reference.as_str().to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        refs(&data),
        [release.to_token(), single.to_token(), another.to_token()]
            .into_iter()
            .collect()
    );
    let projected = project(&catalog, &data, "alice");
    let album = projected["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["reference"] == release.to_token())
        .unwrap();
    assert_eq!(album["track_count"], 2);
    for target in [&first, &second] {
        observe(
            &catalog,
            &mut data,
            "alice",
            target,
            3,
            &[[0, 1_000_000]],
            Some(1_000_000),
        );
    }
    assert_eq!(
        refs(&data),
        [single.to_token(), another.to_token()]
            .into_iter()
            .collect()
    );

    let matched = [
        complete.track_ids[0],
        complete.track_ids[1],
        complete.track_ids[2],
        partial.track_ids[0],
        partial.track_ids[1],
    ];
    set_collection(&catalog, &mut data, "alice", &matched, true, 4).unwrap();
    assert_eq!(
        refs(&data),
        [release.to_token(), single.to_token(), another.to_token()]
            .into_iter()
            .collect()
    );
    set_collection(&catalog, &mut data, "alice", &matched, false, 5).unwrap();
    assert!(data.listen_later.is_empty());

    set(&catalog, &mut data, "alice", &hidden, true, 6).unwrap();
    assert_eq!(refs(&data), [hidden.to_token()].into_iter().collect());
}

#[test]
fn collection_limit_counts_the_compacted_entries_not_the_album_tracks() {
    let catalog = fixtures::large_collection_album();
    let album = &catalog.releases[0];
    let mut data = UserData::default();
    set_collection(&catalog, &mut data, "alice", &album.track_ids, true, 1).unwrap();
    let item = &data.listen_later.entries[0];
    assert_eq!(data.listen_later.entries.len(), 1);
    assert!(item.reference.starts_with("release:"));
    assert_eq!(item.tracks.len(), 300);

    let saved = data.listen_later.clone();
    assert!(
        set_collection(
            &catalog,
            &mut data,
            "alice",
            &album.track_ids[..299],
            true,
            2
        )
        .is_err()
    );
    assert_eq!(data.listen_later, saved);
}

#[test]
fn repeated_portions_never_fill_a_gap_but_successive_sessions_can_finish_a_track() {
    let (catalog, first, _, _) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &first, true, 5_000_000_000).unwrap();
    for _ in 0..2 {
        observe(
            &catalog,
            &mut data,
            "owner",
            &first,
            6_000_000_000,
            &[[0, 500_000]],
            None,
        );
    }
    assert_eq!(data.listen_later[0].tracks[0].spans, vec![[0, 500_000]]);
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        7_000_000_000,
        &[[750_000, 1_000_000]],
        Some(1_000_000),
    );
    assert_eq!(data.listen_later.len(), 1);
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        8_000_000_000,
        &[[500_000, 750_000]],
        None,
    );
    assert!(data.listen_later.is_empty());
}
#[test]
fn albums_require_every_track_and_other_owners_or_pre_addition_visits_do_not_count() {
    let (catalog, first, second, album) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &album, true, 5_000_000_000).unwrap();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        4_000_000_000,
        &[[0, 1_000_000]],
        Some(1_000_000),
    );
    observe(
        &catalog,
        &mut data,
        "foreign",
        &first,
        6_000_000_000,
        &[[0, 1_000_000]],
        Some(1_000_000),
    );
    assert!(data.listen_later[0].tracks[0].spans.is_empty());
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        6_000_000_000,
        &[[0, 1_000_000]],
        Some(1_000_000),
    );
    assert_eq!(
        project(&catalog, &data, "owner")["items"][0]["completed_tracks"],
        1
    );
    observe(
        &catalog,
        &mut data,
        "owner",
        &second,
        7_000_000_000,
        &[[0, 1_000_000]],
        Some(1_000_000),
    );
    assert!(data.listen_later.is_empty());
}
#[test]
fn idempotent_additions_keep_progress_while_removal_and_readdition_start_fresh() {
    let (catalog, first, _, _) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &first, true, 5_000_000_000).unwrap();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        6_000_000_000,
        &[[0, 500_000]],
        None,
    );
    set(&catalog, &mut data, "owner", &first, true, 7_000_000_000).unwrap();
    assert_eq!(data.listen_later.len(), 1);
    assert!(!data.listen_later[0].tracks[0].spans.is_empty());
    set(&catalog, &mut data, "owner", &first, false, 8_000_000_000).unwrap();
    set(&catalog, &mut data, "owner", &first, true, 9_000_000_000).unwrap();
    assert!(data.listen_later[0].tracks[0].spans.is_empty());
}
#[test]
fn changed_source_bytes_retire_prior_coverage_and_exact_generation_survives_json() {
    let (mut catalog, first, _, _) = fixtures::library();
    let mut data = UserData::default();
    set(
        &catalog,
        &mut data,
        "owner",
        &first,
        true,
        1_800_000_000_123_456_789,
    )
    .unwrap();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        1_800_000_001_123_456_789,
        &[[0, 500_000]],
        None,
    );
    let json = crate::user::to_json(&data);
    let mut restored = crate::user::from_json(&json).unwrap();
    assert_eq!(restored.listen_later, data.listen_later);
    let id = first.resolve(&catalog).unwrap();
    let file = catalog.track(id).unwrap().file_id;
    catalog.files[file as usize].mtime += 1;
    observe(
        &catalog,
        &mut restored,
        "owner",
        &first,
        u64::MAX,
        &[[500_000, 1_000_000]],
        Some(1_000_000),
    );
    assert_eq!(restored.listen_later.len(), 1);
    assert_eq!(
        restored.listen_later[0].tracks[0].spans,
        vec![[500_000, 1_000_000]]
    );
}

#[test]
fn moving_cue_boundaries_retires_coverage_and_completion_for_the_previous_slice() {
    let (mut catalog, first, _, _) = fixtures::library();
    let id = first.resolve(&catalog).unwrap() as usize;
    let file = catalog.tracks[id].file_id as usize;
    let member = "cue-track-01";
    catalog.tracks[id].image_member = Some(member.into());
    catalog.files[file].data_image = Some(crate::data_image::Metadata {
        filesystem: crate::cue::FORMAT.into(),
        entries: vec![crate::data_image::Entry {
            chapter: None,
            path: member.into(),
            size: catalog.files[file].size,
            tags: Default::default(),
            cue: Some(crate::cue::Range {
                sheet: "disc.cue".into(),
                number: 1,
                start: 0,
                end: 44_100,
            }),
        }],
    });
    let target = EntityRef::of(&catalog, EntityKind::Track, id as Id).unwrap();
    let move_cue = |catalog: &mut Catalog| {
        let range = catalog.files[file].data_image.as_mut().unwrap().entries[0]
            .cue
            .as_mut()
            .unwrap();
        range.start += 588;
        range.end += 588;
    };
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &target, true, 1).unwrap();
    observe(
        &catalog,
        &mut data,
        "owner",
        &target,
        2,
        &[[0, 500_000]],
        None,
    );
    data.listen_later[0].tracks[0].limited = true;
    assert_eq!(
        project(&catalog, &data, "owner")["items"][0]["progress_limited"],
        true
    );

    move_cue(&mut catalog);
    assert_eq!(
        project(&catalog, &data, "owner")["items"][0]["progress_limited"],
        false
    );
    observe(
        &catalog,
        &mut data,
        "owner",
        &target,
        3,
        &[[500_000, 1_000_000]],
        Some(1_000_000),
    );
    assert_eq!(data.listen_later[0].tracks[0].spans, [[500_000, 1_000_000]]);
    observe(
        &catalog,
        &mut data,
        "owner",
        &target,
        4,
        &[[0, 500_000]],
        None,
    );
    assert!(data.listen_later.is_empty());
    assert!(completion_times(&catalog, &data, "owner").contains_key(&target));

    move_cue(&mut catalog);
    assert!(completion_times(&catalog, &data, "owner").is_empty());
}

#[test]
fn repeated_catalogue_links_do_not_prevent_album_selection_or_complete_a_label_badge() {
    let mut catalog = fixtures::collection_library();
    catalog.labels.push(crate::model::Label {
        id: 0,
        name: "Label".into(),
        key: "label".into(),
        ..Default::default()
    });
    catalog.releases[0].label_ids = vec![0, 0];
    catalog.releases[1].label_ids = vec![0];
    let first = catalog.releases[0].track_ids[0];
    catalog.releases[0].track_ids.push(first);
    let target = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &target, true, 1).unwrap();
    assert_eq!(data.listen_later[0].tracks.len(), 3);
    let totals = BTreeMap::from([(0, 2)]);
    for response in [
        project(&catalog, &data, "owner"),
        project_with_label_totals(&catalog, &data, "owner", &totals),
    ] {
        assert_eq!(response["labels"][0]["selected"], false);
        assert_eq!(response["labels"][0]["partial"], true);
    }
}
#[test]
fn artist_selection_uses_owned_discography_and_can_be_removed_atomically() {
    let (catalog, _, _, _) = fixtures::library();
    let artist = EntityRef::of(&catalog, EntityKind::Artist, catalog.artists[0].id).unwrap();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &artist, true, 1).unwrap();
    assert_eq!(data.listen_later.len(), 1);
    assert_eq!(
        project(&catalog, &data, "owner")["artists"][0]["selected"],
        true
    );
    set(&catalog, &mut data, "owner", &artist, false, 2).unwrap();
    assert!(data.listen_later.is_empty());
}

#[test]
fn legacy_edition_aliases_share_selection_and_artist_badges_with_the_current_reference() {
    let (catalog, first, _, album) = fixtures::library();
    let legacy = EntityRef::new(EntityKind::Release, format!("{}/Disc 1", album.key));
    assert_ne!(legacy, album);
    assert_eq!(legacy.resolve(&catalog), album.resolve(&catalog));
    let mut data = UserData::default();
    for owner in ["owner", "other"] {
        set(&catalog, &mut data, owner, &album, true, 1).unwrap();
    }
    observe(&catalog, &mut data, "owner", &first, 2, &[[0, 500]], None);

    // A personal store can retain the spelling used before the discs were grouped.
    data.listen_later[0].reference = legacy.to_token();
    let mut restored = crate::user::from_json(&crate::user::to_json(&data)).unwrap();
    let page = project(&catalog, &restored, "owner");
    assert_eq!(page["items"][0]["reference"], legacy.to_token());
    assert_eq!(page["artists"][0]["selected"], true);
    set(&catalog, &mut restored, "owner", &album, true, 3).unwrap();
    assert_eq!(restored.listen_later, data.listen_later);

    let unrelated = restored.listen_later[1].clone();
    let mut unavailable = restored.clone();
    set(
        &Catalog::default(),
        &mut unavailable,
        "owner",
        &legacy,
        false,
        4,
    )
    .unwrap();
    assert_eq!(unavailable.listen_later.entries, vec![unrelated.clone()]);
    set(&catalog, &mut restored, "owner", &album, false, 4).unwrap();
    assert_eq!(restored.listen_later.entries, vec![unrelated.clone()]);
    set(&catalog, &mut restored, "owner", &album, true, 5).unwrap();
    set(&catalog, &mut restored, "owner", &legacy, false, 6).unwrap();
    assert_eq!(restored.listen_later.entries, vec![unrelated]);
}

#[test]
fn fragment_limits_remain_explicit_and_complete_evidence_survives_private_roundtrips_and_reset() {
    let (catalog, first, _, _) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &first, true, 1).unwrap();
    let spans: Vec<_> = (0..65).map(|i| [i * 10, i * 10 + 1]).collect();
    observe(&catalog, &mut data, "owner", &first, 2, &spans, None);
    assert!(data.listen_later[0].tracks[0].limited);
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        2,
        &[[MAX_US, MAX_US + 1]],
        None,
    );
    assert_eq!(
        project(&catalog, &data, "owner")["items"][0]["progress_limited"],
        true
    );
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        2,
        &[[0, 1000]],
        Some(1000),
    );
    assert!(data.listen_later.is_empty());
    let mut restored = crate::user::from_json(&crate::user::to_json(&data)).unwrap();
    assert_eq!(completion_times(&catalog, &restored, "owner").len(), 1);
    assert!(completion_times(&catalog, &restored, "foreign").is_empty());
    restored.forget_history("owner");
    assert!(completion_times(&catalog, &restored, "owner").is_empty());
}

#[test]
fn newly_scanned_album_members_need_their_own_post_addition_evidence() {
    let (mut catalog, first, second, album) = fixtures::library();
    let second_id = second.resolve(&catalog).unwrap();
    let album_id = album.resolve(&catalog).unwrap();
    catalog.releases[album_id as usize]
        .track_ids
        .retain(|id| *id != second_id);
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &album, true, 1).unwrap();
    catalog.releases[album_id as usize]
        .track_ids
        .push(second_id);
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        2,
        &[[0, 1000]],
        Some(1000),
    );
    assert_eq!(data.listen_later.len(), 1);
    observe(
        &catalog,
        &mut data,
        "owner",
        &second,
        2,
        &[[0, 1000]],
        Some(1000),
    );
    assert!(data.listen_later.is_empty());
}

#[test]
fn a_track_removed_from_a_pending_edition_cannot_add_coverage_to_it() {
    let (mut catalog, first, second, album) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &album, true, 1).unwrap();
    observe(&catalog, &mut data, "owner", &first, 2, &[[0, 500]], None);
    let first_id = first.resolve(&catalog).unwrap();
    let album_id = album.resolve(&catalog).unwrap();
    catalog.releases[album_id as usize]
        .track_ids
        .retain(|id| *id != first_id);
    catalog.tracks[first_id as usize].release_id = None;

    let saved = data.listen_later.clone();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        3,
        &[[500, 1000]],
        Some(1000),
    );
    assert_eq!(data.listen_later, saved);
    assert!(completion_times(&catalog, &data, "owner").is_empty());
    assert_eq!(
        project(&catalog, &data, "owner")["items"][0]["track_count"],
        1
    );

    set(&catalog, &mut data, "owner", &first, true, 4).unwrap();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        5,
        &[[0, 1000]],
        Some(1000),
    );
    assert_eq!(data.listen_later.entries, saved.entries);
    assert!(completion_times(&catalog, &data, "owner").contains_key(&first));
    observe(
        &catalog,
        &mut data,
        "owner",
        &second,
        6,
        &[[0, 1000]],
        Some(1000),
    );
    assert!(data.listen_later.is_empty());
}

#[test]
fn artist_selection_includes_performing_collaborations_but_not_writing_only_albums() {
    use crate::model;
    let files = [
        (
            "/music/Own/01.flac",
            vec![
                ("album", "Own"),
                ("artist", "Example"),
                ("albumartist", "Example"),
            ],
        ),
        (
            "/music/Guest/01.flac",
            vec![
                ("album", "Guest"),
                ("artist", "Example"),
                ("albumartist", "Other"),
            ],
        ),
        (
            "/music/Written/01.flac",
            vec![
                ("album", "Written"),
                ("artist", "Other"),
                ("albumartist", "Other"),
                ("composer", "Example"),
            ],
        ),
    ]
    .into_iter()
    .map(|(path, tags)| model::tests::track(path, &tags, 1000))
    .collect();
    let catalog = model::build(files, vec!["/music".into()], 0, &[]);
    let artist = catalog.find_artist("Example").unwrap();
    let target = EntityRef::of(&catalog, EntityKind::Artist, artist.id).unwrap();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &target, true, 1).unwrap();
    let projection = project(&catalog, &data, "owner");
    let mut titles: Vec<_> = projection["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["title"].as_str().unwrap())
        .collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Guest", "Own"]);
    assert!(
        projection["artists"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["reference"] == target.to_token() && row["selected"] == true)
    );
}

#[test]
fn replaying_a_completed_album_track_does_not_redate_its_completion_proof() {
    let (catalog, first, _, album) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &album, true, 1).unwrap();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        2,
        &[[0, 1000]],
        Some(1000),
    );
    data.listen_later.completed[0].at = 1;
    observe(&catalog, &mut data, "owner", &first, 3, &[[0, 500]], None);
    assert_eq!(data.listen_later.completed[0].at, 1);
}

#[test]
fn a_full_proof_table_does_not_prevent_retiring_a_selection_or_saving_history() {
    let (catalog, first, _, _) = fixtures::library();
    let mut data = UserData::default();
    set(&catalog, &mut data, "owner", &first, true, 1).unwrap();
    data.listen_later.completed = (0..262_144)
        .map(|id| Completion {
            owner: "owner".into(),
            reference: format!("track:proof-{id}"),
            revision: "1:1:0:0".into(),
            at: 1,
        })
        .collect();
    observe(
        &catalog,
        &mut data,
        "owner",
        &first,
        2,
        &[[0, 1000]],
        Some(1000),
    );
    assert!(data.listen_later.is_empty());
    assert!(codec::validate(&data.listen_later).is_ok());
    assert_eq!(data.listen_later.completed.len(), 262_144);
    assert_eq!(data.listen_later.completed[0].reference, "track:proof-0");
}
