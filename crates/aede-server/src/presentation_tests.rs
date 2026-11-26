use super::*;
use crate::test_support::sample_state;

#[tokio::test]
async fn queued_public_play_waits_for_preparation_capacity_without_changing_rows() {
    let state = sample_state();
    let reference = {
        let catalog = state.catalog.read().await;
        reference_of(catalog.as_ref().unwrap(), EntityKind::Release, 0).unwrap()
    };
    let capacity = state.playback_preparation_slots.available_permits();
    let held = state
        .playback_preparation_slots
        .clone()
        .acquire_many_owned(capacity.try_into().unwrap())
        .await
        .unwrap();
    let mut pending = Box::pin(playback_selection(
        State(state.clone()),
        Ok(Query(PlaybackQuery { reference })),
    ));
    std::future::poll_fn(|cx| {
        assert!(pending.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(held);
    assert!(
        !pending.await.unwrap().0["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        state.playback_preparation_slots.available_permits(),
        capacity
    );
}

#[test]
fn analysis_coverage_partitions_retained_results_and_pages_albums_without_running_jobs() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    for id in 1..4 {
        let mut f = c.files[0].clone();
        f.id = id;
        f.path = format!("/music/album/{id}.flac");
        c.files.push(f);
        let mut t = c.tracks[0].clone();
        t.id = id;
        t.file_id = id;
        c.tracks.push(t);
        c.releases[0].track_ids.push(id);
    }
    for id in 0..3 {
        let f = &c.files[id];
        c.analyses.push(aede_core::analysis::FileAnalysis {
            path: f.path.clone(),
            source: "flaccompagnon".into(),
            size_bytes: if id == 1 { f.size + 1 } else { f.size },
            modified_unix: f.mtime,
            error: (id == 2).then(|| "decoding failed".into()),
            ..Default::default()
        });
    }
    let rows = track_pages::render_rows(&c, &c.releases[0].track_ids, 0, 50, None).unwrap();
    assert_eq!(
        rows["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["analysis_current"].clone())
            .collect::<Vec<_>>(),
        vec![json!(true), json!(false), json!(false), json!(false)]
    );
    let result = analysis_coverage::page(&c, 0, 50, None).unwrap();
    for key in ["current", "stale", "failed", "missing"] {
        assert_eq!(result["items"][0][key], 1);
        assert_eq!(result["summary"][key], 1);
    }
    assert_eq!(result["items"][0]["tracks"], 4);
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, Some("not present")).unwrap()["total"],
        0
    );
    assert_eq!(
        analysis_coverage::page(&c, 1, 50, None).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn analysis_coverage_does_not_count_container_evidence_for_an_image_member() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.tracks[0].image_member = Some("AUDIO/track.flac".into());
    let file = &mut catalog.files[0];
    file.properties.codec = "flac".into();
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        size_bytes: file.size,
        modified_unix: file.mtime,
        md5_state: Some("Match".into()),
        ..Default::default()
    });
    let rows = analysis_coverage::page(&catalog, 0, 50, None).unwrap();
    assert_eq!(rows["summary"]["current"], 1);
    assert_eq!(rows["items"][0]["current"], 0);
    assert_eq!(rows["items"][0]["missing"], 1);
    assert_eq!(rows["items"][0]["integrity"]["unsupported"], 1);
    assert_eq!(rows["items"][0]["integrity"]["ok"], 0);
}
#[test]
fn presentation_preserves_compilations_and_contributor_only_artists() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.credits.push(aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "performer".into(),
        attributes: Vec::new(),
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    });
    catalog.releases[0].album_artist_id = None;
    catalog.releases[0].is_compilation = true;
    let album = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert!(album["artist"].is_null());
    assert!(album["artist_name"].is_null());
    assert_eq!(album["compilation"], true);
    assert!(
        album["contributors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r == &reference_of(&catalog, EntityKind::Artist, 0).unwrap())
    );
    let artist = artist_row(
        &catalog,
        &Sources::default(),
        &state.data_dir,
        &catalog.artists[0],
    )
    .unwrap();
    assert_eq!(artist["release_refs"].as_array().unwrap().len(), 1);
    assert_eq!(artist["principal_release_count"], 0);
    assert!(artist["country"].is_null());
    assert!(artist["biography_credit"].is_null());

    catalog.releases[0].album_artist_id = Some(0);
    let artist = artist_row(
        &catalog,
        &Sources::default(),
        &state.data_dir,
        &catalog.artists[0],
    )
    .unwrap();
    assert_eq!(artist["principal_release_count"], 1);
}
#[test]
fn presentation_indexes_every_local_tag_without_path_based_identity() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.files[0]
        .tags
        .insert("custom-field".into(), vec!["A rare description".into()]);
    let album = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(album["artist_name"], catalog.artists[0].name.as_str());
    assert!(
        album["search_fields"]
            .as_array()
            .unwrap()
            .contains(&Value::String("A rare description".into()))
    );
    assert!(!album["reference"].as_str().unwrap().starts_with('/'));
}
#[test]
fn presentation_pagination_is_bounded_and_rejects_unknown_parameters() {
    assert!(
        bounds(Ok(Query(Paging {
            offset: Some(0),
            limit: Some(201)
        })))
        .is_err()
    );
    assert!(serde_json::from_str::<Paging>(r#"{"path":"/private"}"#).is_err());
    assert_eq!(
        bounds(Ok(Query(Paging::default()))).unwrap(),
        (0, DEFAULT_LIMIT)
    );
}

#[tokio::test]
async fn personal_catalogue_pages_resolve_requested_references_without_listing_the_catalogue() {
    let state = sample_state();
    let (release, artist) = {
        let mut held = state.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        catalog.releases[0].folder = "/library/Edition | Archive".into();
        (
            reference_of(catalog, EntityKind::Release, catalog.releases[0].id).unwrap(),
            reference_of(catalog, EntityKind::Artist, catalog.artists[0].id).unwrap(),
        )
    };
    let query = |refs: Value| {
        Ok(Query(CataloguePaging {
            refs: Some(refs.to_string()),
            limit: Some(1),
            ..Default::default()
        }))
    };
    let AlbumPageResponse::Catalogue(page) = albums(
        State(state.clone()),
        query(json!(["release:missing", release, release])),
        Request::new(axum::body::Body::empty()),
    )
    .await
    .unwrap()
    .0
    else {
        panic!("expected an album catalogue page");
    };
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0]["reference"], release);
    let page = artists(State(state.clone()), query(json!([artist])))
        .await
        .unwrap()
        .0;
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0]["reference"], artist);
    assert!(
        albums(
            State(state),
            query(json!([artist])),
            Request::new(axum::body::Body::empty())
        )
        .await
        .is_err()
    );
}

#[test]
fn stale_cover_metadata_does_not_advertise_an_available_image() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.releases[0].folder = "/definitely-missing-phemios-library/album".into();
    catalog.releases[0].cover_path =
        Some("/definitely-missing-phemios-library/album/cover.jpg".into());
    let album = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(album["cover"], false);
}

