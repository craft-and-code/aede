use super::*;
use crate::user::Annotation;
use crate::{model::EntityKind, user::EntityRef};

#[test]
fn m2_personal_state_audit_achievement_refresh_preserves_the_readable_unlock_count_bound() {
    let catalog = Catalog::default();
    let unlocked = (0..256)
        .map(|index| (format!("legacy-{index}"), json!(1)))
        .collect::<serde_json::Map<_, _>>();
    let previous = json!({"version":1,"unlocked":unlocked,"search":false}).to_string();
    assert!(crate::user::valid_preference(KEY, &previous));
    let mut data = UserData::default();
    data.client_preferences.push(ClientPreference {
        owner: "alice".into(),
        key: KEY.into(),
        value: previous.clone(),
    });
    data.annotations.push(Annotation {
        owner: "alice".into(),
        target: EntityRef::new(EntityKind::Track, "/music/retained.wav"),
        loved: true,
        ..Default::default()
    });
    assert_eq!(
        project(&catalog, &data, "alice", 100).unwrap()["unlocked"],
        1
    );
    let mut roomy = data.clone();
    let retained = refresh(&catalog, &mut data, "alice", false, 100);
    let unchanged = data.client_preferences[0].value == previous;
    let readable = project(&catalog, &data, "alice", 200);

    // At 255 retained IDs, the new known unlock still fits and remains readable.
    let mut state: Value = serde_json::from_str(&previous).unwrap();
    state["unlocked"]
        .as_object_mut()
        .unwrap()
        .remove("legacy-0");
    roomy.client_preferences[0].value = state.to_string();
    let positive = refresh(&catalog, &mut roomy, "alice", false, 100).unwrap();
    assert_eq!(positive["unlocked"], 1);
    let state: Value = serde_json::from_str(&roomy.client_preferences[0].value).unwrap();
    assert_eq!(state["unlocked"].as_object().unwrap().len(), 256);
    assert_eq!(
        project(&catalog, &roomy, "alice", 200).unwrap()["unlocked"],
        1
    );
    assert!(
        retained.is_err() && unchanged && readable.is_ok(),
        "overflow was retained: {retained:?}; unchanged={unchanged}; next read={readable:?}"
    );
}

#[test]
fn m2_personal_state_audit_achievement_projection_preserves_a_valid_existing_state_size() {
    let catalog = Catalog::default();
    let unlocked = (0..118)
        .map(|index| (format!("legacy-{index:057}"), json!(1)))
        .collect::<serde_json::Map<_, _>>();
    let previous = json!({"version":1,"unlocked":unlocked,"search":false}).to_string();
    assert_eq!(previous.len(), 8183);
    assert!(crate::user::valid_preference(KEY, &previous));
    let mut data = UserData::default();
    data.client_preferences.push(ClientPreference {
        owner: "alice".into(),
        key: KEY.into(),
        value: previous.clone(),
    });
    data.annotations.push(Annotation {
        owner: "alice".into(),
        target: EntityRef::new(EntityKind::Track, "/music/retained.wav"),
        loved: true,
        ..Default::default()
    });
    let projected = project(&catalog, &data, "alice", 2_000_000_000);
    let retained = refresh(&catalog, &mut data, "alice", false, 2_000_000_000);
    assert_eq!(retained.unwrap_err(), "achievement store exceeds its bound");
    assert_eq!(data.client_preferences.len(), 1);
    assert_eq!(data.client_preferences[0].value, previous);

    // The same new unlock fits when one retained legacy ID leaves enough room.
    let mut roomy = data.clone();
    let mut state: Value = serde_json::from_str(&previous).unwrap();
    state["unlocked"]
        .as_object_mut()
        .unwrap()
        .remove(&format!("legacy-{:057}", 0));
    roomy.client_preferences[0].value = state.to_string();
    let positive = refresh(&catalog, &mut roomy, "alice", false, 2_000_000_000).unwrap();
    assert_eq!(positive["unlocked"], 1);
    assert!(crate::user::valid_preference(
        KEY,
        &roomy.client_preferences[0].value
    ));
    let projected =
        projected.unwrap_or_else(|failure| panic!("read-only projection refused: {failure}"));
    assert_eq!(projected["unlocked"], 1);
}

