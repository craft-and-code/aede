use super::*;
use crate::{model::EntityKind, user::EntityRef};
use std::fs;

const SHEET: &str = "REM GENRE \"Rock\"
REM DATE 2003
PERFORMER \"Example Artist\"
TITLE \"Example Edition\"
FILE \"programme.ape\" WAVE
  TRACK 01 AUDIO
    TITLE \"First\"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE \"Second\"
    INDEX 00 00:00:74
    INDEX 01 00:01:00
";

#[test]
fn ape_cue_tracks_follow_the_sheet_on_incremental_scans() {
    let folder = super::test_support::Sandbox::new();
    let source = folder.0.join("programme.ape");
    let cue = folder.0.join("disc.CUE");
    let fixture = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&source, fixture).unwrap();
    let (original, _) = scan(
        std::slice::from_ref(&folder.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(original.tracks.len(), 1);

    fs::write(&cue, SHEET).unwrap();
    let (catalog, report) = scan(
        std::slice::from_ref(&folder.0),
        Some(&original),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.changed_paths, vec![original.files[0].path.clone()]);
    assert_eq!(catalog.files.len(), 1);
    assert_eq!(catalog.tracks.len(), 2);
    assert_eq!(catalog.releases.len(), 1);
    assert_eq!(catalog.releases[0].title, "Example Edition");
    assert_eq!(catalog.releases[0].year, Some(2003));
    assert_eq!(catalog.artists[0].name, "Example Artist");
    assert_eq!(catalog.tracks[0].duration_ms, Some(1000));
    assert_eq!(catalog.tracks[1].duration_ms, Some(2000));
    assert_eq!(fs::read(source).unwrap(), fixture);
}

#[test]
fn cue_source_round_trips_and_decodes_its_exact_track_from_sqlite() {
    use crate::playback::decoder::FileDecoder;
    let folder = super::test_support::Sandbox::new();
    let source = folder.0.join("programme.ape");
    let cue = folder.0.join("disc.cue");
    fs::write(
        &source,
        include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape"),
    )
    .unwrap();
    fs::write(&cue, SHEET).unwrap();
    let (catalog, _) = scan(
        std::slice::from_ref(&folder.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    let db = folder.0.join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&catalog, &db).unwrap();
    let reader = crate::store::sqlite::browse::Reader::open(&db)
        .unwrap()
        .unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
    let (edition, id) = reader.release_tracks(&album.key, None).unwrap().unwrap();
    assert_eq!(edition.release(id).unwrap().track_ids.len(), 2);
    let first = &catalog.tracks[0];
    let mut clip = FileDecoder::open_image_member(
        &source,
        catalog.image_entry(first).unwrap(),
        Default::default(),
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        clip.skip_frames_for_playback(44_000, || false)
            .unwrap()
            .frames,
        44_000
    );
    let mut last = [0.0; 400];
    assert_eq!(clip.read_frames(&mut last).unwrap(), 100);
    assert_eq!(clip.read_frames(&mut last).unwrap(), 0);
    let reference = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[1].id).unwrap();
    let result = reader.track_source(&reference).unwrap();
    let track = result
        .tracks
        .iter()
        .find(|track| track.track_no == Some(2))
        .unwrap();
    let member = result.image_entry(track).unwrap().for_playback().unwrap();
    let mut decoder =
        FileDecoder::open_image_member(&source, &member, Default::default(), Default::default())
            .unwrap();
    let seek = decoder.skip_frames_for_playback(1_230, || false).unwrap();
    assert_eq!(seek.frames, 1_230);
    let mut reference_audio = FileDecoder::open_native(&source).unwrap();
    assert_eq!(
        reference_audio
            .skip_frames(45_330, || false)
            .unwrap()
            .frames,
        45_330
    );
    let mut position = 1_230;
    let mut actual = [0.0; 1024];
    let mut expected = [0.0; 1024];
    loop {
        let count = decoder.read_frames(&mut actual).unwrap();
        if count == 0 {
            break;
        }
        let mut read = 0;
        while read < count {
            let n = reference_audio
                .read_frames(&mut expected[read * 2..count * 2])
                .unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(actual[..count * 2], expected[..count * 2]);
        position += count as u64;
    }
    assert_eq!(position, 88_200);

    // Changing only INDEX 01 changes both neighbouring intervals.
    fs::write(
        &cue,
        SHEET.replace("INDEX 01 00:01:00", "INDEX 01 00:01:01"),
    )
    .unwrap();
    assert!(
        FileDecoder::open_image_member(&source, &member, Default::default(), Default::default())
            .is_err()
    );
    let (updated, report) = scan(
        std::slice::from_ref(&folder.0),
        Some(&catalog),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.changed_paths, vec![catalog.files[0].path.clone()]);
    assert_eq!(
        EntityRef::of(&updated, EntityKind::Track, updated.tracks[1].id).unwrap(),
        reference
    );
    assert_eq!(updated.tracks[0].duration_ms, Some(1_013));

    fs::remove_file(&cue).unwrap();
    let (ordinary, report) = scan(
        std::slice::from_ref(&folder.0),
        Some(&updated),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.changed_paths, vec![updated.files[0].path.clone()]);
    assert_eq!(ordinary.tracks.len(), 1);
    assert!(ordinary.tracks[0].image_member.is_none());
}

#[test]
fn matching_cue_edition_is_a_local_choice_without_assigning_a_musicbrainz_id() {
    let folder = super::test_support::Sandbox::new();
    fs::write(
        folder.0.join("programme.ape"),
        include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape"),
    )
    .unwrap();
    fs::write(folder.0.join("disc.cue"), SHEET).unwrap();
    let (mut catalog, _) = scan(
        std::slice::from_ref(&folder.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    let mut tagged = catalog.releases[0].clone();
    tagged.id = 1;
    tagged.folder.push_str("/CD edition");
    tagged.release_group_id = Some(0);
    tagged.mbid = Some("a distinct edition".into());
    for id in &mut tagged.track_ids {
        let mut track = catalog.track(*id).unwrap().clone();
        track.id = catalog.tracks.len() as crate::model::Id;
        track.release_id = Some(tagged.id);
        track.image_member = None;
        *id = track.id;
        catalog.tracks.push(track);
    }
    catalog.releases.push(tagged);
    catalog.release_groups.push(crate::model::ReleaseGroup {
        id: 0,
        mbid: "release group".into(),
        release_ids: vec![1],
        ..Default::default()
    });

    let choices = |catalog: &crate::model::Catalog, index| {
        let release = EntityRef::of(catalog, EntityKind::Release, index).unwrap();
        crate::user::preferred_editions::editions(catalog, &release).unwrap()
    };
    assert_eq!(choices(&catalog, 0).len(), 2);
    assert_eq!(choices(&catalog, 0), choices(&catalog, 1));
    assert_eq!(catalog.releases[0].release_group_mbid, None);
    let mut reissue = catalog.releases[1].clone();
    reissue.id = 2;
    reissue.year = Some(2020);
    reissue.mbid = Some("another edition".into());
    reissue.folder.push_str("/reissue");
    catalog.releases.push(reissue);
    catalog.release_groups[0].release_ids.push(2);
    assert_eq!(choices(&catalog, 2).len(), 3);
    assert_eq!(choices(&catalog, 2), choices(&catalog, 0));
    let cue = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let reissue = EntityRef::of(&catalog, EntityKind::Release, 2).unwrap();
    let mut data = crate::user::UserData::default();
    crate::user::preferred_editions::choose(&catalog, &mut data, "listener", &cue, Some(&cue), 1)
        .unwrap();
    assert_eq!(
        crate::user::preferred_editions::selected(&catalog, &data, "listener", &reissue).unwrap(),
        Some(cue)
    );
    catalog.tracks[2].duration_ms = Some(180_000);
    assert_eq!(choices(&catalog, 0).len(), 1);
    assert_eq!(choices(&catalog, 1).len(), 2);
}