#[test]
fn playback_selection_keeps_album_track_positions_and_rejects_wrong_reference_kinds() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.tracks[0].duration_ms = Some(178_321);
    let c = &catalog;
    let token = reference_of(c, EntityKind::Release, 0).unwrap();
    let rows = playback_rows(c, &token).unwrap();
    assert_eq!(rows.len(), c.releases[0].track_ids.len());
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row["number"], index + 1);
        assert_eq!(row["album_total"], rows.len());
        assert_eq!(row["release"], token);
        assert_eq!(
            row.get("duration_ms"),
            Some(&json!(
                c.track(c.releases[0].track_ids[index]).unwrap().duration_ms
            ))
        );
    }
    let single = playback_rows(c, &reference_of(c, EntityKind::Track, 0).unwrap()).unwrap();
    assert_eq!(single.len(), 1);
    assert_eq!(single[0]["number"], 1);
    assert_eq!(single[0]["release"], token);
    assert_eq!(
        single[0].get("duration_ms"),
        Some(&json!(c.tracks[0].duration_ms))
    );
    let mut detached = c.clone();
    detached.tracks[0].release_id = None;
    detached.tracks[0].duration_ms = None;
    let single = playback_rows(
        &detached,
        &reference_of(&detached, EntityKind::Track, 0).unwrap(),
    )
    .unwrap();
    assert!(single[0]["release"].is_null());
    assert_eq!(single[0].get("duration_ms"), Some(&Value::Null));
    assert_eq!(single[0]["album_total"], 1);
    assert!(playback_rows(c, &reference_of(c, EntityKind::Recording, 0).unwrap()).is_err());
}

#[test]
fn album_track_pages_preserve_four_discs_without_loading_analysis_payloads() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.tracks.clear();
    catalog.files.clear();
    catalog.releases[0].track_ids.clear();
    for id in 0..85 {
        let disc = id / 22 + 1;
        let mut track = aede_core::model::Track {
            id,
            file_id: id,
            release_id: Some(0),
            title: format!("Theme {}", id % 22 + 1),
            disc_no: Some(disc),
            track_no: Some(id % 22 + 1),
            ..Default::default()
        };
        if id == 84 {
            track.disc_no = None;
            track.track_no = None;
        }
        catalog.tracks.push(track);
        catalog.files.push(aede_core::model::AudioFile {
            id,
            path: format!("/music/edition/disc-{disc}/{id}.flac"),
            size: 1000,
            ..Default::default()
        });
        catalog.releases[0].track_ids.push(id);
    }
    let reference = reference_of(&catalog, EntityKind::Release, 0).unwrap();
    let first = track_pages::page(&catalog, &reference, 0, 40).unwrap();
    let second = track_pages::page(&catalog, &reference, 40, 200).unwrap();
    assert_eq!(first["total"], 85);
    assert_eq!(first["storage"]["total_bytes"], 85_000);
    assert_eq!(first["storage"], second["storage"]);
    assert!(
        first["storage"]["discs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["disc"] == 2 && row["bytes"] == 22_000)
    );
    assert_eq!(first["items"].as_array().unwrap().len(), 40);
    assert_eq!(second["items"].as_array().unwrap().len(), 45);
    assert_eq!(
        first["items"][0]["source_file"],
        json!({"id":0,"bytes":1000})
    );
    assert_eq!(
        second["items"][0]["source_file"],
        json!({"id":40,"bytes":1000})
    );
    assert_eq!(first["items"][22]["disc_no"], 2);
    assert_eq!(first["items"][22]["track_no"], 1);
    assert_eq!(first["items"][22]["album_position"], 23);
    assert_ne!(
        first["items"][0]["reference"],
        first["items"][22]["reference"]
    );
    assert!(first["items"][0].get("analyses").is_none());
    assert_eq!(first["items"][0]["analysis_available"], false);
    assert!(second["items"][44]["disc_no"].is_null());
    assert!(track_pages::page(&catalog, "artist:fictional", 0, 40).is_err());
    assert!(
        track_pages::page(&catalog, &reference, 85, 200).unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    catalog.tracks[1].file_id = 0;
    let shared = track_pages::page(&catalog, &reference, 0, 40).unwrap();
    assert_eq!(
        shared["items"][0]["source_file"],
        shared["items"][1]["source_file"]
    );
    assert_eq!(shared["storage"]["total_bytes"], 84_000);
}

#[test]
fn status_advertises_dynamic_collection_and_album_page_contracts() {
    crate::test_support::test_runtime().block_on(async {
        let response = crate::catalog::status(State(sample_state())).await;
        let value = serde_json::to_value(response.0).unwrap();
        assert_eq!(value["api_version"], 1);
        assert_eq!(value["catalog_storage"], "json");
        assert!(
            value["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "dynamic_browse_collections")
        );
        assert!(
            value["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "album_track_pages")
        );
        let state = sample_state();
        *state.sqlite_scan.write().await = Some(42);
        *state.catalog.write().await = None;
        let value =
            serde_json::to_value(crate::catalog::status(State(state.clone())).await.0).unwrap();
        assert_eq!(value["catalog_storage"], "sqlite");
        assert_eq!(value["catalog_loaded"], true);
        *state.sqlite_scan.write().await = None;
        let value = serde_json::to_value(crate::catalog::status(State(state)).await.0).unwrap();
        assert_eq!(value["catalog_storage"], "none");
        assert_eq!(value["catalog_loaded"], false);
    });
}

#[test]
fn complete_track_pages_search_tags_and_preserve_albumless_rows() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    c.files[0]
        .tags
        .insert("mood".into(), vec!["Électricité".into()]);
    c.tracks[0].release_id = None;
    let page = track_pages::listing(&c, None, 0, 50, Some("electricite"), None, None).unwrap();
    assert_eq!(page["total"], 1);
    assert!(page["items"][0]["release"].is_null());
    assert!(page["items"][0]["album_position"].is_null());
    assert!(page["items"][0].get("analyses").is_none());
    c.credits.push(aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "theremin".into(),
        source: "tags".into(),
        attributes: Vec::new(),
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source_id: None,
    });
    assert_eq!(
        track_pages::listing(&c, None, 0, 50, Some("theremin"), None, None).unwrap()["total"],
        1
    );
    c.credits[0].entity_kind = EntityKind::Release;
    assert_eq!(
        track_pages::listing(&c, None, 0, 50, Some("theremin"), None, None).unwrap()["total"],
        0
    );
    let empty =
        track_pages::listing(&c, None, 0, 50, Some("missing-metadata"), None, None).unwrap();
    assert_eq!(empty["total"], 0);
}
#[test]
fn coverage_sort_precedes_paging_and_preserves_stable_title_ties() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    let base = c.releases[0].clone();
    c.releases.clear();
    for (id, title, count) in [
        (0, "Z missing", 3),
        (1, "A complete", 0),
        (2, "B missing", 3),
    ] {
        let mut release = base.clone();
        release.id = id;
        release.title = title.into();
        release.key = title.into();
        release.track_ids = vec![0; count];
        c.releases.push(release);
    }
    use analysis_coverage::{Direction, SortColumn};
    let first =
        analysis_coverage::sorted_page(&c, 0, 1, None, SortColumn::Missing, Direction::Desc)
            .unwrap();
    assert_eq!(first["items"][0]["title"], "B missing");
    let next = analysis_coverage::sorted_page(&c, 1, 1, None, SortColumn::Missing, Direction::Desc)
        .unwrap();
    assert_eq!(next["items"][0]["title"], "Z missing");
    let asc = analysis_coverage::sorted_page(&c, 0, 1, None, SortColumn::Missing, Direction::Asc)
        .unwrap();
    assert_eq!(asc["items"][0]["title"], "A complete");
    let title =
        analysis_coverage::sorted_page(&c, 0, 1, None, SortColumn::Title, Direction::Desc).unwrap();
    assert_eq!(title["items"][0]["title"], "Z missing");
    assert_eq!(first["total"], 3);
    assert_eq!(first["summary"], asc["summary"]);
}
#[test]
fn coverage_sort_rejects_unknown_columns_and_directions() {
    assert!(
        serde_json::from_value::<analysis_coverage::Parameters>(json!({"sort":"unknown"})).is_err()
    );
    assert!(
        serde_json::from_value::<analysis_coverage::Parameters>(
            json!({"sort":"missing","direction":"sideways"})
        )
        .is_err()
    );
}

