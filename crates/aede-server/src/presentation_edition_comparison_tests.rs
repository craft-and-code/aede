use super::*;
use aede_core::model::{AudioFile, Recording};

#[test]
fn pairs_reordered_symbolic_titles_before_falling_back_to_track_numbers() {
    let tracks = ["!!!", "???", "???", "!!!"]
        .into_iter()
        .enumerate()
        .map(|(index, title)| Track {
            id: index as Id,
            file_id: index as Id,
            recording_id: index as Id,
            title: title.into(),
            disc_no: (index >= 2).then_some(0),
            track_no: Some((index % 2 + 1) as u32),
            ..Default::default()
        })
        .collect();
    let catalog = Catalog {
        tracks,
        files: (0..4)
            .map(|id| AudioFile {
                id,
                ..Default::default()
            })
            .collect(),
        releases: (0..2)
            .map(|id| Release {
                id,
                folder: format!("/music/edition-{id}"),
                track_ids: vec![id * 2, id * 2 + 1],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let result = comparison(&catalog, &catalog.releases[0], &catalog.releases[1], false).unwrap();
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][1]["title"], "!!!");
    assert_eq!(rows[0][1]["track_no"], 2);
    assert_eq!(rows[0][1]["disc_no"], 0);
    assert_eq!(rows[1][1]["title"], "???");
    assert_eq!(rows[1][1]["track_no"], 1);
}

#[test]
fn aligns_unique_recordings_then_titles_and_disc_positions_without_losing_bonus_tracks() {
    let recordings = (0..5)
        .map(|id| Recording {
            id,
            mbid: (id < 3).then(|| format!("recording-{id}")),
            ..Default::default()
        })
        .collect();
    let files = (0..8)
        .map(|id| AudioFile {
            id,
            path: format!("/music/{id}.flac"),
            properties: aede_core::tags::AudioProperties {
                container: "flac".into(),
                codec: "flac".into(),
                sample_rate: Some(if id < 4 { 44100 } else { 96000 }),
                channels: Some(2),
                ..Default::default()
            },
            ..Default::default()
        })
        .collect();
    let tracks = [0, 1, 1, 3, 2, 1, 0, 4]
        .into_iter()
        .enumerate()
        .map(|(id, recording_id)| Track {
            id: id as Id,
            file_id: id as Id,
            recording_id,
            title: "Same title".into(),
            track_no: Some(id as u32 + 1),
            ..Default::default()
        })
        .collect();
    let mut catalog = Catalog {
        files,
        tracks,
        recordings,
        releases: (0..2)
            .map(|id| Release {
                id,
                folder: format!("/music/edition-{id}"),
                track_ids: (id * 4..id * 4 + 4).collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let result = comparison(&catalog, &catalog.releases[0], &catalog.releases[1], true).unwrap();
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[0][1]["album_position"], 1);
    assert_eq!(rows[1][1]["album_position"], 2);
    assert!(rows[..2].iter().all(|row| row[0].is_null()));
    assert_eq!(rows[2][0]["album_position"], 1);
    assert_eq!(rows[2][1]["album_position"], 3);
    assert_eq!(rows[2][1]["track_no"], 7);
    assert!(rows[3..6].iter().all(|row| row[1].is_null()));
    assert!(rows[6][0].is_null());
    assert_eq!(rows[6][1]["album_position"], 4);
    assert_eq!(result["editions"][0]["formats"][0]["sample_rate"], 44100);
    assert_eq!(result["editions"][1]["formats"][0]["sample_rate"], 96000);
    assert_eq!(result["editions"][1]["current"], 0);
    assert!(result["editions"][1]["loudness_lufs"].is_null());
    // Two editions with different wording at one position and no recording identifiers.
    for (index, track) in catalog.tracks.iter_mut().enumerate() {
        track.title = [
            "Intro",
            "First Song",
            "Finale",
            "Coda",
            "Intro",
            "Bonus",
            "Finale",
            "Coda",
        ][index]
            .into();
        track.track_no = Some((index % 4 + 1) as u32);
    }
    for recording in &mut catalog.recordings {
        recording.mbid = None;
    }
    catalog.tracks[6].recording_id = 2;
    let comparable =
        comparison(&catalog, &catalog.releases[0], &catalog.releases[1], true).unwrap();
    let pairs = comparable["rows"].as_array().unwrap();
    assert_eq!(pairs.len(), 4);
    assert_eq!(pairs[1][0]["title"], "First Song");
    assert_eq!(pairs[1][1]["title"], "Bonus");
    catalog.releases[0].track_ids.pop();
    let result = comparison(&catalog, &catalog.releases[0], &catalog.releases[1], true).unwrap();
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows[3][0].is_null());
    assert_eq!(rows[3][1]["title"], "Coda");

    // Both editions can refer to the same local recording without an MBID.
    catalog.tracks[0].recording_id = 4;
    let result = comparison(&catalog, &catalog.releases[0], &catalog.releases[1], true).unwrap();
    let matched = result["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row[0]["album_position"] == 1)
        .unwrap();
    assert_eq!(matched[1]["album_position"], 4);
}
