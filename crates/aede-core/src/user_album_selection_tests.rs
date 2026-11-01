use super::*;
use crate::user::{self, EntityRef, UserData};

#[test]
fn album_omissions_are_owner_scoped_reversible_and_allow_explicit_tracks() {
    let track = EntityRef::parse_token("track:/music/01.flac").unwrap();
    let other = EntityRef::parse_token("track:/other/01.flac").unwrap();
    let mut data = UserData::default();
    data.entry("alice", &track, 1).album_hidden = true;
    assert!(!data.annotations[0].is_empty());
    let round_trip = user::from_json(&user::to_json(&data)).unwrap();
    let selected = AlbumSelection::new(&round_trip, "alice");
    assert!(!selected.includes(&track, None));
    assert!(selected.includes(&track, Some(&track)));
    assert!(selected.includes(&other, None));
    assert!(AlbumSelection::new(&round_trip, "bob").includes(&track, None));
    data.entry("alice", &track, 2).album_hidden = false;
    assert!(data.annotations[0].is_empty());
    assert!(AlbumSelection::new(&data, "alice").includes(&track, None));
}

#[test]
fn malformed_omissions_are_refused_and_legacy_annotations_remain_visible() {
    for target in ["track:/music/01.flac", "release:/music"] {
        for value in ["null", "1", "\"true\"", "[]", "{}", "true"] {
            let raw = format!(
                r#"{{"format_version":3,"annotations":[{{"target":"{target}","album_hidden":{value}}}]}}"#
            );
            let result = user::from_json(&crate::json::parse(&raw).unwrap());
            assert_eq!(
                result.is_ok(),
                target.starts_with("track:") && value == "true",
                "{raw}"
            );
        }
    }
    let legacy = crate::json::parse(
        r#"{"format_version":3,"annotations":[{"target":"track:/music/01.flac","loved":true}]}"#,
    )
    .unwrap();
    assert!(!user::from_json(&legacy).unwrap().annotations[0].album_hidden);
}