#[test]
fn label_playback_starts_with_oldest_album_and_preserves_disc_positions() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    c.labels = vec![aede_core::model::Label {
        id: 0,
        key: "test-label".into(),
        name: "Test Label".into(),
        ..Default::default()
    }];
    c.releases[0].label_ids = vec![0];
    c.releases[0].year = Some(2000);
    for id in 1..3 {
        let mut r = c.releases[0].clone();
        r.id = id;
        r.title = format!("Album {id}");
        r.folder = format!("/music/album{id}");
        r.year = Some(1990);
        r.track_ids = vec![id];
        if id == 2 {
            r.label_ids.clear();
        }
        c.releases.push(r);
        let mut t = c.tracks[0].clone();
        t.id = id;
        t.file_id = id;
        t.release_id = Some(id);
        c.tracks.push(t);
        let mut f = c.files[0].clone();
        f.id = id;
        f.path = format!("/music/album{id}/01.flac");
        c.files.push(f);
    }
    let mut second = c.tracks[1].clone();
    second.id = 3;
    second.file_id = 3;
    second.disc_no = Some(2);
    c.tracks.push(second);
    let mut file = c.files[1].clone();
    file.id = 3;
    file.path = "/music/album1/disc2/01.flac".into();
    c.files.push(file);
    c.releases[1].track_ids.push(3);
    let rows = playback_rows(&c, &reference_of(&c, EntityKind::Label, 0).unwrap()).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["album_total"], 2);
    assert_eq!(rows[1]["number"], 2);
    assert_eq!(rows[1]["album_total"], 2);
    assert_eq!(
        rows[0]["release"],
        reference_of(&c, EntityKind::Release, 1).unwrap()
    );
    assert_eq!(rows[0]["number"], 1);
    assert_eq!(
        rows[2]["release"],
        reference_of(&c, EntityKind::Release, 0).unwrap()
    );
}

#[test]
fn track_pages_expose_lyrics_presence_without_lyrics_payloads() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let page = track_pages::listing(&catalog, None, 0, 50, None, None, None).unwrap();
    assert_eq!(page["items"][0]["lyrics_available"], false);
    catalog.files[0]
        .tags
        .insert("lyrics".into(), vec!["original control words".into()]);
    let page = track_pages::listing(&catalog, None, 0, 50, None, None, None).unwrap();
    assert_eq!(page["items"][0]["lyrics_available"], true);
    assert!(page["items"][0].get("lyrics").is_none());
}

#[test]
fn coverage_integrity_distinguishes_md5_crc_absent_unverified_and_unsupported() {
    use aede_core::analysis::FileAnalysis;
    let state = crate::test_support::sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    let file = &mut c.files[0];
    file.properties.codec = "flac".into();
    let report = FileAnalysis {
        source: "flaccompagnon".into(),
        path: file.path.clone(),
        size_bytes: file.size,
        modified_unix: file.mtime,
        md5_state: Some("Match".into()),
        ..Default::default()
    };
    c.analyses = vec![report];
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["ok"],
        1
    );
    c.analyses[0].md5_state = Some("Mismatch".into());
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["ko"],
        1
    );
    c.analyses[0].md5_state = Some("NoSignature".into());
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["no_hash"],
        1
    );
    c.analyses.clear();
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["unchecked"],
        1
    );
    c.files[0].properties.codec = "mp3".into();
    assert_eq!(
        analysis_coverage::page(&c, 0, 50, None).unwrap()["items"][0]["integrity"]["unsupported"],
        1
    );
}

#[test]
fn presentation_distinguishes_present_and_missing_artist_logos() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let root = std::env::temp_dir().join(format!("aede-logo-presence-{}", std::process::id()));
    let folder = root.join("Artist");
    std::fs::create_dir_all(folder.join("Album")).unwrap();
    catalog.roots = vec![root.to_str().unwrap().into()];
    catalog.releases[0].folder = folder.join("Album").to_str().unwrap().into();
    let sources = Sources::default();
    let absent = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
    assert_eq!(absent["media"]["logo"], false);
    let path = folder.join(aede_core::coverart::image_name(Kind::Logo, "png", 0, 1));
    std::fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
    let present = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
    assert_eq!(present["media"]["logo"], true);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn album_projection_distinguishes_composers_from_performers_and_deduplicates_credits() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    c.credits.clear();
    let credit = aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "performer".into(),
        attributes: vec![],
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    };
    c.credits.push(credit.clone());
    assert_eq!(
        album_row(&c, &c.releases[0], &c.composers_by_release()).unwrap()["composers"],
        json!([])
    );
    let mut composer = credit;
    composer.role = "composer".into();
    c.credits.extend([composer.clone(), composer]);
    let expected = json!([{
        "reference": reference_of(&c, EntityKind::Artist, 0).unwrap(),
        "name": c.artists[0].name,
    }]);
    assert!(
        album_row(&c, &c.releases[0], &c.composers_by_release()).unwrap()["search_fields"]
            .as_array()
            .unwrap()
            .contains(&json!(c.artists[0].name))
    );
    assert_eq!(
        album_row(&c, &c.releases[0], &c.composers_by_release()).unwrap()["composers"],
        expected
    );
}

