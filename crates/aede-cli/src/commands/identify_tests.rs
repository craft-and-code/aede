//! Tests for [`super`], split out of `identify.rs`.
//!
//! Proved without a network, like every other pass: the service is
//! unreachable from where this was written, so what is pinned is which files
//! are asked about, what is stored, and the two failures that would otherwise
//! be silent.

use super::*;
use crate::commands::fetch::Refusal;
use aede_core::fingerprint::Fingerprint;
use aede_core::json::Json;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::tags::RawTags;

/// A transport answering from canned text, remembering what was asked.
struct Canned {
    answers: Vec<Result<String, Refusal>>,
    asked: Vec<String>,
}

impl Ask for Canned {
    fn get_json(&mut self, url: &str) -> Result<Json, Refusal> {
        self.asked.push(url.to_string());
        if self.answers.is_empty() {
            return Err(Refusal::Failed("nothing canned for this".to_string()));
        }
        match self.answers.remove(0) {
            Ok(text) => Ok(aede_core::json::parse(&text).expect("valid fixture")),
            Err(why) => Err(why),
        }
    }

    fn acoustid_lookup(&mut self, lookup: &acoustid::Lookup<'_>) -> Result<Json, Refusal> {
        self.get_json(&format!("{:?}", lookup.fields()))
    }

    fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
        self.asked.push(url.to_string());
        Err(Refusal::Failed("this pass downloads nothing".to_string()))
    }
}

const HEARD: &str = r#"{"status":"ok","results":[{"id":"5c1b","score":0.97,
    "recordings":[{"id":"a3e4f5c6-1111-4111-8111-111111111111","title":"So What",
      "artists":[{"id":"561d","name":"Miles Davis"}],
      "releasegroups":[{"id":"c9fd","title":"Kind of Blue"}]}]}]}"#;

fn library(fingerprinted: bool) -> Catalog {
    let mut tags = RawTags::default();
    tags.insert("title", "So What");
    tags.insert("artist", "Miles Davis");
    tags.insert("album", "Kind of Blue");
    let mut catalog = build(
        vec![ScannedFile {
            path: "/music/Miles/01.flac".to_string(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".to_string()],
        1,
        &[],
    );
    if fingerprinted {
        catalog.files[0].fingerprint = Some(Fingerprint {
            data: "AQAA+bc/de".to_string(),
            seconds: 545,
        });
    }
    catalog
}

fn attach_audio(catalog: &mut Catalog, file_id: usize, path: &std::path::Path) {
    std::fs::write(path, b"catalogued audio fixture").unwrap();
    let metadata = std::fs::metadata(path).unwrap();
    let source = aede_core::user::PlaybackSource::from_metadata(&metadata).unwrap();
    let file = &mut catalog.files[file_id];
    file.path = path.to_string_lossy().into_owned();
    file.size = source.size;
    file.mtime = source.mtime;
    catalog
        .file_mtime_subseconds
        .insert(file.path.clone(), source.mtime_ns.unwrap());
}

fn live_library(dir: &std::path::Path) -> Catalog {
    let mut catalog = library(true);
    attach_audio(&mut catalog, 0, &dir.join("01.flac"));
    catalog
}

/// The options a pass reads, with the AcoustID key given rather than exported.
///
/// **The key is a value here because it is a value there.** These tests used to
/// set and unset `AEDE_ACOUSTID_KEY` around each other, which is one variable
/// shared by every thread in a binary that runs its tests on threads: whichever
/// test wrote last won, and the suite passed on a machine with no key and
/// failed on a machine that had one. The environment is read once at the edge
/// now, in `fetch`, and what reaches a pass is a value a test can choose.
fn asked_for(again: bool, dry_run: bool) -> crate::commands::fetch::Asked<'static> {
    with_key(again, dry_run, Some("TESTKEY"))
}

fn with_key(
    again: bool,
    dry_run: bool,
    key: Option<&str>,
) -> crate::commands::fetch::Asked<'static> {
    crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names: &[],
        again,
        dry_run,
        size: crate::commands::covers::DEFAULT_SIZE,
        images: false,
        fanart: Default::default(),
        key: key.map(str::to_string),
        acoustid_user_key: None,
        portrait_key: None,
        langs: vec!["en".to_string()],
        size_requested: false,
    }
}

