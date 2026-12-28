use super::*;
use crate::user::{Play, Scrobble};

#[test]
fn album_completion_respects_first_retained_counter_and_preserves_play_evidence() {
    let catalog = library();
    let mut data = UserData::default();
    for (index, track) in catalog.tracks.iter().enumerate() {
        data.record_play(Play {
            position_ms: None,
            owner: "alice".into(),
            track: EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap(),
            at: index as u64 + 1,
            ms_played: 1000,
            completed: index == 1,
        });
    }
    let mut held = crate::user::from_json(&crate::user::to_json(&data)).unwrap();
    // Persistence rejects duplicates. Exercise defensive first-row handling in memory.
    let mut duplicate = held.counts[0].clone();
    duplicate.completed_count = 1;
    held.counts.push(duplicate);
    assert!(completed_albums(&catalog, &held, "alice").is_empty());
    held.plays[0].completed = true;
    assert_eq!(completed_albums(&catalog, &held, "alice").len(), 1);
}

fn library() -> Catalog {
    let files = ["/music/Album/01.flac", "/music/Album/02.flac"]
        .iter()
        .map(|path| {
            crate::model::tests::track(path, &[("album", "Example"), ("artist", "Fictional")], 1000)
        })
        .collect();
    crate::model::build(files, vec!["/music".into()], 0, &[])
}
#[test]
fn every_track_must_be_completed_by_the_same_owner_across_sessions() {
    let catalog = library();
    let mut data = UserData::default();
    for (index, track) in catalog.tracks.iter().enumerate() {
        let reference = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
        data.record_play(Play {
            position_ms: None,
            owner: "alice".into(),
            track: reference,
            at: index as u64 + 1,
            ms_played: 1000,
            completed: true,
        });
        assert_eq!(
            completed_albums(&catalog, &data, "alice").len(),
            usize::from(index == 1)
        );
    }
    assert!(completed_albums(&catalog, &data, "bob").is_empty());
    data.forget_history("alice");
    assert!(completed_albums(&catalog, &data, "alice").is_empty());
}
#[test]
fn partial_visits_declared_scrobbles_and_empty_editions_cannot_complete_an_album() {
    let catalog = library();
    let mut data = UserData::default();
    for track in &catalog.tracks {
        let reference = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
        data.record_play(Play {
            position_ms: None,
            owner: "alice".into(),
            track: reference.clone(),
            at: 1,
            ms_played: 100,
            completed: false,
        });
        data.record_scrobble(Scrobble {
            owner: "alice".into(),
            track: reference,
            at_ms: 1000,
        })
        .unwrap();
    }
    assert!(completed_albums(&catalog, &data, "alice").is_empty());
    let mut empty = catalog.clone();
    empty.releases[0].track_ids.clear();
    assert!(completed_albums(&empty, &data, "alice").is_empty());
}

#[test]
fn omitted_tracks_still_require_full_visits_and_completion_survives_journal_eviction() {
    let catalog = library();
    let mut data = UserData::default();
    let references: Vec<_> = catalog
        .tracks
        .iter()
        .map(|track| EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap())
        .collect();
    data.entry("alice", &references[1], 1).album_hidden = true;
    data.record_play(Play {
        position_ms: None,
        owner: "alice".into(),
        track: references[0].clone(),
        at: 1,
        ms_played: 1000,
        completed: true,
    });
    assert!(completed_albums(&catalog, &data, "alice").is_empty());
    data.record_play(Play {
        position_ms: Some(1000),
        owner: "alice".into(),
        track: references[1].clone(),
        at: 2,
        ms_played: 10,
        completed: false,
    });
    assert!(completed_albums(&catalog, &data, "alice").is_empty());
    data.record_play(Play {
        position_ms: Some(1000),
        owner: "alice".into(),
        track: references[1].clone(),
        at: 3,
        ms_played: 1000,
        completed: true,
    });
    assert_eq!(completed_albums(&catalog, &data, "alice").len(), 1);
    for at in 4..505 {
        data.record_play(Play {
            position_ms: Some(10),
            owner: "alice".into(),
            track: references[0].clone(),
            at,
            ms_played: 10,
            completed: false,
        });
    }
    assert!(data.plays.iter().all(|play| !play.completed));
    assert_eq!(completed_albums(&catalog, &data, "alice").len(), 1);
    assert!(completed_albums(&catalog, &data, "bob").is_empty());
}