#[test]
fn composer_index_follows_recording_and_work_placements_without_performer_inference() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    let recording = c.tracks[0].recording_id;
    c.works = vec![aede_core::model::Work {
        id: 0,
        mbid: "55555555-5555-5555-5555-555555555555".into(),
        title: "Composition".into(),
        recording_ids: vec![recording],
        ..Default::default()
    }];
    c.recordings[recording as usize].work_ids.push(0);
    c.credits.clear();
    let mut credit = aede_core::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Work,
        entity_id: 0,
        role: "composer".into(),
        attributes: vec![],
        credited_as: None,
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    };
    for kind in [EntityKind::Work, EntityKind::Recording, EntityKind::Release] {
        credit.entity_kind = kind;
        credit.entity_id = if kind == EntityKind::Recording {
            recording
        } else {
            0
        };
        c.credits = vec![credit.clone()];
        assert_eq!(c.composers_by_release()[&0], BTreeSet::from([0]));
    }
    credit.role = "performer".into();
    c.credits = vec![credit];
    assert!(c.composers_by_release().is_empty());
}

#[test]
fn a_previous_artists_biography_is_not_shown_as_the_new_validated_identity() {
    let state = sample_state();
    let catalog = state.catalog.blocking_read().as_ref().unwrap().clone();
    let artist = &catalog.artists[0];
    let mut held = Sources::default();
    held.set(aede_core::sources::SourceRecord {
        key: artist.key.clone(),
        source: aede_core::sources::MUSICBRAINZ.into(),
        source_id: Some("11111111-1111-4111-8111-111111111111".into()),
        fetched_at: 2,
        confidence: aede_core::sources::Confidence::Identified,
        facts: Facts::Artist(aede_core::sources::ArtistFacts {
            wikidata: Some("https://www.wikidata.org/wiki/Q222".into()),
            ..Default::default()
        }),
    });
    held.set(aede_core::sources::SourceRecord {
        key: artist.key.clone(),
        source: aede_core::wikipedia::SOURCE.into(),
        source_id: Some("Q111".into()),
        fetched_at: 1,
        confidence: aede_core::sources::Confidence::Identified,
        facts: Facts::Artist(aede_core::sources::ArtistFacts {
            summary: Some(aede_core::sources::Prose {
                text: "Biography of another identity.".into(),
                url: "https://en.wikipedia.org/wiki/Previous_identity".into(),
                lang: "en".into(),
                licence: aede_core::wikipedia::LICENCE.into(),
            }),
            ..Default::default()
        }),
    });
    let before = held.clone();
    let row = artist_row(&catalog, &held, &state.data_dir, artist).unwrap();
    assert_eq!(row["biography"], "");
    assert!(row["biography_credit"].is_null());
    assert_eq!(held, before);
}

#[test]
fn album_presentation_retains_distinct_source_formats_without_filling_unknown_precision() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    catalog.files[0].properties.codec = "flac".into();
    catalog.files[0].properties.container = "flac".into();
    catalog.files[0].properties.sample_rate = Some(44_100);
    catalog.files[0].properties.bit_depth = Some(16);
    for (id, rate, depth) in [
        (1, Some(44_100), Some(16)),
        (2, Some(96_000), Some(24)),
        (3, None, None),
    ] {
        let mut file = catalog.files[0].clone();
        file.id = id;
        file.properties.sample_rate = rate;
        file.properties.bit_depth = depth;
        catalog.files.push(file);
        let mut track = catalog.tracks[0].clone();
        track.id = id;
        track.file_id = id;
        catalog.tracks.push(track);
        catalog.releases[0].track_ids.push(id);
    }
    let row = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(
        row["audio_formats"],
        json!([
            {"container":"flac","codec":"flac","sample_rate":null,"bit_depth":null},
            {"container":"flac","codec":"flac","sample_rate":44100,"bit_depth":16},
            {"container":"flac","codec":"flac","sample_rate":96000,"bit_depth":24}
        ])
    );
}

#[test]
fn album_presentation_exposes_the_shared_present_disc_count() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mut track = catalog.tracks[0].clone();
    track.id = catalog.tracks.len() as Id;
    track.disc_no = Some(3);
    catalog.releases[0].track_ids.push(track.id);
    catalog.tracks.push(track);
    let row = album_row(
        &catalog,
        &catalog.releases[0],
        &catalog.composers_by_release(),
    )
    .unwrap();
    assert_eq!(row["disc_count"], json!(2));
}

#[tokio::test]
async fn album_pages_expose_owned_local_publication_types_without_fetching_metadata() {
    let state = sample_state();
    {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.files[0]
            .tags
            .insert("releasetype".into(), vec!["EP".into()]);
        catalog.releases[0].year = Some(2004);
        catalog.releases[0].date = Some("2004-11-18".to_owned());
    }
    let AlbumPageResponse::Catalogue(page) = albums(
        State(state),
        Ok(Query(CataloguePaging::default())),
        Request::new(axum::body::Body::empty()),
    )
    .await
    .unwrap()
    .0
    else {
        panic!("expected an album catalogue page");
    };
    assert_eq!(page.items[0]["release_category"], json!("ep"));
    assert_eq!(page.items[0]["release_date"], json!("2004-11-18"));
}

#[test]
fn artist_track_pages_keep_exact_credits_and_original_album_positions() {
    let state = sample_state();
    let mut c = state.catalog.blocking_read().clone().unwrap();
    for id in 1..3 {
        let mut track = c.tracks[0].clone();
        track.id = id;
        c.tracks.push(track);
        c.releases[0].track_ids.push(id);
    }
    c.credits.clear();
    for (entity_kind, entity_id, role) in [
        (EntityKind::Track, 1, "performer"),
        (EntityKind::Track, 1, "composer"),
        (EntityKind::Release, 0, "main"),
    ] {
        c.credits.push(aede_core::model::Credit {
            artist_id: 0,
            entity_kind,
            entity_id,
            role: role.into(),
            source: "tags".into(),
            attributes: Vec::new(),
            credited_as: None,
            began: None,
            ended: None,
            order: None,
            source_id: None,
        });
    }
    let album = reference_of(&c, EntityKind::Release, 0).unwrap();
    let artist = reference_of(&c, EntityKind::Artist, 0).unwrap();
    let result = track_pages::listing(&c, Some(&album), 0, 50, None, Some(&artist), None).unwrap();
    assert_eq!(result["total"], 1);
    assert_eq!(
        result["items"][0]["reference"],
        reference_of(&c, EntityKind::Track, 1).unwrap()
    );
    assert_eq!(result["items"][0]["album_position"], 2);
    assert_eq!(
        track_pages::listing(&c, Some(&album), 1, 50, None, Some(&artist), None).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        track_pages::listing(
            &c,
            Some(&album),
            0,
            50,
            Some("no matching title"),
            Some(&artist),
            None,
        )
        .unwrap()["total"],
        0
    );
    assert!(track_pages::listing(&c, Some(&album), 0, 50, None, Some(&album), None).is_err());
    assert!(
        track_pages::listing(&c, Some(&album), 0, 50, None, Some("artist:absent"), None).is_err()
    );
}