/// The test that owns this folder, for a name no other test can produce.
///
/// **Both halves are needed, and each was learnt the hard way.** Naming a
/// folder by the argument alone works only while no two tests pass the same
/// word — a rule nothing enforces and no grep can check, because a helper
/// called from three tests spells the word once: three of them shared a folder,
/// each deleting it as it started, and the race passed on Linux and failed on
/// macOS. Naming it by the test alone then broke the opposite case within a
/// single test, where two sandboxes are two folders on purpose. So the name is
/// the test **and** the argument: unique across tests however they arrive here,
/// unique within one, and the same on the next run, so a re-run still clears
/// what the last one left.
fn owner() -> String {
    std::thread::current()
        .name()
        .map(|name| name.replace("::", "_"))
        .unwrap_or_else(|| "main".to_string())
}

fn sandbox(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aede_identify_{}_{name}", owner()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

#[test]
fn replaced_audio_cannot_send_or_receive_an_identification_for_the_old_fingerprint() {
    struct ReplacesAudio {
        path: std::path::PathBuf,
        requests: usize,
    }
    impl Ask for ReplacesAudio {
        fn get_json(&mut self, _: &str) -> Result<Json, Refusal> {
            self.requests += 1;
            std::fs::write(&self.path, b"replacement audio").unwrap();
            Ok(aede_core::json::parse(HEARD).unwrap())
        }

        fn acoustid_lookup(&mut self, _: &acoustid::Lookup<'_>) -> Result<Json, Refusal> {
            self.get_json(acoustid::WEB_SERVICE)
        }

        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            panic!("the acoustic lookup only requests JSON")
        }
    }
    for changed_before_request in [false, true] {
        let dir = sandbox(if changed_before_request {
            "before_lookup"
        } else {
            "during_lookup"
        });
        let catalog = live_library(&dir);
        let path = sources::sources_path(&dir);
        let mut held = sources::Sources::default();
        let previous = survey(
            &catalog,
            &held,
            &[],
            &super::super::fetch::EVERYTHING,
            false,
        )
        .targets
        .remove(0);
        store(&mut held, &previous, None);
        sources::save(&held, &path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let audio = dir.join("01.flac");
        if changed_before_request {
            std::fs::write(&audio, b"replacement audio").unwrap();
        }
        let mut transport = ReplacesAudio {
            path: audio,
            requests: 0,
        };
        run(
            &catalog,
            &mut transport,
            &[],
            &mut held,
            &path,
            &asked_for(true, false),
        )
        .unwrap();
        assert_eq!(transport.requests, usize::from(!changed_before_request));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_file_with_no_fingerprint_is_counted_and_told_where_to_go() {
    // This pass cannot compute one — that is the other command — so the line
    // where it gives up names it.
    let catalog = library(false);
    let found = survey(
        &catalog,
        &sources::Sources::default(),
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    assert!(found.targets.is_empty());
    assert_eq!(found.no_fingerprint, 1);
    assert_eq!(waiting(&catalog, &sources::Sources::default()), 0);

    let catalog = library(true);
    assert_eq!(waiting(&catalog, &sources::Sources::default()), 1);
}

#[test]
fn a_whole_file_fingerprint_cannot_identify_each_selected_image_track() {
    let ordinary = library(true);
    assert_eq!(waiting(&ordinary, &sources::Sources::default()), 1);
    for kind in ["sacd", "cue", "data_image"] {
        let dir = sandbox(kind);
        let mut catalog = ordinary.clone();
        let mut second = catalog.tracks[0].clone();
        second.id = 1;
        second.title = "Another performance".into();
        second.recording_id = 1;
        let mut recording = catalog.recordings[0].clone();
        recording.id = 1;
        recording.title = second.title.clone();
        recording.track_ids = vec![second.id];
        catalog.recordings.push(recording);
        catalog.tracks.push(second);
        for (index, track) in catalog.tracks.iter_mut().enumerate() {
            match kind {
                "sacd" => {
                    track.sacd = Some(aede_core::sacd::Selection {
                        area: 0,
                        track: index as u8,
                        first_frame: index as u32 * 750,
                        frames: 750,
                    })
                }
                "cue" => track.image_member = Some(format!("cue-track-{:02}", index + 1)),
                _ => track.image_member = Some(format!("disc/0{}.flac", index + 1)),
            }
        }
        let mut layer = sources::Sources::default();
        let mut transport = Canned {
            answers: vec![Ok(HEARD.into()), Ok(HEARD.into())],
            asked: vec![],
        };
        run(
            &catalog,
            &mut transport,
            &[],
            &mut layer,
            &sources::sources_path(&dir),
            &asked_for(true, false),
        )
        .unwrap();
        assert!(
            layer.records.is_empty(),
            "{kind}: a container fingerprint became per-track identity"
        );
        assert!(
            transport.asked.is_empty(),
            "{kind}: the wrong audio was sent to AcoustID"
        );
        assert_eq!(waiting(&catalog, &layer), 0);
        let selected = survey(
            &catalog,
            &layer,
            &[],
            &super::super::fetch::EVERYTHING,
            false,
        );
        assert!(selected.targets.is_empty());
        assert_eq!(selected.shared_source, 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn m1_audit_acoustic_receipts_follow_both_fingerprint_data_and_duration() {
    for initially_known in [false, true] {
        for changed in ["fingerprint", "duration"] {
            let dir = sandbox("query_receipt");
            let mut catalog = live_library(&dir);
            let path = sources::sources_path(&dir);
            let mut layer = sources::Sources::default();
            let mut first = Canned {
                answers: vec![Ok(if initially_known {
                    HEARD
                } else {
                    r#"{"status":"ok","results":[]}"#
                }
                .into())],
                asked: Vec::new(),
            };
            run(
                &catalog,
                &mut first,
                &[],
                &mut layer,
                &path,
                &asked_for(false, false),
            )
            .unwrap();
            assert_eq!(first.asked.len(), 1);
            if initially_known {
                let record = &layer.records[0];
                layer.set_review(sources::SourceReview {
                    entity: record.entity(),
                    source: acoustid::SOURCE.into(),
                    source_id: record.source_id.clone(),
                    decision: sources::ReviewDecision::Rejected,
                    reviewed_at: 20,
                });
                sources::save(&layer, &path).unwrap();
            }
            let mut layer = sources::load_all(&path).unwrap().unwrap();
            let before = layer.clone();
            let bytes = std::fs::read(&path).unwrap();
            let mut reused = Canned {
                answers: Vec::new(),
                asked: Vec::new(),
            };
            run(
                &catalog,
                &mut reused,
                &[],
                &mut layer,
                &path,
                &asked_for(false, false),
            )
            .unwrap();
            assert!(reused.asked.is_empty(), "the same query stays complete");
            assert_eq!(layer, before);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);

            let fingerprint = catalog.files[0].fingerprint.as_mut().unwrap();
            if changed == "fingerprint" {
                fingerprint.data.push_str("changed-input");
            } else {
                fingerprint.seconds += 1;
            }
            let expected = format!(
                "{:?}",
                acoustid::Lookup::new("TESTKEY", None, &fingerprint.data, fingerprint.seconds)
                    .fields()
            );
            let raw = fingerprint.data.clone();
            let mut failed = Canned {
                answers: vec![Err(Refusal::Failed("temporary fixture failure".into()))],
                asked: Vec::new(),
            };
            run(
                &catalog,
                &mut failed,
                &[],
                &mut layer,
                &path,
                &asked_for(false, false),
            )
            .unwrap();
            assert_eq!(
                failed.asked.as_slice(),
                std::slice::from_ref(&expected),
                "{changed}, known={initially_known}"
            );
            assert_eq!(
                layer, before,
                "a failed refresh preserves its earlier answer and decision"
            );
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let mut retry = Canned {
                answers: vec![Ok(HEARD.into())],
                asked: Vec::new(),
            };
            run(
                &catalog,
                &mut retry,
                &[],
                &mut layer,
                &path,
                &asked_for(false, false),
            )
            .unwrap();
            assert_eq!(retry.asked, [expected]);
            layer = sources::load_all(&path).unwrap().unwrap();
            if initially_known {
                assert_eq!(layer.reviews, before.reviews);
            }
            let encoded = sources::to_json(&layer).to_string_compact();
            assert!(
                !encoded.contains(&raw),
                "query receipts do not duplicate the raw fingerprint"
            );
            assert!(!encoded.contains("TESTKEY"));
            let mut done = Canned {
                answers: Vec::new(),
                asked: Vec::new(),
            };
            run(
                &catalog,
                &mut done,
                &[],
                &mut layer,
                &path,
                &asked_for(false, false),
            )
            .unwrap();
            assert!(
                done.asked.is_empty(),
                "the updated query now has its own receipt"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn m1_audit_legacy_acoustic_answers_are_confirmed_once_without_losing_reviews_on_failure() {
    let dir = sandbox("legacy_query_receipt");
    let catalog = live_library(&dir);
    let entity = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[0].id).unwrap();
    let recording = "a3e4f5c6-1111-4111-8111-111111111111";
    let original = sources::Sources {
        records: vec![SourceRecord {
            key: entity.key.clone(),
            source: acoustid::SOURCE.into(),
            source_id: Some(recording.into()),
            fetched_at: 1,
            confidence: Confidence::matched(97),
            facts: Facts::Track(TrackFacts {
                recording: Some(recording.into()),
                ..Default::default()
            }),
        }],
        reviews: vec![sources::SourceReview {
            entity,
            source: acoustid::SOURCE.into(),
            source_id: Some(recording.into()),
            decision: sources::ReviewDecision::Rejected,
            reviewed_at: 2,
        }],
        ..Default::default()
    };
    let mut encoded = sources::to_json(&original);
    let mut records = encoded.get("records").unwrap().as_arr().unwrap().to_vec();
    let mut facts = records[0].get("facts").unwrap().clone();
    if let Json::Obj(fields) = &mut facts {
        fields.remove("acoustid_query");
    }
    records[0].set("facts", facts);
    encoded.set("records", Json::Arr(records));
    let path = sources::sources_path(&dir);
    std::fs::write(&path, encoded.to_string_pretty()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let mut layer = sources::load_all(&path).unwrap().unwrap();
    let mut dry = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut dry,
        &[],
        &mut layer,
        &path,
        &asked_for(false, true),
    )
    .unwrap();
    assert!(dry.asked.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let mut failed = Canned {
        answers: vec![Err(Refusal::Failed("temporary fixture failure".into()))],
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut failed,
        &[],
        &mut layer,
        &path,
        &asked_for(false, false),
    )
    .unwrap();
    assert_eq!(
        failed.asked.len(),
        1,
        "a legacy answer has no proof for this fingerprint"
    );
    assert_eq!(layer, original);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let mut retry = Canned {
        answers: vec![Ok(HEARD.into())],
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut retry,
        &[],
        &mut layer,
        &path,
        &asked_for(false, false),
    )
    .unwrap();
    assert_eq!(retry.asked.len(), 1);
    layer = sources::load_all(&path).unwrap().unwrap();
    assert_eq!(layer.reviews, original.reviews);
    let mut done = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut done,
        &[],
        &mut layer,
        &path,
        &asked_for(false, false),
    )
    .unwrap();
    assert!(done.asked.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_it_heard_is_stored_as_a_guess_and_never_as_a_certainty() {
    // The distinction the whole layer is built on: this file was recognised
    // by how it sounds, not named by an identifier its tags carried.
    let dir = sandbox("stored");
    let catalog = live_library(&dir);
    let mut layer = sources::Sources::default();
    let mut transport = Canned {
        answers: vec![Ok(HEARD.to_string())],
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked_for(false, false),
    )
    .expect("the pass ran");

    let record = &layer.records[0];
    assert_eq!(record.source, aede_core::acoustid::SOURCE);
    assert!(
        !record.confidence.is_certain(),
        "a fingerprint match is a guess, however good"
    );
    assert_eq!(record.confidence, Confidence::matched(97));
    assert_eq!(
        record.source_id.as_deref(),
        Some("a3e4f5c6-1111-4111-8111-111111111111")
    );
    match &record.facts {
        Facts::Track(t) => {
            assert_eq!(t.title.as_deref(), Some("So What"));
            assert_eq!(t.artists, vec!["Miles Davis"]);
            assert_eq!(t.album.as_deref(), Some("Kind of Blue"));
            assert_eq!(t.score, Some(97), "a percentage, not a float");
        }
        other => panic!("a track's facts, not {other:?}"),
    }

    // The fingerprint went out escaped, or the service would answer about a
    // file it never saw.
    assert!(
        transport.asked[0].contains("AQAA+bc/de"),
        "{:?}",
        transport.asked
    );

    // Asked once, and not again.
    let found = survey(
        &catalog,
        &layer,
        &[],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    assert!(found.targets.is_empty());
    assert_eq!(found.asked, 1);
    assert_eq!(
        survey(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            true
        )
        .targets
        .len(),
        1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_the_service_does_not_know_is_recorded_as_asked() {
    // Otherwise every run asks again about the same files for ever — the
    // distinction "asked, and it does not know" from "never asked", which
    // this layer exists to keep.
    let dir = sandbox("unknown");
    let catalog = live_library(&dir);
    let mut layer = sources::Sources::default();
    let mut transport = Canned {
        answers: vec![Ok(r#"{"status":"ok","results":[]}"#.to_string())],
        asked: Vec::new(),
    };
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &sources::sources_path(&dir),
        &asked_for(false, false),
    )
    .expect("the pass ran");

    assert_eq!(layer.records.len(), 1, "the question is recorded as asked");
    assert!(
        survey(
            &catalog,
            &layer,
            &[],
            &crate::commands::fetch::EVERYTHING,
            false
        )
        .targets
        .is_empty()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn malformed_metadata_leaves_that_file_retryable_and_the_batch_continues() {
    let dir = sandbox("malformed_outside_the_rest_of_the_batch");
    let path = sources::sources_path(&dir);
    let mut catalog = live_library(&dir);
    let mut file = catalog.files[0].clone();
    file.id = 1;
    catalog.files.push(file);
    attach_audio(&mut catalog, 1, &dir.join("02.flac"));
    let mut track = catalog.tracks[0].clone();
    track.id = 1;
    track.file_id = 1;
    catalog.tracks.push(track);
    let first = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();

    for unreadable in [
        Ok(r#"{"status":"ok","results":{}}"#.into()),
        Err(Refusal::UnreadableResponse(
            "the answer was not readable".into(),
        )),
    ] {
        let mut held = sources::Sources::default();
        let mut transport = Canned {
            answers: vec![unreadable, Ok(HEARD.into())],
            asked: Vec::new(),
        };
        let failure = run(
            &catalog,
            &mut transport,
            &[],
            &mut held,
            &path,
            &asked_for(false, false),
        )
        .unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("AcoustID returned an invalid answer")
        );
        assert_eq!(transport.asked.len(), 2);
        assert!(held.get(&first, acoustid::SOURCE).is_none());
        assert!(held.get(&second, acoustid::SOURCE).is_some());
        assert_eq!(sources::load_all(&path).unwrap().unwrap(), held);
        assert_eq!(waiting(&catalog, &held), 1);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_recording_metadata_cannot_erase_a_reviewed_identification_or_cache_a_miss() {
    for (index, recordings) in [
        "{}",
        "\"invalid\"",
        "[null]",
        "[{}]",
        r#"[{"id":" "}]"#,
        r#"[{"id":"not-a-recording-id"}]"#,
        r#"[{"id":"https://musicbrainz.org/recording/11111111-1111-4111-8111-111111111111"}]"#,
    ]
    .into_iter()
    .enumerate()
    {
        for previous in [false, true] {
            let dir = sandbox(&format!("recording_metadata_{index}_{previous}"));
            let catalog = live_library(&dir);
            let path = sources::sources_path(&dir);
            let mut layer = sources::Sources::default();
            if previous {
                let mut transport = Canned {
                    answers: vec![Ok(HEARD.to_string())],
                    asked: Vec::new(),
                };
                run(
                    &catalog,
                    &mut transport,
                    &[],
                    &mut layer,
                    &path,
                    &asked_for(false, false),
                )
                .unwrap();
                let review = layer.review_items(&catalog)[0].id.clone();
                layer
                    .decide(&catalog, &review, sources::ReviewDecision::Accepted, 2)
                    .unwrap();
            }
            sources::save(&layer, &path).unwrap();
            let original = layer.clone();
            let bytes = std::fs::read(&path).unwrap();
            let mut malformed = Canned {
                answers: vec![Ok(format!(
                    r#"{{"status":"ok","results":[{{"id":"acoustid-hit","score":1,"recordings":{recordings}}}]}}"#
                ))],
                asked: Vec::new(),
            };
            assert!(
                run(
                    &catalog,
                    &mut malformed,
                    &[],
                    &mut layer,
                    &path,
                    &asked_for(true, false)
                )
                .is_err(),
                "invalid recording metadata: {recordings}"
            );
            assert_eq!(layer, original);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let mut retry = Canned {
                answers: vec![Ok(HEARD.to_string())],
                asked: Vec::new(),
            };
            run(
                &catalog,
                &mut retry,
                &[],
                &mut layer,
                &path,
                &asked_for(previous, false),
            )
            .unwrap();
            assert_eq!(
                retry.asked.len(),
                1,
                "an invalid first lookup must remain retryable"
            );
            assert_eq!(
                layer.records[0].source_id.as_deref(),
                Some("a3e4f5c6-1111-4111-8111-111111111111")
            );
            if previous {
                assert_eq!(
                    layer.reviews, original.reviews,
                    "same successful identity keeps its review"
                );
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn a_bad_key_stops_the_run_instead_of_condemning_the_whole_library() {
    // AcoustID answers `200 OK` with `"status": "error"` for a bad key. Read
    // as an ordinary empty answer, every file would be filed as "asked, and
    // it does not know" — and the reader would conclude their music is
    // unidentifiable. One wrong key is wrong for every file.
    let dir = sandbox("bad_key");
    let catalog = live_library(&dir);
    for (answer, message) in [
        (
            Ok(r#"{"status":"error","error":{"code":4,"message":"invalid API key"}}"#.into()),
            "refused the application key",
        ),
        (
            Ok(r#"{"status":"error","error":{"code":6,"message":"invalid user API key"}}"#.into()),
            "refused the user key",
        ),
        (
            Ok(r#"{"status":"error","error":{"code":21,"message":"user_key_required"}}"#.into()),
            "requires a user key",
        ),
        (Err(Refusal::AuthorizationRejected(401)), "401"),
        (Err(Refusal::AuthorizationRejected(403)), "403"),
    ] {
        let mut layer = sources::Sources::default();
        let mut transport = Canned {
            answers: vec![answer],
            asked: Vec::new(),
        };
        let error = run(
            &catalog,
            &mut transport,
            &[],
            &mut layer,
            &sources::sources_path(&dir),
            &asked_for(false, false),
        )
        .expect_err("it must stop");
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(transport.asked.len(), 1);
        assert!(layer.records.is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn provider_reflected_credentials_are_masked_without_losing_the_failure_reason() {
    let key = "fixture/a+private-key";
    for (index, variant) in [
        key,
        "fixture%2Fa%2Bprivate-key",
        "fixture%2fa%2bprivate-key",
    ]
    .into_iter()
    .enumerate()
    {
        let dir = sandbox(&format!("reflected-{index}"));
        let catalog = live_library(&dir);
        let mut layer = sources::Sources::default();
        let mut transport = Canned {
            answers: vec![Ok(format!(
                r#"{{"status":"error","error":{{"message":"invalid API key: {variant}"}}}}"#
            ))],
            asked: Vec::new(),
        };
        let error = run(
            &catalog,
            &mut transport,
            &[],
            &mut layer,
            &sources::sources_path(&dir),
            &with_key(false, false, Some(key)),
        )
        .expect_err("a rejected key must still fail");
        assert_eq!(
            error.to_string(),
            "AcoustID refused: invalid API key: [redacted]"
        );
        assert_eq!(transport.asked.len(), 1);
        assert!(layer.records.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn transport_reports_mask_credentials_while_preserving_retry_and_failure_classes() {
    let secrets = ["fixture/a+private-key".into()];
    for variant in [
        "fixture/a+private-key",
        "fixture%2Fa%2Bprivate-key",
        "fixture%2fa%2bprivate-key",
    ] {
        let message = format!("backend rejected client={variant}: unavailable");
        assert_eq!(
            private_refusal(Refusal::Unreachable(message.clone()), &secrets),
            Refusal::Unreachable("backend rejected client=[redacted]: unavailable".into())
        );
        assert_eq!(
            private_refusal(Refusal::UnreadableResponse(message.clone()), &secrets),
            Refusal::UnreadableResponse("backend rejected client=[redacted]: unavailable".into())
        );
        assert_eq!(
            private_refusal(Refusal::Failed(message), &secrets),
            Refusal::Failed("backend rejected client=[redacted]: unavailable".into())
        );
    }
    for refusal in [
        Refusal::RateLimited,
        Refusal::TooManyRequests,
        Refusal::Missing,
    ] {
        let must_stop = refusal.must_stop();
        let protected = private_refusal(refusal.clone(), &secrets);
        assert_eq!(protected, refusal);
        assert_eq!(protected.must_stop(), must_stop);
    }
}

#[test]
fn no_key_is_refused_before_a_single_request() {
    let dir = sandbox("no_key");
    let catalog = library(true);
    let mut layer = sources::Sources::default();
    let mut transport = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    let path = sources::sources_path(&dir);
    run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &path,
        &with_key(false, true, None),
    )
    .expect("an offline preview does not require the service key");
    let error = run(
        &catalog,
        &mut transport,
        &[],
        &mut layer,
        &path,
        &with_key(false, false, None),
    )
    .expect_err("no key");
    assert!(error.to_string().contains("acoustid.org/new-application"));
    assert!(transport.asked.is_empty(), "nothing was asked");
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn identify_name_candidates_include_artist_and_album_without_bypassing_scope_or_skips() {
    let dir = crate::commands::canonical(&sandbox("named_selection"));
    let first = dir.join("first");
    let second = dir.join("second");
    let audio = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../aede-core/tests/fixtures/track.flac"
    ));
    let mut files = Vec::new();
    for (folder, artist, album, title) in [
        (&first, "Miles Davis", "Kind of Blue", "So What"),
        (&second, "Other Performer", "Other Album", "Another Song"),
    ] {
        std::fs::create_dir_all(folder).unwrap();
        let path = folder.join("01.flac");
        std::fs::write(&path, audio).unwrap();
        let mut tags = RawTags::default();
        for (key, value) in [
            ("artist", artist),
            ("albumartist", artist),
            ("album", album),
            ("title", title),
        ] {
            tags.insert(key, value);
        }
        files.push(ScannedFile {
            path: path.to_string_lossy().into_owned(),
            size: audio.len() as u64,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: Some(Fingerprint {
                data: "AQAA+bc/de".into(),
                seconds: 1,
            }),
        });
    }
    let catalog = build(files, vec![dir.to_string_lossy().into_owned()], 1, &[]);
    let held = sources::Sources::default();
    let expected_path = first.join("01.flac").to_string_lossy().into_owned();
    for (name, expected) in [
        ("miles davis", vec![expected_path.as_str()]),
        ("kind of blue", vec![expected_path.as_str()]),
        ("so what", vec![expected_path.as_str()]),
        ("first", vec![expected_path.as_str()]),
        ("nobody here", Vec::new()),
    ] {
        let found = survey(
            &catalog,
            &held,
            &[name.into()],
            &crate::commands::fetch::EVERYTHING,
            false,
        );
        assert_eq!(
            found
                .targets
                .iter()
                .map(|target| target.path.as_str())
                .collect::<Vec<_>>(),
            expected,
            "name {name}"
        );
    }
    let scope =
        crate::commands::fetch::Scope::of(&catalog, &[second.to_string_lossy().into_owned()])
            .unwrap();
    for (name, expected) in [("miles davis", 0), ("other album", 1)] {
        assert_eq!(
            survey(&catalog, &held, &[name.into()], &scope, false)
                .targets
                .len(),
            expected
        );
    }

    let mut without_fingerprint = catalog.clone();
    without_fingerprint.files[0].fingerprint = None;
    let missing = survey(
        &without_fingerprint,
        &held,
        &["kind of blue".into()],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    assert!(missing.targets.is_empty());
    assert_eq!(missing.no_fingerprint, 1);
    let found = survey(
        &catalog,
        &held,
        &["miles davis".into()],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    let mut cached = held;
    store(&mut cached, &found.targets[0], None);
    for (again, expected) in [(false, 0), (true, 1)] {
        let found = survey(
            &catalog,
            &cached,
            &["kind of blue".into()],
            &crate::commands::fetch::EVERYTHING,
            again,
        );
        assert_eq!(found.targets.len(), expected);
        assert_eq!(found.asked, usize::from(!again));
    }
    let _ = std::fs::remove_dir_all(dir);
}
