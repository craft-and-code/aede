use super::*;
use aede_core::model::{AudioFile, Recording};

#[test]
fn aligns_only_unique_shared_recordings_and_retains_original_positions() {
    let recordings = (0..4)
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
    let tracks = [0, 1, 1, 3, 2, 1, 0, 3]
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
    let catalog = Catalog {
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
}