#[test]
fn artist_activity_keeps_explicit_false_unknown_and_trusted_identity_distinct() {
    let state = sample_state();
    let mut catalog = state.catalog.blocking_read().clone().unwrap();
    let mut sources = Sources::default();
    let id = "11111111-1111-4111-8111-111111111111";
    catalog.artists[0].mbid = Some(id.into());
    for active in [Some(true), Some(false), None] {
        sources.set(aede_core::sources::SourceRecord {
            key: catalog.artists[0].key.clone(),
            source: aede_core::sources::MUSICBRAINZ.into(),
            source_id: Some(id.into()),
            fetched_at: 123,
            confidence: aede_core::sources::Confidence::Identified,
            facts: Facts::Artist(aede_core::sources::ArtistFacts {
                active,
                began: Some("1987-03".into()),
                ended: active.is_none().then(|| "1999".into()),
                homepage: Some("https://example.org/".into()),
                kind: Some("Group".into()),
                ..Default::default()
            }),
        });
        let row = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
        assert_eq!(row["activity"]["active"], json!(active));
        assert_eq!(row["activity"]["kind"], "Group");
        assert_eq!(row["activity"]["began"], "1987-03");
        assert_eq!(
            row["activity"]["ended"],
            json!(active.is_none().then_some("1999"))
        );
        assert_eq!(row["activity"]["homepage"], "https://example.org/");
        assert_eq!(row["activity"]["source"], "musicbrainz");
        assert_eq!(row["activity"]["source_id"], id);
    }
    catalog.artists[0].mbid = Some("22222222-2222-4222-8222-222222222222".into());
    let row = artist_row(&catalog, &sources, &state.data_dir, &catalog.artists[0]).unwrap();
    assert!(row["activity"].is_null());
    assert!(
        artist_row(
            &catalog,
            &Sources::default(),
            &state.data_dir,
            &catalog.artists[0]
        )
        .unwrap()["activity"]
            .is_null()
    );
}