#[test]
fn locked_successes_are_opaque_and_owner_unlocks_survive_removed_annotations_and_history() {
    let catalog = Catalog::default();
    let mut data = UserData::default();
    let initial = refresh(&catalog, &mut data, "alice", false, 10).unwrap();
    assert!(initial["total"].as_u64().unwrap() >= 50);
    assert!(
        initial["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("title").is_none() && r.get("description").is_none())
    );
    data.annotations.push(Annotation {
        owner: "alice".into(),
        loved: true,
        rating: Some(1),
        note: Some("Original thought".into()),
        ..Default::default()
    });
    let alice = refresh(&catalog, &mut data, "alice", true, 20).unwrap();
    assert_eq!(alice["unlocked"], 4);
    let bob = refresh(&catalog, &mut data, "bob", false, 30).unwrap();
    assert_eq!(bob["unlocked"], 0);
    data.annotations.clear();
    data.plays.clear();
    let again = refresh(&catalog, &mut data, "alice", false, 40).unwrap();
    assert_eq!(again["unlocked"], 4);
    assert!(
        again["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["unlocked_at"].as_u64())
            .all(|at| at == 20)
    );
}
#[test]
fn corrupt_private_successes_are_retained_and_partial_audio_is_not_completion() {
    let catalog = Catalog::default();
    let mut data = UserData::default();
    data.plays.push(crate::user::Play {
        position_ms: None,
        owner: "alice".into(),
        track: EntityRef::new(EntityKind::Track, "/music/one.wav"),
        at: 1,
        ms_played: 100,
        completed: false,
    });
    assert_eq!(
        refresh(&catalog, &mut data, "alice", false, 20).unwrap()["unlocked"],
        0
    );
    data.client_preferences[0].value = "broken".into();
    assert!(refresh(&catalog, &mut data, "alice", true, 30).is_err());
    assert_eq!(data.client_preferences[0].value, "broken");
}

#[test]
fn full_multidisc_album_and_principal_discography_require_every_owner_completed_track() {
    use crate::model::{Artist, AudioFile, Release, Track};
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            name: "Principal".into(),
            key: "principal".into(),
            ..Default::default()
        }],
        files: (0..3)
            .map(|id| AudioFile {
                id,
                path: format!("/music/{id}.wav"),
                ..Default::default()
            })
            .collect(),
        tracks: (0..3)
            .map(|id| Track {
                id,
                file_id: id,
                disc_no: Some(if id == 0 { 1 } else { 2 }),
                ..Default::default()
            })
            .collect(),
        releases: vec![
            Release {
                id: 0,
                album_artist_id: Some(0),
                track_ids: vec![0, 1],
                ..Default::default()
            },
            Release {
                id: 1,
                album_artist_id: Some(0),
                track_ids: vec![2],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut data = UserData::default();
    let play = |owner: &str, id| crate::user::Play {
        position_ms: None,
        owner: owner.into(),
        track: EntityRef::of(&catalog, EntityKind::Track, id).unwrap(),
        at: 1,
        ms_played: 100,
        completed: true,
    };
    data.plays.push(play("alice", 0));
    data.plays.push(play("bob", 1));
    let before = refresh(&catalog, &mut data, "alice", false, 10).unwrap();
    assert!(
        !before["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["icon"] == "disc" || r["icon"] == "users")
    );
    data.plays.push(play("alice", 1));
    let album = refresh(&catalog, &mut data, "alice", false, 20).unwrap();
    assert!(
        album["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["icon"] == "disc")
    );
    assert!(
        !album["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["icon"] == "users")
    );
    data.plays.push(play("alice", 2));
    let all = refresh(&catalog, &mut data, "alice", false, 30).unwrap();
    assert!(
        all["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["icon"] == "users")
    );
}
