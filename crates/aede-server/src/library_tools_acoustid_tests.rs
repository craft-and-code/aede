use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http as call, login};
use crate::test_support::start_server;
use aede_core::json::{self, Json};
use std::cell::RefCell;

const RECORDINGS: [&str; 3] = [
    "11111111-1111-4111-8111-111111111111",
    "22222222-2222-4222-8222-222222222222",
    "33333333-3333-4333-8333-333333333333",
];
const PATH: &str = "/api/admin/v1/library-tools/acoustid";

/// Three tagged and fingerprinted files that exist beside the fixture's data.
fn library(fixture: &Fixture) -> Vec<String> {
    let files = RECORDINGS
        .iter()
        .enumerate()
        .map(|(at, recording)| {
            let path = fixture.0.data_dir.join(format!("song-{at}.flac"));
            std::fs::write(&path, format!("audio {at}")).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let mut tags = aede_core::tags::RawTags::default();
            for (key, value) in [
                ("title", format!("Song {at}")),
                ("artist", "Northern Ensemble".into()),
                ("album", "Shoreline".into()),
                ("tracknumber", (at + 1).to_string()),
                ("musicbrainz_recordingid", (*recording).to_owned()),
            ] {
                tags.insert(key, value);
            }
            aede_core::model::ScannedFile {
                path: path.to_string_lossy().into_owned(),
                size: metadata.len(),
                mtime: aede_core::clock::mtime_seconds(&metadata),
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: Some(Fingerprint {
                    data: format!("WHOLE{at}"),
                    seconds: 200,
                }),
            }
        })
        .collect();
    let mut catalog = aede_core::model::build(
        files,
        vec![fixture.0.data_dir.to_string_lossy().into_owned()],
        1,
        &[],
    );
    for file in &catalog.files {
        let metadata = std::fs::metadata(&file.path).unwrap();
        catalog.file_mtime_subseconds.insert(
            file.path.clone(),
            aede_core::clock::mtime_subseconds(&metadata),
        );
    }
    store::save(&catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    (0..RECORDINGS.len())
        .map(|id| {
            EntityRef::of(&catalog, EntityKind::Track, id as Id)
                .unwrap()
                .to_token()
        })
        .collect()
}

fn operator() -> Access {
    Access {
        identity: auth::SocketIdentity {
            session: None,
            administrative: true,
        },
        owner: user::LOCAL_USER.into(),
    }
}

fn measured(_: &std::path::Path) -> Result<Fingerprint, String> {
    Ok(Fingerprint {
        data: "SHORT".into(),
        seconds: 200,
    })
}

fn answer(text: &str) -> Json {
    json::parse(text).unwrap()
}

fn statuses(value: &Value) -> Vec<&str> {
    value["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["status"].as_str().unwrap())
        .collect()
}

#[test]
fn an_accepted_track_is_recorded_and_never_sent_again() {
    let fixture = Fixture::new();
    let tracks = library(&fixture);
    let sent = RefCell::new(Vec::new());
    let mut post = |fields: &[(String, String)]| {
        sent.borrow_mut().push(fields.to_vec());
        Ok((
            200,
            answer(r#"{"status":"ok","submissions":[{"index":0,"id":7}]}"#),
        ))
    };
    let first = send(
        &fixture.0,
        &operator(),
        &tracks[..2],
        &mut measured,
        &mut post,
    )
    .unwrap();
    assert_eq!(statuses(&first), ["accepted", "refused"]);
    let again = send(
        &fixture.0,
        &operator(),
        &tracks[..1],
        &mut measured,
        &mut post,
    )
    .unwrap();
    assert_eq!(statuses(&again), ["unavailable"]);
    assert_eq!(sent.borrow().len(), 1, "nothing left to send, nothing sent");
    let text = format!("{:?}", sent.borrow());
    assert!(text.contains("SHORT") && !text.contains("WHOLE"));
    assert!(
        !text.contains("song-") && !text.contains("Shoreline"),
        "{text}"
    );
}

#[test]
fn a_refusal_or_a_silent_service_leaves_every_track_on_offer() {
    let fixture = Fixture::new();
    let tracks = library(&fixture);
    for (reply, code) in [
        (
            Ok((
                400,
                r#"{"status":"error","error":{"code":4,"message":"k"}}"#,
            )),
            "acoustid_key_refused",
        ),
        (
            Ok((
                400,
                r#"{"status":"error","error":{"code":6,"message":"k"}}"#,
            )),
            "acoustid_user_key_refused",
        ),
        (
            Ok((
                429,
                r#"{"status":"error","error":{"code":14,"message":"k"}}"#,
            )),
            "acoustid_rate_limited",
        ),
        (
            Ok((
                400,
                r#"{"status":"error","error":{"code":3,"message":"secret"}}"#,
            )),
            "acoustid_refused",
        ),
        (Ok((200, "{}")), "acoustid_response"),
        (
            Err(http::Error::Network("gone".into())),
            "acoustid_unavailable",
        ),
        (Err(http::Error::RateLimited), "acoustid_rate_limited"),
    ] {
        let failure = send(&fixture.0, &operator(), &tracks, &mut measured, &mut |_| {
            reply.clone().map(|(status, text)| (status, answer(text)))
        })
        .unwrap_err();
        assert_eq!(failure.code, code);
        assert!(!format!("{failure:?}").contains("secret"));
    }
    assert!(!submission::ledger_path(&fixture.0.data_dir).exists());
}

#[test]
fn a_changed_or_unreadable_file_is_left_out_of_the_request() {
    let fixture = Fixture::new();
    let tracks = library(&fixture);
    std::fs::write(fixture.0.data_dir.join("song-0.flac"), "other audio").unwrap();
    let mut measure = |path: &std::path::Path| {
        if path.ends_with("song-1.flac") {
            Err("unreadable".into())
        } else {
            measured(path)
        }
    };
    let result = send(
        &fixture.0,
        &operator(),
        &tracks,
        &mut measure,
        &mut |fields| {
            assert!(
                fields
                    .iter()
                    .any(|(name, value)| name == "mbid.0" && value == RECORDINGS[2])
            );
            assert!(!fields.iter().any(|(name, _)| name == "mbid.1"));
            Ok((200, answer(r#"{"status":"ok","submissions":[{"id":7}]}"#)))
        },
    )
    .unwrap();
    assert_eq!(
        statuses(&result),
        ["file_changed", "unreadable", "accepted"]
    );
}

#[test]
fn an_unreadable_record_of_contributions_stops_everything() {
    let fixture = Fixture::new();
    let tracks = library(&fixture);
    let path = submission::ledger_path(&fixture.0.data_dir);
    std::fs::write(&path, "damaged").unwrap();
    let failure = send(&fixture.0, &operator(), &tracks, &mut measured, &mut |_| {
        panic!("nothing may be sent")
    })
    .unwrap_err();
    assert_eq!(failure.code, "acoustid_ledger_unavailable");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "damaged");
}

#[test]
fn only_an_administrator_reads_the_list_and_both_keys_are_required() {
    let runtime = crate::test_support::test_runtime();
    let fixture = Fixture::new();
    let tracks = library(&fixture);
    let (address, server) = runtime.block_on(start_server(fixture.0.clone()));
    let alice = login(address, "alice");
    assert_eq!(call(address, "GET", PATH, Some(&alice), "").0, 403);
    let (status, page, _) = call(address, "GET", PATH, Some(ADMIN_TOKEN), "");
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 3);
    assert_eq!(page["items"][0]["title"], "Song 0");
    assert_eq!(page["items"][0]["recording_id"], RECORDINGS[0]);
    // A track without a public identity is addressed by its path; nothing else may state it.
    let mut stated = page.clone();
    for item in stated["items"].as_array_mut().unwrap() {
        item.as_object_mut().unwrap().remove("reference");
    }
    assert!(!stated.to_string().contains("song-"), "{stated}");
    for (body, code) in [
        (value!({"references":[]}), "library_tools_refused"),
        (
            value!({"references":[tracks[0], tracks[0]]}),
            "library_tools_refused",
        ),
        (
            value!({"references":[tracks[0]],"service_keys":{"acoustid":"a\nb"}}),
            "library_tools_refused",
        ),
        (
            value!({"references":[tracks[0]],"service_keys":{"acoustid":"application"}}),
            "acoustid_user_key_required",
        ),
        (
            value!({"references":[tracks[0]],"service_keys":{"acoustid_user":"person"}}),
            "acoustid_key_required",
        ),
    ] {
        let answer = call(address, "POST", PATH, Some(ADMIN_TOKEN), &body.to_string());
        assert_eq!((answer.0, &answer.1["error"]["code"]), (400, &value!(code)));
    }
    server.abort();
}