#[tokio::test]
async fn indexed_album_genres_include_associated_editions_and_count_all_pages() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server};
    use aede_core::{model::ScannedFile, tags::RawTags};

    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let files = (0..15)
        .map(|i| {
            let title = format!("Album {i:02}");
            let (artist, album_artist, genre) = match i {
                0 => ("Rock artist", "Rock artist", "Rock"),
                1..=9 => ("Rock artist", "Rock artist", ""),
                10 => ("Rock artist", "Guest host", ""),
                11 => ("Guest host", "Guest host", ""),
                12 => ("Compilation guest", "", "Jazz"),
                13 => ("Metal artist", "Metal artist", "Metal"),
                _ => ("Unclassified", "Unclassified", ""),
            };
            let mut tags = RawTags::default();
            tags.insert("title", "Track");
            tags.insert("album", &title);
            tags.insert("artist", artist);
            if !album_artist.is_empty() {
                tags.insert("albumartist", album_artist);
            } else {
                tags.insert("compilation", "1");
            }
            if !genre.is_empty() {
                tags.insert("genre", genre);
            }
            ScannedFile {
                path: format!("/music/{title}/Track.flac"),
                size: 100,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    store::save_catalog_only(&catalog, &path).unwrap();
    let mut known = crate::runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    let (address, server) = start_server(state.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let read = |route: &str| {
            let (status, value, _) = http(address, "GET", route, Some(&token), "");
            assert_eq!(status, 200, "{route}: {value}");
            value
        };
        let facets = read("/api/v1/presentation/facets?kind=album_genres");
        assert_eq!(
            facets["items"],
            json!([{"key":"Jazz"},{"key":"Metal"},{"key":"Rock"}])
        );
        let revision = &facets["catalog_revision"];
        let selected = |genres: Value, extra: &str| {
            let genres = encoded(&genres.to_string());
            read(&format!(
                "/api/v1/presentation/albums?view=genres&genres={genres}{extra}"
            ))
        };
        let first = selected(json!(["Rock"]), "&sort=name&limit=8");
        assert_eq!(first["total"], 11);
        assert_eq!(first["items"].as_array().unwrap().len(), 8);
        let second = selected(json!(["Rock"]), "&sort=name&limit=8&offset=8");
        assert_eq!(second["total"], first["total"]);
        assert_eq!(&second["catalog_revision"], revision);
        assert_eq!(second["items"][2]["title"], "Album 10");
        assert_eq!(selected(json!(["Rock", "Jazz", "Metal"]), "")["total"], 13);
        assert_eq!(
            selected(json!(["Jazz"]), "")["items"][0]["title"],
            "Album 12"
        );
        assert_eq!(selected(json!(["Rock"]), "&q=album+10")["total"], 1);
        assert_eq!(selected(json!([]), "")["total"], 15);
        assert!(
            read("/api/v1/status")["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!("catalogue_album_genres_v1"))
        );
    })
    .await
    .unwrap();
    assert!(state.catalog.read().await.is_none());
    server.abort();
}

#[tokio::test]
async fn sqlite_alphabet_jumps_use_complete_filtered_order_in_both_directions() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::start_server;
    use aede_core::{
        model::ScannedFile,
        sources::{self, ArtistFacts, Confidence, SourceRecord},
        tags::RawTags,
    };

    let fixture = Fixture::new();
    let state = &fixture.0;
    let path = store::catalog_path(&state.data_dir);
    let files = [
        ("1984", "1984", "Ancient", "2000"),
        ("The Echo", "The Écho", "Zoé", "2000"),
        ("Zephyr", "Zephyr", "Zoé", "2000"),
        ("Язык", "Язык", "Язык", "2000"),
        ("...Zeppelin", "Absent", "Ancient", "2010"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (album, artist, composer, date))| {
        let mut tags = RawTags::default();
        tags.insert("title", "Track");
        tags.insert("album", album);
        tags.insert("artist", artist);
        tags.insert("albumartist", artist);
        tags.insert("composer", composer);
        tags.insert("date", date);
        ScannedFile {
            path: format!("/music/{i}/Track.flac"),
            size: 100,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    })
    .collect();
    let mut catalog = aede_core::model::build(files, vec!["/music".into()], 42, &[]);
    catalog.file_added_at.clear();
    for (i, file) in catalog.files.iter().enumerate().skip(1) {
        catalog
            .file_added_at
            .insert(file.path.clone(), 100 + i as u64);
    }
    store::save_catalog_only(&catalog, &path).unwrap();
    let mut known = crate::runtime::storage_stamp(&path);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&path, state, &mut known, &mut None).await;
    let (address, server) = start_server(state.clone()).await;
    let data_dir = state.data_dir.clone();
    let resident = state.catalog.clone();
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        let read = |route: &str| {
            let (status, value, _) = http(address, "GET", route, Some(&token), "");
            assert_eq!(status, 200, "{route}: {value}");
            value
        };
        let base = "/api/v1/presentation/albums?sort=name&limit=1&year_min=2000&year_max=2000";
        let added = "/api/v1/presentation/albums?sort=added&order=desc&limit=1";
        assert_eq!(read(added)["items"][0]["title"], "...Zeppelin");
        assert_eq!(read(&format!("{added}&offset=1"))["items"][0]["title"], "Язык");
        assert_eq!(read(&format!("{added}&offset=4"))["items"][0]["title"], "1984");
        assert_eq!(read(&format!("{added}&added_min=0&added_max=103"))["items"][0]["title"], "Язык");
        assert_eq!(read(&format!("{added}&added_min=0&added_max=103"))["total"], 3);
        assert!(read("/api/v1/status")["capabilities"].as_array().unwrap().iter().any(|value| value == "catalogue_added_order_v1"));
        let (status, _, _) = http(address, "GET", "/api/v1/presentation/artists?sort=added", Some(&token), "");
        assert_eq!(status, 400);
        let picker = "/api/v1/presentation/albums?sort=picker&limit=1";
        assert_eq!(read(picker)["items"][0]["title"], "...Zeppelin");
        assert_eq!(read(&format!("{picker}&offset=1"))["items"][0]["title"], "1984");
        let named = "/api/v1/presentation/albums?sort=name&limit=1";
        let punctuated = read(&format!("{named}&alphabet=true"));
        assert_eq!(punctuated["items"][0]["title"], "...Zeppelin");
        assert_eq!(punctuated["items"][0]["browse_initial"], "#");
        assert_eq!(punctuated["alphabet"][0], json!({"letter":"#","offset":0,"count":3}));
        assert_eq!(read(&format!("{named}&offset=1"))["items"][0]["title"], "1984");
        assert_eq!(
            read(&format!("{named}&order=desc&offset=4"))["items"][0]["title"],
            "...Zeppelin"
        );
        assert_eq!(
            read(&format!("{named}&q=Zeppelin&initial_min=0&initial_max=0"))["total"],
            1
        );
        let ancient = read(&format!("{named}&view=composers"));
        assert_eq!(ancient["items"][0]["title"], "...Zeppelin");
        assert_eq!(ancient["items"][0]["browse_initial"], "A");
        let first = read(&format!("{base}&alphabet=true"));
        let histogram = read(&format!("{base}&initial_min=5&initial_max=5&histogram=true"));
        assert_eq!(histogram["total"], 1);
        assert_eq!(histogram["histogram"]["years"], json!([{"value":2000,"count":1}]));
        assert_eq!(
            histogram["histogram"]["alphabet"],
            json!([{"value":0,"count":2},{"value":5,"count":1},{"value":26,"count":1}])
        );
        let histogram = read("/api/v1/presentation/artists?view=artists&sort=name&limit=1&year_min=2010&year_max=2010&histogram=true");
        assert_eq!(histogram["histogram"]["years"], json!([{"value":2000,"count":4},{"value":2010,"count":1}]));
        assert_eq!(histogram["histogram"]["alphabet"], json!([{"value":1,"count":1}]));
        assert_eq!(first["total"], 4);
        assert_eq!(first["items"][0]["browse_initial"], "#");
        assert_eq!(
            first["alphabet"],
            json!([
                {"letter":"#","offset":0,"count":2},
                {"letter":"E","offset":1,"count":1},
                {"letter":"Z","offset":2,"count":1},
            ])
        );
        let echo = read(&format!("{base}&offset=1"));
        assert_eq!(echo["catalog_revision"], first["catalog_revision"]);
        assert_eq!(echo["items"][0]["browse_initial"], "E");
        assert_eq!(echo["items"][0]["browse_sort_name"], "echo");
        assert!(echo.get("alphabet").is_none());
        let reverse = read(&format!("{base}&order=desc&alphabet=true"));
        assert_eq!(
            reverse["alphabet"],
            json!([
                {"letter":"#","offset":0,"count":2},
                {"letter":"E","offset":2,"count":1},
                {"letter":"Z","offset":1,"count":1},
            ])
        );
        assert_eq!(
            read(&format!("{base}&q=zen&alphabet=true"))["alphabet"],
            json!([])
        );
        let composers = read(&format!("{base}&view=composers&alphabet=true&offset=1"));
        assert_eq!(
            composers["alphabet"],
            json!([
                {"letter":"#","offset":3,"count":1},
                {"letter":"A","offset":0,"count":1},
                {"letter":"Z","offset":1,"count":2},
            ])
        );
        assert_eq!(composers["items"][0]["browse_initial"], "Z");
        assert_eq!(composers["items"][0]["browse_sort_name"], "zoe");
        assert_eq!(composers["items"][0]["browse_sort_title"], "echo");
        let artists = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&offset=1",
        );
        assert_eq!(artists["total"], 5);
        assert_eq!(
            artists["alphabet"][2],
            json!({"letter":"E","offset":2,"count":1})
        );
        assert_eq!(artists["items"][0]["browse_initial"], "A");
        let artist = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&offset=2",
        );
        let artist = &artist["items"][0];
        let key = EntityRef::parse_token(artist["reference"].as_str().unwrap())
            .unwrap()
            .key;
        let mut sources = Sources::default();
        sources.set(SourceRecord {
            key,
            source: sources::ARTIST_DISPLAY.into(),
            source_id: None,
            fetched_at: 42,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                sort_name: Some("The Zêzè".into()),
                ..Default::default()
            }),
        });
        sources::save(&sources, &sources::sources_path(&data_dir)).unwrap();
        let updated = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&limit=1&offset=3",
        );
        assert_eq!(
            updated["alphabet"][2],
            json!({"letter":"Z","offset":2,"count":2})
        );
        assert_eq!(updated["items"][0]["browse_sort_name"], "zeze");
        assert_eq!(updated["items"][0]["browse_initial"], "Z");
        assert_eq!(updated["items"][0]["reference"], artist["reference"]);
        let filtered = read(
            "/api/v1/presentation/artists?view=artists&sort=name&alphabet=true&initial_min=26&initial_max=26&q=zeze",
        );
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["items"][0]["reference"], artist["reference"]);
        assert_eq!(
            http(
                address,
                "GET",
                "/api/v1/presentation/albums?alphabet=true",
                Some(&token),
                ""
            )
            .0,
            400
        );
        assert!(
            read("/api/v1/status")["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!("catalogue_alphabet_v1"))
        );
        // The indexed browse routes above never load the full graph. Coverage may load it.
        assert!(resident.blocking_read().is_none());
        for (direction, order) in [("asc", "asc"), ("desc", "desc")] {
            for offset in 0..5 {
                let picker = read(&format!("{picker}&order={order}&offset={offset}"));
                let analysis = read(&format!(
                    "/api/v1/presentation/analysis?sort=title&direction={direction}&limit=1&offset={offset}"
                ));
                assert_eq!(analysis["items"][0]["reference"], picker["items"][0]["reference"]);
            }
        }
    })
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn running_server_switches_to_sqlite_and_waits_for_a_matching_catalog_revision() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::start_server;
    use tower::ServiceExt;

    let fixture = Fixture::new();
    let state = &fixture.0;
    let old_path = store::catalog_path(&state.data_dir);
    let folder = state.data_dir.join("Édition | Archive");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("cover.png");
    std::fs::write(
        &cover,
        include_bytes!("../../aede-core/tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    {
        let mut guard = state.catalog.write().await;
        let catalog = guard.as_mut().unwrap();
        catalog.releases[0].folder = folder.to_string_lossy().into_owned();
        catalog.releases[0].cover_path = Some(cover.to_string_lossy().into_owned());
        catalog
            .file_added_at
            .insert(catalog.files[0].path.clone(), 55);
        store::save_catalog_only(catalog, &old_path).unwrap();
    }
    let mut known = crate::runtime::storage_stamp(&old_path);
    let mut failure = None;
    let (address, server) = start_server(state.clone()).await;
    let token = tokio::task::spawn_blocking(move || login(address, "alice"))
        .await
        .unwrap();
    let read = async |path: String| {
        let token = token.clone();
        tokio::task::spawn_blocking(move || http(address, "GET", &path, Some(&token), ""))
            .await
            .unwrap()
    };
    const TRACKS: &str = "/api/v1/presentation/tracks?limit=1";
    let (status, legacy, _) = read(TRACKS.into()).await;
    assert_eq!(status, 200);
    assert!(legacy.get("tracks_on_demand").is_none());
    let routes = [
        "/api/v1/presentation/artists?limit=1",
        "/api/v1/presentation/albums?limit=1",
        "/api/v1/labels?limit=1",
    ];
    let mut baselines = Vec::new();
    for route in routes {
        let (status, page, _) = read(route.into()).await;
        assert_eq!(status, 200, "{page}");
        baselines.push(page);
    }

    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        assert!(store::sqlite::migrate(&state.data_dir).unwrap());
    }
    crate::runtime::refresh_catalog(&old_path, state, &mut known, &mut failure).await;
    let (status, indexed, _) = read(TRACKS.into()).await;
    assert_eq!(status, 200, "{indexed}");
    assert_eq!(indexed["tracks_on_demand"], true);
    assert_eq!(indexed["items"], legacy["items"]);
    assert_eq!(indexed["total"], legacy["total"]);
    let (status, summary, _) = read("/api/v1/library".into()).await;
    assert_eq!(status, 200, "{summary}");
    assert_eq!(
        summary["indexed_catalogue_revision"],
        indexed["tracks_revision"]
    );
    let release = legacy["items"][0]["release"].as_str().unwrap();
    {
        let _graph_writer = state.catalog.write().await;
        let route = format!(
            "/api/v1/artwork?kind=cover&ref={}",
            crate::test_support::encoded(release)
        );
        let request = Request::builder()
            .uri(route)
            .header(header::HOST, address.to_string())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(axum::body::Body::empty())
            .unwrap();
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            crate::router(state.clone(), address).oneshot(request),
        )
        .await
        .expect("indexed artwork must finish without waiting for the graph lock")
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    let filter = crate::test_support::encoded(
        r#"{"mode":"alphabet","years":[1900,2100],"alphabet":[0,0],"includeUnknownYear":true,"query":"","view":"tracks"}"#,
    );
    let (status, filtered, _) = read(format!("{TRACKS}&browse={filter}&histogram=true")).await;
    assert_eq!(status, 200, "{filtered}");
    assert_eq!(filtered["total"], 0);
    assert_eq!(
        filtered["histogram"]["alphabet"],
        json!([{"value":8,"count":1}])
    );
    assert_eq!(filtered["tracks_revision"], indexed["tracks_revision"]);
    let route = format!("{TRACKS}&ref={}", crate::test_support::encoded(release));
    let (status, album_tracks, _) = read(route).await;
    assert_eq!(status, 200, "{album_tracks}");
    assert_eq!(album_tracks["items"], indexed["items"]);
    assert!(album_tracks.get("storage").is_some());
    let (status, booklets, _) = read(format!(
        "/api/v1/booklets?ref={}",
        crate::test_support::encoded(release)
    ))
    .await;
    assert_eq!(status, 200, "{booklets}");
    assert!(booklets["items"].is_array());
    let track = crate::test_support::encoded(indexed["items"][0]["reference"].as_str().unwrap());
    let (status, lyrics, _) = read(format!("/api/v1/lyrics?track={track}")).await;
    assert_eq!(status, 409, "{lyrics}");
    assert_eq!(lyrics["error"]["code"], "source_changed");
    let (status, waveform, _) = read(format!("/api/v1/waveform?ref={track}")).await;
    assert_eq!(status, 409, "{waveform}");
    assert_eq!(waveform["error"]["code"], "waveform_unavailable");
    let greeting = json!({"text":"AC/DC recorded \"Hells Bells\"."}).to_string();
    let biography_token = token.clone();
    let (status, mentions, _) = tokio::task::spawn_blocking(move || {
        http(
            address,
            "POST",
            "/api/v1/presentation/biography-links",
            Some(&biography_token),
            &greeting,
        )
    })
    .await
    .unwrap();
    assert_eq!(status, 200, "{mentions}");
    assert_eq!(mentions["catalog_revision"], indexed["tracks_revision"]);
    assert_eq!(mentions["artists"][0]["name"], "AC/DC");
    assert_eq!(
        mentions["tracks"][0]["reference"],
        indexed["items"][0]["reference"]
    );
    assert!(state.catalog.read().await.is_none());

    for (low, high, expected) in [(50, 60, 1), (56, 60, 0), (40, 54, 0)] {
        let (status, page, _) = read(format!(
            "/api/v1/presentation/albums?added_min={low}&added_max={high}&limit=1"
        ))
        .await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], expected);
        assert_eq!(page["items"].as_array().unwrap().len(), expected);
    }
    for (route, baseline) in routes.into_iter().zip(&baselines) {
        let (status, mut page, _) = read(route.into()).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(
            page.as_object_mut().unwrap().remove("catalog_revision"),
            Some(indexed["tracks_revision"].clone())
        );
        if route.contains("presentation/artists") {
            let demand = page
                .as_object_mut()
                .unwrap()
                .remove("catalogue_on_demand")
                .unwrap();
            assert_eq!(demand["revision"], indexed["tracks_revision"]);
            assert_eq!(demand["artists"], baseline["total"]);
            assert_eq!(demand["tracks"], indexed["total"]);
            assert_eq!(demand["labels"], 1);
        }
        assert_eq!(&page, baseline, "{route}");
        if let Some(reference) = baseline["items"][0]["reference"].as_str() {
            if route.contains("presentation") {
                let encoded = crate::test_support::encoded(reference);
                let (status, single, _) = read(format!("{route}&ref={encoded}")).await;
                assert_eq!(status, 200, "{single}");
                assert_eq!(single["items"], baseline["items"]);
            } else {
                let encoded = crate::test_support::encoded(reference);
                let (status, label, _) =
                    read(format!("/api/v1/label?metadata_only=true&ref={encoded}")).await;
                assert_eq!(status, 200, "{label}");
                assert_eq!(label["releases"], json!([]));
                let (status, albums, _) =
                    read(format!("/api/v1/presentation/albums?label={encoded}")).await;
                assert_eq!(status, 200, "{albums}");
                assert_eq!(albums["total"], baseline["items"][0]["release_count"]);
            }
        }
    }
    for (path, expected) in [
        ("facets?kind=genres", json!([{"key":"Rock"}])),
        ("facets?kind=countries", json!([{"key":null,"count":1}])),
    ] {
        let (status, page, _) = read(format!("/api/v1/presentation/{path}&limit=1")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
        assert_eq!(page["items"], expected);
    }
    for (path, total) in [
        ("artists?view=genres&genres=%5B%22Rock%22%5D", 1),
        ("artists?view=genres&genres=%5B%22Jazz%22%5D", 0),
        ("artists?view=countries&countries=%5Bnull%5D", 1),
        ("albums?view=composers", 0),
    ] {
        let (status, page, _) = read(format!("/api/v1/presentation/{path}&limit=1")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
        assert_eq!(page["total"], total);
        if path.starts_with("artists?") && total == 1 {
            assert!(
                page["items"][0]["cover_release"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("release:"))
            );
        }
    }
    for (route, baseline) in routes[..2].iter().zip(&baselines) {
        let reference = baseline["items"][0]["reference"].as_str().unwrap();
        let (prefix, _) = reference.split_once(':').unwrap();
        let selection = json!([reference, format!("{prefix}:missing"), reference]);
        let encoded = crate::test_support::encoded(&selection.to_string());
        let (status, page, _) = read(format!("{route}&refs={encoded}")).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["items"], baseline["items"]);
        if prefix == "release" {
            assert_eq!(
                page["items"][0]["search_fields"][0],
                baselines[0]["items"][0]["name"]
            );
        }
        assert_eq!(page["total"], 1);
        assert_eq!(page["catalog_revision"], indexed["tracks_revision"]);
        let (status, empty, _) = read(format!("{route}&refs={encoded}&offset=1")).await;
        assert_eq!(status, 200, "{empty}");
        assert_eq!(empty["items"], json!([]));
        assert_eq!(empty["total"], 1);
        assert_eq!(
            read(format!("{route}&refs={encoded}&sort=name")).await.0,
            400
        );
        assert_eq!(
            read(format!("{route}&refs=%5B%22track%3Ax%22%5D")).await.0,
            400
        );
    }
    assert!(state.catalog.read().await.is_none());
    assert_eq!(read("/api/v1/tracks?limit=1".into()).await.0, 200);
    assert!(state.catalog.read().await.is_some());

    let path = store::catalog_path(&state.data_dir);
    {
        let _lock = StoreLock::acquire(&state.data_dir).unwrap();
        let mut graph = store::load(&path).unwrap().unwrap();
        graph.tracks[0].title = "Updated title in the same scan second".into();
        store::save_catalog_only(&graph, &path).unwrap();
    }
    assert_eq!(read(TRACKS.into()).await.0, 503);
    crate::runtime::refresh_catalog(&old_path, state, &mut known, &mut failure).await;
    let (status, updated, _) = read(TRACKS.into()).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["scanned_at"], indexed["scanned_at"]);
    assert_ne!(updated["tracks_revision"], indexed["tracks_revision"]);
    assert_eq!(
        updated["items"][0]["title"],
        "Updated title in the same scan second"
    );
    server.abort();
}

