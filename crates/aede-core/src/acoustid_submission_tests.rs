use super::*;
use crate::model::{ScannedFile, build};
use crate::sources::{Confidence, SourceRecord, TrackFacts};
use crate::tags::RawTags;

const A: &str = "11111111-1111-4111-8111-111111111111";
const B: &str = "22222222-2222-4222-8222-222222222222";

fn file(path: &str, recording: Option<&str>, fingerprint: Option<&str>) -> ScannedFile {
    let mut tags = RawTags::default();
    for (key, value) in [
        ("title", path),
        ("artist", "Northern Ensemble"),
        ("album", "Shoreline"),
    ] {
        tags.insert(key, value);
    }
    if let Some(recording) = recording {
        tags.insert("musicbrainz_recordingid", recording);
    }
    ScannedFile {
        path: path.into(),
        size: 1,
        mtime: 0,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: fingerprint.map(|data| Fingerprint {
            data: data.into(),
            seconds: 200,
        }),
    }
}

fn catalog(files: Vec<ScannedFile>) -> Catalog {
    build(files, Vec::new(), 1, &[])
}

fn heard_as(catalog: &Catalog, recording: &str, query: String) -> Sources {
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Track, 0).unwrap().key,
        source: acoustid::SOURCE.into(),
        source_id: None,
        fetched_at: 1,
        confidence: Confidence::Matched(98),
        facts: Facts::Track(TrackFacts {
            recording: Some(recording.into()),
            acoustid_query: Some(query),
            ..Default::default()
        }),
    });
    sources
}

#[test]
fn only_measured_files_naming_a_recording_are_offered() {
    let catalog = catalog(vec![
        file("/a.flac", Some(A), Some("AQ1")),
        file("/a-copy.flac", Some(A), Some("AQ1")),
        file("/b.flac", None, Some("AQ2")),
        file("/c.flac", Some(B), None),
        file("/d.flac", Some("not-an-id"), Some("AQ3")),
    ]);
    let survey = survey(&catalog, &Sources::default(), &Ledger::default());
    assert_eq!(survey.candidates.len(), 1, "{survey:?}");
    assert_eq!(survey.candidates[0].recording, A);
    assert_eq!((survey.no_recording, survey.no_fingerprint), (2, 1));
}

#[test]
fn an_acoustid_match_is_never_a_reason_to_send_and_a_conflict_is_shown() {
    let query = acoustid::query_key("AQ1", 200);
    let untagged = catalog(vec![file("/a.flac", None, Some("AQ1"))]);
    let heard = heard_as(&untagged, A, query.clone());
    assert!(
        survey(&untagged, &heard, &Ledger::default())
            .candidates
            .is_empty()
    );

    let tagged = catalog(vec![file("/a.flac", Some(A), Some("AQ1"))]);
    let same = survey(
        &tagged,
        &heard_as(&tagged, &A.to_uppercase(), query.clone()),
        &Ledger::default(),
    );
    assert_eq!((same.candidates.len(), same.known), (0, 1));
    let other = survey(&tagged, &heard_as(&tagged, B, query), &Ledger::default());
    assert_eq!(other.candidates[0].disagrees.as_deref(), Some(B));
    // An answer about earlier audio says nothing about the present file.
    let old = heard_as(&tagged, B, acoustid::query_key("AQ0", 200));
    assert_eq!(
        survey(&tagged, &old, &Ledger::default()).candidates[0].disagrees,
        None
    );
}

#[test]
fn a_request_carries_nothing_but_the_audio_identity() {
    let measured = Fingerprint {
        data: "AQ+/".into(),
        seconds: 200,
    };
    let fields = fields(&[(A.into(), measured.clone()), (B.into(), measured)]);
    let names: Vec<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "format",
            "clientversion",
            "duration.0",
            "fingerprint.0",
            "mbid.0",
            "duration.1",
            "fingerprint.1",
            "mbid.1",
        ]
    );
}

#[test]
fn only_a_numbered_track_counts_as_accepted() {
    let read = |text: &str| crate::json::parse(text).unwrap();
    let both = read(
        r#"{"status":"ok","submissions":[{"index":"1","id":8,"status":"pending"},{"index":0,"id":7}]}"#,
    );
    assert_eq!(accepted(200, &both, 2), Ok(vec![Some(7), Some(8)]));
    assert_eq!(accepted(200, &both, 3), Ok(vec![Some(7), Some(8), None]));
    assert_eq!(accepted(200, &both, 1), Err(Refusal::Malformed));
    let single = read(r#"{"status":"ok","submissions":[{"id":7,"status":"pending"}]}"#);
    assert_eq!(accepted(200, &single, 1), Ok(vec![Some(7)]));
    assert_eq!(accepted(200, &single, 2), Err(Refusal::Malformed));
    assert_eq!(accepted(429, &Json::Null, 1), Err(Refusal::TooManyRequests));
    for (code, expected) in [
        (4, Refusal::ApplicationKey),
        (6, Refusal::UserKey),
        (14, Refusal::TooManyRequests),
        (3, Refusal::Provider("no".into())),
    ] {
        let answer = read(&format!(
            r#"{{"status":"error","error":{{"code":{code},"message":"no"}}}}"#
        ));
        assert_eq!(accepted(400, &answer, 1), Err(expected.clone()));
        assert_eq!(accepted(200, &answer, 1), Err(expected));
    }
}

#[test]
fn a_sent_track_leaves_the_list_until_its_audio_or_recording_changes() {
    let before = catalog(vec![file("/a.flac", Some(A), Some("AQ1"))]);
    let key = survey(&before, &Sources::default(), &Ledger::default()).candidates[0]
        .key
        .clone();
    let ledger = Ledger {
        sent: vec![Sent {
            key,
            submission: 7,
            at: 9,
        }],
    };
    let sent = survey(&before, &Sources::default(), &ledger);
    assert_eq!((sent.candidates.len(), sent.sent), (0, 1));
    for changed in [
        file("/a.flac", Some(A), Some("AQ2")),
        file("/a.flac", Some(B), Some("AQ1")),
    ] {
        let after = catalog(vec![changed]);
        assert_eq!(
            survey(&after, &Sources::default(), &ledger)
                .candidates
                .len(),
            1
        );
    }
}

#[test]
fn an_unreadable_ledger_is_refused_and_a_saved_one_comes_back() {
    let dir = std::env::temp_dir().join(format!("aede_acoustid_ledger_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = ledger_path(&dir);
    assert_eq!(Ledger::load(&path).unwrap(), Ledger::default());
    let ledger = Ledger {
        sent: vec![Sent {
            key: "v1:a".into(),
            submission: 7,
            at: 9,
        }],
    };
    ledger.save(&path).unwrap();
    assert_eq!(Ledger::load(&path).unwrap(), ledger);
    for text in [
        "{",
        "{}",
        r#"{"version":2,"sent":[]}"#,
        r#"{"version":1,"sent":[{"key":"a"}]}"#,
    ] {
        std::fs::write(&path, text).unwrap();
        assert!(Ledger::load(&path).is_err(), "{text}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