#[tokio::test]
async fn sqlite_migration_preserves_details_search_diagnostics_and_private_collections() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::test_support::{encoded, start_server};

    let fixture = Fixture::new();
    let state = &fixture.0;
    let catalog = state.catalog.read().await.as_ref().unwrap().clone();
    let entity = |kind| encoded(&EntityRef::of(&catalog, kind, 0).unwrap().to_token());
    let artist = entity(EntityKind::Artist);
    let album = entity(EntityKind::Release);
    let track = entity(EntityKind::Track);
    let label = entity(EntityKind::Label);
    let mut routes: Vec<String> = [
        "/api/v1/stats?limit=1",
        "/api/v1/doctor?limit=1",
        "/api/v1/credit-audit?limit=1",
        "/api/v1/roots?limit=1",
        "/api/v1/countries?limit=1",
        "/api/v1/years?limit=1",
        "/api/v1/search?q=Black&limit=1",
        "/api/v1/query?q=genre%3ARock&limit=1",
        "/api/me/v1/annotations?limit=1",
        "/api/me/v1/history?limit=1",
        "/api/me/v1/collections?limit=1",
        "/api/me/v1/collection?name=fixture",
        "/api/me/v1/collection/albums?name=fixture",
        "/api/me/v1/search?expression=rating%3A%3D4&limit=1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    routes.extend([
        format!("/api/v1/artist?ref={artist}"),
        format!("/api/v1/album?ref={album}"),
        format!("/api/v1/track?ref={track}"),
        format!("/api/v1/label?ref={label}"),
        format!("/api/v1/relations?ref={artist}"),
        format!("/api/me/v1/annotation?ref={track}"),
        format!("/api/me/v1/presentation/playback?ref={album}"),
    ]);
    for kind in [
        EntityKind::Recording,
        EntityKind::Work,
        EntityKind::ReleaseGroup,
    ] {
        routes.push(format!("/api/v1/music?ref={}", entity(kind)));
    }
    let (address, server) = start_server(state.clone()).await;
    tokio::task::spawn_blocking(move || {
        let token = login(address, "alice");
        assert_eq!(
            http(
                address,
                "PUT",
                &format!("/api/me/v1/annotation?ref={track}"),
                Some(&token),
                r#"{"rating":4,"loved":true,"tags":["fixture"],"note":"Retained note"}"#
            )
            .0,
            200
        );
        assert_eq!(
            http(
                address,
                "PUT",
                "/api/me/v1/collection?name=fixture",
                Some(&token),
                r#"{"expression":"rating:=4"}"#
            )
            .0,
            200
        );
        let mut known = crate::runtime::storage_stamp(&store::catalog_path(&fixture.0.data_dir));
        let legacy_path = store::catalog_path(&fixture.0.data_dir);
        let original = std::fs::read(&legacy_path).unwrap();
        let baselines: Vec<_> = routes
            .iter()
            .map(|route| {
                let (status, value, _) = http(address, "GET", route, Some(&token), "");
                assert_eq!(status, 200, "{route}: {value}");
                value
            })
            .collect();
        {
            let _lock = StoreLock::acquire(&fixture.0.data_dir).unwrap();
            assert!(store::sqlite::migrate(&fixture.0.data_dir).unwrap());
        }
        let mut failure = None;
        tokio::runtime::Handle::current().block_on(crate::runtime::refresh_catalog(
            &legacy_path,
            &fixture.0,
            &mut known,
            &mut failure,
        ));
        assert!(fixture.0.catalog.blocking_read().is_none());
        for (route, mut baseline) in routes.iter().zip(baselines) {
            let (status, mut value, _) = http(address, "GET", route, Some(&token), "");
            assert_eq!(status, 200, "{route}: {value}");
            if route.starts_with("/api/v1/stats?") {
                let revision = |page: &mut serde_json::Value| {
                    page.as_object_mut()
                        .unwrap()
                        .remove("catalog_revision")
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .parse::<u64>()
                        .unwrap()
                };
                assert_ne!(revision(&mut baseline), revision(&mut value));
            }
            assert_eq!(value, baseline, "{route}");
        }
        assert_eq!(std::fs::read(legacy_path).unwrap(), original);
    })
    .await
    .unwrap();
    server.abort();
}
