//! What the lyrics pass asks about, and what it refuses to write.
//!
//! Declared in `lyrics.rs` with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.

use super::*;
use aede_core::json::Json;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::tags::RawTags;

#[path = "../../tests/fetch_output_support/filesystem.rs"]
mod resume_filesystem;

/// A transport answering from canned text, and remembering what was asked.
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

    fn get_bytes(&mut self, _url: &str) -> Result<Vec<u8>, Refusal> {
        // This pass asks questions and downloads nothing; a call here is a
        // mistake worth failing on rather than a case worth answering.
        Err(Refusal::Failed("this pass downloads nothing".to_string()))
    }
}

struct DuringLookup<F> {
    transport: Canned,
    change: Option<F>,
}

impl<F: FnOnce()> Ask for DuringLookup<F> {
    fn get_json(&mut self, url: &str) -> Result<Json, Refusal> {
        let answer = self.transport.get_json(url)?;
        if let Some(change) = self.change.take() {
            change();
        }
        Ok(answer)
    }

    fn get_bytes(&mut self, url: &str) -> Result<Vec<u8>, Refusal> {
        self.transport.get_bytes(url)
    }
}

/// A folder of its own, named after the test **and** the argument.
fn scratch(what: &str) -> std::path::PathBuf {
    let named = std::thread::current()
        .name()
        .map(|n| n.replace("::", "_"))
        .unwrap_or_else(|| "main".to_string());
    let dir = std::env::temp_dir().join(format!("aede_lyrics_{named}_{what}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// One track in a folder, with whatever tags a test wants on it.
fn track(dir: &std::path::Path, name: &str, fields: &[(&str, &str)]) -> ScannedFile {
    let path = dir.join(format!("{name}.flac"));
    std::fs::write(&path, b"not really audio").expect("a file");
    let mut tags = RawTags::default();
    tags.insert("artist", "Ozzy Osbourne");
    tags.insert("albumartist", "Ozzy Osbourne");
    tags.insert("album", "Blizzard of Ozz");
    tags.insert("title", name);
    for (key, value) in fields {
        tags.insert(key, *value);
    }
    tags.properties.duration_ms = Some(296_000);
    let source = PlaybackSource::from_metadata(&std::fs::metadata(&path).unwrap()).unwrap();
    ScannedFile {
        path: path.to_string_lossy().to_string(),
        size: source.size,
        mtime: source.mtime,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    }
}

fn shelf(dir: &std::path::Path, files: Vec<ScannedFile>) -> aede_core::model::Catalog {
    build(files, vec![dir.to_string_lossy().to_string()], 1, &[])
}

fn asked_for(names: &[String]) -> crate::commands::fetch::Asked<'_> {
    crate::commands::fetch::Asked {
        scope: &crate::commands::fetch::EVERYTHING,
        names,
        again: false,
        dry_run: false,
        key: None,
        acoustid_user_key: None,
        portrait_key: None,
        langs: Vec::new(),
        size: crate::commands::covers::DEFAULT_SIZE,
        images: false,
        fanart: Default::default(),
        size_requested: false,
    }
}

fn args() -> Args {
    Args::parse(vec!["fetch".to_string(), "--lyrics".to_string()])
}

const CRAZY: &str =
    r#"{"instrumental":false,"plainLyrics":"All aboard","syncedLyrics":"[00:12.00]All aboard"}"#;

#[test]
fn a_shared_basename_refuses_batch_and_exact_lyrics_before_lookup() {
    let dir = scratch("shared_lyrics_destination").canonicalize().unwrap();
    let file = track(&dir, "Song", &[]);
    let path = file.path.clone();
    // The other recording need not be present in the selected catalogue slice.
    let other = dir.join("Song.wav");
    std::fs::write(&other, "different audio file").unwrap();
    let catalog = shelf(&dir, vec![file]);
    let (targets, skipped) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    assert!(targets.is_empty());
    assert_eq!(skipped.shared_destination, 1);
    let mut transport = Canned {
        answers: vec![],
        asked: vec![],
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
    let mut asked = asked_for(&[]);
    let scope = super::super::fetch::Scope::of(&catalog, &[path]).unwrap();
    asked.scope = &scope;
    let exact = Args::parse([
        "fetch".into(),
        "--lyrics".into(),
        "--lyrics-choice=0".into(),
    ]);
    let error = run(&exact, &catalog, &mut transport, &[], &asked).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("share the selected track's lyrics destination")
    );
    assert!(transport.asked.is_empty());
    assert!(!dir.join("Song.lrc").exists());
    std::fs::remove_file(other).unwrap();
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    assert_eq!(targets.len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn case_variant_basenames_share_a_lyrics_destination_only_when_the_volume_aliases_them() {
    let dir = scratch("case_variant_lyrics_destination")
        .canonicalize()
        .unwrap();
    let file = track(&dir, "Song", &[]);
    let catalog = shelf(&dir, vec![file]);
    std::fs::write(dir.join("song.wav"), b"Different recording").unwrap();
    let aliases = dir.join("Song.wav").is_file();
    let shared = shared_audio_stems(&dir).unwrap();
    assert_eq!(shared.contains(std::ffi::OsStr::new("Song")), aliases);
    assert_eq!(shared.contains(std::ffi::OsStr::new("song")), aliases);
    let (targets, skipped) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    assert_eq!(skipped.shared_destination, usize::from(aliases));
    assert_eq!(targets.len(), usize::from(!aliases));
    assert!(!dir.join("Song.lrc").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn lyrics_only_uses_the_catalogue_when_other_evidence_is_unreadable() {
    for sqlite in [false, true] {
        let dir = scratch(&format!("isolated_lyrics_{sqlite}"))
            .canonicalize()
            .unwrap();
        let file = track(&dir, "Song", &[]);
        let path = file.path.clone();
        let catalog = shelf(&dir, vec![file]);
        let catalogue_path = aede_core::store::catalog_path(&dir);
        aede_core::store::save_catalog_only(&catalog, &catalogue_path).unwrap();
        if sqlite {
            assert!(aede_core::store::sqlite::migrate(&dir).unwrap());
        }
        let source_path = aede_core::sources::sources_path(&dir);
        let analyses_path = aede_core::conclusions::conclusions_path(&dir);
        let unreadable = b"{ unreadable document";
        std::fs::write(&source_path, unreadable).unwrap();
        std::fs::write(&analyses_path, unreadable).unwrap();
        let reference = aede_core::user::EntityRef::of(
            &catalog,
            aede_core::model::EntityKind::Track,
            catalog.tracks[0].id,
        )
        .unwrap();
        for exact in [false, true] {
            let mut arguments = vec![
                "fetch".into(),
                "--lyrics".into(),
                format!("--data={}", dir.display()),
            ];
            let response = if exact {
                arguments.extend([
                    "--lyrics-choice=0".into(),
                    format!("--lyrics-track={}", reference.to_token()),
                    "--".into(),
                    path.clone(),
                ]);
                r#"[{"id":10,"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Synthetic line"}]"#
            } else {
                r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Synthetic line"}"#
            };
            let mut transport = Canned {
                answers: vec![Ok(response.into())],
                asked: vec![],
            };
            super::super::fetch::run_with(&Args::parse(arguments), &mut transport, &[]).unwrap();
            assert_eq!(transport.asked.len(), 1);
            assert!(dir.join("Song.lrc").is_file());
            std::fs::remove_file(dir.join("Song.lrc")).unwrap();
        }
        assert_eq!(std::fs::read(source_path).unwrap(), unreadable);
        assert_eq!(std::fs::read(analyses_path).unwrap(), unreadable);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn m1_resume_audit_exact_lyrics_choices_refuse_existing_words_without_replacing_them() {
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for existing in ["downloaded", "sidecar", "tag", "directory"] {
        let dir = scratch(&format!("resume_choice_{existing}"))
            .canonicalize()
            .unwrap();
        let music = dir.join("music");
        let data = dir.join("data");
        std::fs::create_dir(&music).unwrap();
        let fields = if existing == "tag" {
            vec![("lyrics", "Words retained in tags")]
        } else {
            Vec::new()
        };
        let file = track(&music, "Song", &fields);
        let audio_path = file.path.clone();
        let catalog = shelf(&music, vec![file]);
        let reference = aede_core::user::EntityRef::of(
            &catalog,
            aede_core::model::EntityKind::Track,
            catalog.tracks[0].id,
        )
        .unwrap()
        .to_token();
        let catalog_path = aede_core::store::catalog_path(&data);
        aede_core::store::save_catalog_only(&catalog, &catalog_path).unwrap();
        aede_core::sources::save(
            &aede_core::sources::Sources::default(),
            &aede_core::sources::sources_path(&data),
        )
        .unwrap();
        aede_core::user::save(
            &aede_core::user::UserData::default(),
            &aede_core::user::user_path(&data),
        )
        .unwrap();
        assert!(aede_core::store::sqlite::migrate(&data).unwrap());
        let selection = |choice: u64, scoped: bool| {
            let mut arguments = vec![
                "fetch".into(),
                "--lyrics".into(),
                format!("--lyrics-choice={choice}"),
                format!("--data={}", data.display()),
            ];
            if scoped {
                arguments.push(format!("--lyrics-track={reference}"));
            }
            arguments.extend(["--".into(), audio_path.clone()]);
            Args::parse(arguments)
        };
        let sidecar = aede_core::lyrics::sidecar_of(std::path::Path::new(&audio_path));
        match existing {
            "downloaded" => {
                let mut initial = Canned {
                    answers: vec![Ok(r#"{"id":11,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Blizzard of Ozz","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Previously selected words"}"#.into())],
                    asked: Vec::new(),
                };
                super::super::fetch::run_with(&selection(11, true), &mut initial, &[]).unwrap();
                assert_eq!(initial.asked.len(), 1);
                assert!(
                    std::fs::read_to_string(&sidecar)
                        .unwrap()
                        .contains("Previously selected words")
                );
            }
            "sidecar" => std::fs::write(&sidecar, "[00:01]User supplied words\n").unwrap(),
            "directory" => {
                std::fs::create_dir(&sidecar).unwrap();
                std::fs::write(sidecar.join("retained.txt"), b"retain this directory").unwrap();
            }
            _ => {}
        }
        let before = resume_filesystem::snapshot(&dir);
        for scoped in [false, true] {
            for choice in [0, 11] {
                let mut transport = Canned {
                    answers: Vec::new(),
                    asked: Vec::new(),
                };
                let answer =
                    super::super::fetch::run_with(&selection(choice, scoped), &mut transport, &[]);
                let refusal = answer.err().map(|error| error.to_string());
                actual.push((
                    existing,
                    scoped,
                    choice,
                    refusal
                        .as_ref()
                        .is_some_and(|error| error.contains("lyrics")),
                ));
                expected.push((existing, scoped, choice, true));
                assert!(transport.asked.is_empty(), "{existing}/{scoped}/{choice}");
                assert_eq!(
                    resume_filesystem::snapshot(&dir),
                    before,
                    "{existing}/{scoped}/{choice}"
                );
            }
        }
        for full in [false, true] {
            let mut arguments = vec![
                "fetch".into(),
                "--lyrics".into(),
                format!("--data={}", data.display()),
            ];
            if full {
                arguments.push("--full".into());
            }
            arguments.extend(["--".into(), audio_path.clone()]);
            let mut ordinary = Canned {
                answers: Vec::new(),
                asked: Vec::new(),
            };
            super::super::fetch::run_with(&Args::parse(arguments), &mut ordinary, &[]).unwrap();
            assert!(
                ordinary.asked.is_empty(),
                "the ordinary pass still skips {existing}/{full}"
            );
            assert_eq!(
                resume_filesystem::snapshot(&dir),
                before,
                "ordinary {existing}/{full}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    assert_eq!(
        actual, expected,
        "an explicit choice cannot report provider absence when retained words or a blocked destination prevent selection"
    );
}

#[test]
fn m1_strict_audit_lyrics_direct_lookup_uses_the_duration_sent_in_seconds() {
    struct LastSecond {
        duration_ms: u64,
        asked: Vec<String>,
    }
    impl Ask for LastSecond {
        fn get_json(&mut self, url: &str) -> Result<Json, Refusal> {
            self.asked.push(url.to_string());
            if url.starts_with(&format!("{}/get?", lrclib::WEB_SERVICE)) {
                assert!(url.ends_with(&format!("&duration={}", self.duration_ms / 1000)));
                let mut answer = Json::obj();
                answer.set("id", 20u32.into());
                answer.set("artistName", "Artist".into());
                answer.set("trackName", "Song".into());
                answer.set("duration", Json::Num(self.duration_ms as f64 / 1000.0));
                answer.set("instrumental", false.into());
                answer.set("plainLyrics", "Readable plain words".into());
                answer.set("syncedLyrics", Json::Null);
                Ok(answer)
            } else if url.starts_with(&format!("{}/search?", lrclib::WEB_SERVICE)) {
                Ok(Json::Arr(Vec::new()))
            } else {
                Err(Refusal::Missing)
            }
        }

        fn get_bytes(&mut self, _: &str) -> Result<Vec<u8>, Refusal> {
            panic!("lyrics do not request binary data")
        }
    }

    for (duration_ms, permitted) in [
        (0, false),
        (999, false),
        (1000, true),
        (3_599_999, true),
        (3_600_000, true),
        (3_600_001, true),
        (3_600_999, true),
        (3_601_000, false),
    ] {
        let target = Target {
            url: lrclib::get_url("Artist", "Song", "Album", duration_ms / 1000),
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration_ms,
            sidecar: Default::default(),
            path: Default::default(),
            source: PlaybackSource {
                size: 0,
                mtime: 0,
                mtime_ns: None,
            },
            hint: None,
        };
        for versions in [false, true] {
            let mut service = LastSecond {
                duration_ms,
                asked: Vec::new(),
            };
            let found = if versions {
                match version_lookup(&mut service, &target, duration_ms, 0, &[]).unwrap() {
                    Version::Found(found) => found,
                    Version::Options(_) => panic!("the search returns no choices"),
                }
            } else {
                lookup(&mut service, &target, &[]).unwrap()
            };
            let expected = if permitted {
                Found::Words(lrclib::Words::parse("Readable plain words".into()).unwrap())
            } else {
                Found::Nothing
            };
            assert_eq!(
                found, expected,
                "duration_ms={duration_ms}, versions={versions}"
            );
            assert_eq!(
                service.asked.iter().any(|url| url == &target.url),
                permitted
            );
        }
    }
}

#[test]
fn batch_lyrics_cannot_publish_direct_timings_beyond_the_current_track() {
    for (index, (plain, fallback, expected)) in [
        (
            "\"Readable plain fallback\"",
            Err(Refusal::Missing),
            Some("Readable plain fallback"),
        ),
        ("null", Err(Refusal::Missing), None),
        (
            "null",
            Ok(r#"{"provider":"kugou","lyrics":"[00:02]Compatible fallback"}"#.to_string()),
            Some("Compatible fallback"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = scratch(&format!("direct_timeline_{index}"));
        let mut file = track(&dir, "Song", &[]);
        file.tags.properties.duration_ms = Some(120_000);
        let audio_before = std::fs::read(&file.path).unwrap();
        let catalog = shelf(&dir, vec![file]);
        let direct = format!(
            r#"{{"id":20,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Blizzard of Ozz","duration":120,"instrumental":false,"plainLyrics":{plain},"syncedLyrics":"[03:10]Wrong timeline"}}"#
        );
        let mut transport = Canned {
            answers: vec![Ok(direct), Ok("[]".into()), fallback],
            asked: vec![],
        };
        run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
        let sidecar = dir.join("Song.lrc");
        match expected {
            Some(text) => {
                let saved = std::fs::read_to_string(&sidecar).unwrap();
                assert!(saved.contains(text));
                assert!(!saved.contains("Wrong timeline"));
            }
            None => assert!(!sidecar.exists()),
        }
        assert_eq!(transport.asked.len(), 3);
        assert_eq!(std::fs::read(dir.join("Song.flac")).unwrap(), audio_before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_queued_track_is_skipped_when_a_sidecar_appears_during_the_batch() {
    let dir = scratch("sidecar_added_before_queued_request");
    let catalog = shelf(
        &dir,
        vec![track(&dir, "First", &[]), track(&dir, "Second", &[])],
    );
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    assert_eq!(targets.len(), 2);
    let late_sidecar = targets[1].sidecar.with_extension("LRC");
    let mut transport = DuringLookup {
        transport: Canned {
            answers: vec![Ok(r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:03]Synthetic timed line"}"#.into())],
            asked: vec![],
        },
        change: Some(|| std::fs::write(&late_sidecar, "Local words").unwrap()),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
    assert_eq!(transport.transport.asked, [targets[0].url.as_str()]);
    assert_eq!(
        std::fs::read_to_string(&late_sidecar).unwrap(),
        "Local words"
    );
    assert!(targets[0].sidecar.is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn direct_lyrics_cannot_accept_another_title_performer_or_duration() {
    let dir = scratch("direct_signature");
    let mut file = track(&dir, "Song", &[]);
    file.tags.properties.duration_ms = Some(120_000);
    let catalog = shelf(&dir, vec![file]);
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    let target = &targets[0];
    for (field, invalid) in [
        ("trackName", Json::from("Song (Live)")),
        ("artistName", Json::from("Another performer")),
        ("duration", Json::from(150u64)),
    ] {
        let mut answer = aede_core::json::parse(r#"{"id":20,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Blizzard of Ozz","duration":120,"instrumental":false,"plainLyrics":"Other recording's plain words","syncedLyrics":null}"#).unwrap();
        answer.set(field, invalid);
        let mut batch = Canned {
            answers: vec![Ok(answer.to_string_pretty())],
            asked: vec![],
        };
        assert!(
            lookup(&mut batch, target, &[]).is_err(),
            "batch accepted {field}"
        );
        assert_eq!(batch.asked.len(), 1);
        let mut exact = Canned {
            answers: vec![Ok("[]".into()), Ok(answer.to_string_pretty())],
            asked: vec![],
        };
        assert!(
            version_lookup(&mut exact, target, 120_000, 0, &[]).is_err(),
            "exact lookup accepted {field}"
        );
        assert_eq!(exact.asked.len(), 2);
    }
    assert!(!dir.join("Song.lrc").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_ambiguous_lyrics_notice_displays_the_track_title_literally() {
    let title = "Song\x1b]0;Injected\x07\r\nAnother line";
    assert_eq!(
        version_choices(title, 2),
        "Song\\u{1b}]0;Injected\\u{7}\\r\nAnother line — 2 compatible versions; no lyrics file written"
    );
}

#[test]
fn chooser_displays_the_earliest_nonempty_cue_on_an_unsorted_timeline() {
    let version = Candidate {
        id: 1,
        album: "Album".into(),
        duration_secs: 120,
        words: lrclib::Words::parse("[00:30]Later\n[00:02]\n[00:07]First words".into()).unwrap(),
    };
    let payload = result_payload("choose", &[version]);
    let row = &payload.get("versions").unwrap().as_arr().unwrap()[0];
    assert_eq!(row.field_u64("first_cue_ms"), Some(7000));
}

#[test]
fn a_track_that_already_has_words_is_never_asked_about() {
    // Neither one carrying them in its tags nor one with a `.lrc` beside it.
    // No request, no file, nothing — the same refusal the cover pass makes,
    // and for the same reason: overwriting what somebody wrote is not
    // something this should be able to do by accident.
    let dir = scratch("has_words");
    let with_tag = track(&dir, "Tagged", &[("lyrics", "All aboard")]);
    let mut with_sidecar = track(&dir, "Sidecarred", &[]);
    with_sidecar.sidecar = Some(dir.join("Sidecarred.lrc").to_string_lossy().to_string());
    std::fs::write(dir.join("Sidecarred.lrc"), "All aboard\n").unwrap();
    let catalog = shelf(&dir, vec![with_tag, with_sidecar]);

    let mut transport = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).expect("a run");
    assert!(transport.asked.is_empty(), "asked: {:?}", transport.asked);
}

#[test]
fn metadata_only_lyrics_do_not_hide_missing_or_readable_words_during_acquisition() {
    let dir = scratch("metadata_only_tag");
    let headers = "[ar:Fixture]\n[ti:Header only]\n[by:Fixture editor]\n[offset:10]";
    let files = vec![
        track(&dir, "Header only", &[("lyrics", headers)]),
        track(&dir, "Plain words", &[("lyrics", "A retained line")]),
        track(&dir, "Timed clearing", &[("lyrics", "[00:01]")]),
        track(&dir, "Existing sidecar", &[("lyrics", headers)]),
    ];
    let audio_before: Vec<_> = files
        .iter()
        .map(|file| (file.path.clone(), std::fs::read(&file.path).unwrap()))
        .collect();
    let existing_sidecar = dir.join("Existing sidecar.lrc");
    std::fs::write(&existing_sidecar, "Existing words stay mine\n").unwrap();
    let catalog = shelf(&dir, files);
    let header_track = catalog
        .tracks
        .iter()
        .find(|track| track.title == "Header only")
        .unwrap();
    assert!(catalog.lyrics_of_track(header_track.id).is_none());
    let tags_before = catalog
        .files
        .iter()
        .map(|file| file.tags.clone())
        .collect::<Vec<_>>();
    let mut transport = Canned {
        answers: vec![Ok(CRAZY.to_string())],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
    assert_eq!(transport.asked.len(), 1);
    assert!(transport.asked[0].contains("Header%20only"));
    let acquired = dir.join("Header only.lrc");
    assert_eq!(
        aede_core::lyrics::read(&acquired).unwrap().text(),
        "All aboard"
    );
    assert!(!dir.join("Plain words.lrc").exists());
    assert!(!dir.join("Timed clearing.lrc").exists());
    assert_eq!(
        std::fs::read_to_string(&existing_sidecar).unwrap(),
        "Existing words stay mine\n"
    );
    let (targets, skipped) = survey(&catalog, &[], &crate::commands::fetch::EVERYTHING, false);
    assert!(
        targets.is_empty(),
        "the new sidecar suppresses another request"
    );
    assert_eq!(skipped.tagged, 2);
    assert_eq!(skipped.sidecar, 2);
    assert_eq!(
        catalog
            .files
            .iter()
            .map(|file| file.tags.clone())
            .collect::<Vec<_>>(),
        tags_before
    );
    for (path, bytes) in audio_before {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    let _ = std::fs::remove_dir_all(dir);

    for (name, answer, expected) in [
        (
            "plain_fallback",
            r#"{"instrumental":false,"plainLyrics":"Plain words remain intact","syncedLyrics":"[ar:Fixture]\n[ti:Title]"}"#,
            Some("Plain words remain intact\n"),
        ),
        (
            "metadata_response",
            r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":"[ar:Fixture]\n[ti:Title]"}"#,
            None,
        ),
        (
            "clearing_response",
            r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]"}"#,
            Some("[00:01]\n"),
        ),
    ] {
        let dir = scratch(name);
        let file = track(&dir, name, &[]);
        let audio_before = std::fs::read(&file.path).unwrap();
        let path = file.path.clone();
        let catalog = shelf(&dir, vec![file]);
        let mut transport = Canned {
            answers: vec![
                Ok(answer.into()),
                Err(Refusal::Missing),
                Err(Refusal::Missing),
            ],
            asked: Vec::new(),
        };
        run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
        assert_eq!(transport.asked.len(), 3);
        let sidecar = dir.join(format!("{name}.lrc"));
        if let Some(expected) = expected {
            assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), expected);
            assert!(aede_core::lyrics::read(&sidecar).is_some());
        } else {
            assert!(!sidecar.exists(), "metadata is not a completed lyrics file");
            let mut retry = Canned {
                answers: vec![Ok(CRAZY.into())],
                asked: Vec::new(),
            };
            run(&args(), &catalog, &mut retry, &[], &asked_for(&[])).unwrap();
            assert_eq!(retry.asked.len(), 1);
            assert_eq!(
                aede_core::lyrics::read(&sidecar).unwrap().text(),
                "All aboard"
            );
        }
        assert_eq!(std::fs::read(path).unwrap(), audio_before);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_track_without_duration_or_current_audio_is_not_asked_about() {
    let dir = scratch("unaskable");
    let mut no_length = track(&dir, "No length", &[]);
    no_length.tags.properties.duration_ms = None;
    std::fs::remove_file(&no_length.path).unwrap();
    let catalog = shelf(&dir, vec![no_length]);

    let mut transport = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).expect("a run");
    assert!(transport.asked.is_empty(), "asked: {:?}", transport.asked);
}

#[test]
fn an_answer_becomes_a_lrc_beside_its_track_and_nothing_else_is_touched() {
    let dir = scratch("written");
    let one = track(&dir, "Crazy Train", &[]);
    let audio = std::path::PathBuf::from(&one.path);
    let before = std::fs::read(&audio).expect("the audio");
    let catalog = shelf(&dir, vec![one]);

    let mut transport = Canned {
        answers: vec![Ok(CRAZY.to_string())],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).expect("a run");

    assert_eq!(transport.asked.len(), 1, "one request per track");
    assert!(
        transport.asked[0].contains("duration=296"),
        "the length is part of the question: {}",
        transport.asked[0]
    );

    let sidecar = dir.join("Crazy Train.lrc");
    let written = std::fs::read_to_string(&sidecar).expect("a lyrics file");
    assert!(written.starts_with("[00:12.00]All aboard"), "{written}");
    assert!(written.ends_with('\n'), "a text file ends with a newline");
    // **The audio is untouched.** The one thing this program never does.
    assert_eq!(std::fs::read(&audio).expect("the audio"), before);
}

#[test]
fn freshly_written_lyrics_are_not_requested_again_before_a_rescan() {
    let dir = scratch("resume");
    let catalog = shelf(&dir, vec![track(&dir, "Crazy Train", &[])]);
    let mut first = Canned {
        answers: vec![Ok(CRAZY.into())],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut first, &[], &asked_for(&[])).unwrap();
    let sidecar = dir.join("Crazy Train.lrc");
    let before = std::fs::read(&sidecar).unwrap();
    let mut retry = Canned {
        answers: Vec::new(),
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut retry, &[], &asked_for(&[])).unwrap();
    assert!(
        retry.asked.is_empty(),
        "the disk already has the successful answer"
    );
    assert_eq!(std::fs::read(sidecar).unwrap(), before);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn batch_lyrics_refuse_sources_changed_before_or_during_the_request() {
    for before_request in [true, false] {
        let dir = scratch(&format!("changed_batch_{before_request}"));
        let mut file = track(&dir, "Song", &[]);
        let path = std::path::PathBuf::from(&file.path);
        let identity = PlaybackSource::from_metadata(&std::fs::metadata(&path).unwrap()).unwrap();
        file.size = identity.size;
        file.mtime = identity.mtime;
        let catalog = shelf(&dir, vec![file]);
        let sidecar = aede_core::lyrics::sidecar_of(&path);
        if before_request {
            std::fs::write(&path, b"a different recording has replaced this file").unwrap();
        }
        let changed_path = path.clone();
        let mut transport = DuringLookup {
            transport: Canned {
                answers: vec![Ok(CRAZY.into())],
                asked: vec![],
            },
            change: (!before_request).then_some(move || {
                std::fs::write(
                    changed_path,
                    b"a different recording has replaced this file",
                )
                .unwrap();
            }),
        };
        run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
        assert!(
            !sidecar.exists(),
            "lyrics for the old recording were published beside its replacement"
        );
        assert_eq!(
            transport.transport.asked.len(),
            usize::from(!before_request)
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"a different recording has replaced this file"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_replaced_audio_file_cannot_receive_version_choices_for_its_previous_recording() {
    use super::super::fetch::Scope;

    let dir = scratch("changed_during_version_search")
        .canonicalize()
        .unwrap();
    let file = track(&dir, "Song", &[]);
    let paths = [file.path.clone()];
    let catalog = shelf(&dir, vec![file]);
    let scope = Scope::of(&catalog, &paths).unwrap();
    let mut asked = asked_for(&[]);
    asked.scope = &scope;
    let query = Args::parse([
        "fetch".into(),
        "--lyrics".into(),
        "--lyrics-choice=0".into(),
    ]);
    let response = r#"[
        {"id":1,"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:02]First version"},
        {"id":2,"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:03]Second version"}
    ]"#;
    let path = dir.join("Song.flac");
    let mut transport = DuringLookup {
        transport: Canned {
            answers: vec![Ok(response.into())],
            asked: vec![],
        },
        change: Some(move || {
            std::fs::write(path, b"a different recording has replaced this file").unwrap();
        }),
    };
    let error = run(&query, &catalog, &mut transport, &[], &asked).unwrap_err();
    assert!(error.to_string().contains("audio source changed"));
    assert_eq!(transport.transport.asked.len(), 1);
    assert!(!dir.join("Song.lrc").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[cfg(unix)]
fn a_replacement_with_the_same_length_and_modification_time_gets_no_sidecar() {
    let dir = scratch("same_metadata_replacement");
    let file = track(&dir, "Song", &[]);
    let path = PathBuf::from(&file.path);
    let sidecar = aede_core::lyrics::sidecar_of(&path);
    let before = std::fs::metadata(&path).unwrap();
    let expected = PlaybackSource::from_metadata(&before).unwrap();
    let catalog = shelf(&dir, vec![file]);
    let audio = vec![b'x'; before.len() as usize];
    let mut transport = DuringLookup {
        transport: Canned {
            answers: vec![Ok(CRAZY.into())],
            asked: vec![],
        },
        change: Some(move || {
            std::fs::rename(&path, path.with_extension("original")).unwrap();
            std::fs::write(&path, audio).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(before.modified().unwrap()))
                .unwrap();
            let after = std::fs::metadata(&path).unwrap();
            assert!(expected.matches_metadata(&after));
            assert!(!aede_core::scan::same_file_snapshot(&before, &after));
        }),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
    assert_eq!(transport.transport.asked.len(), 1);
    assert!(
        !sidecar.exists(),
        "lyrics would belong to the replaced recording"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_same_basename_audio_file_added_during_lookup_blocks_publication() {
    use super::super::fetch::Scope;

    for exact in [false, true] {
        let dir = scratch(&format!("shared_while_fetching_{exact}"))
            .canonicalize()
            .unwrap();
        let file = track(&dir, "Song", &[]);
        let paths = [file.path.clone()];
        let catalog = shelf(&dir, vec![file]);
        let scope = Scope::of(&catalog, &paths).unwrap();
        let mut asked = asked_for(&[]);
        asked.scope = &scope;
        let arguments = if exact {
            Args::parse([
                "fetch".into(),
                "--lyrics".into(),
                "--lyrics-choice=0".into(),
            ])
        } else {
            args()
        };
        let response = if exact {
            r#"[{"id":1,"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:02]Synthetic line"}]"#
        } else {
            CRAZY
        };
        let other = dir.join("Song.wav");
        let added = other.clone();
        let mut transport = DuringLookup {
            transport: Canned {
                answers: vec![Ok(response.into())],
                asked: vec![],
            },
            change: Some(move || std::fs::write(added, b"Another recording").unwrap()),
        };
        let result = run(&arguments, &catalog, &mut transport, &[], &asked);
        if exact {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("share the lyrics destination")
            );
        } else {
            result.unwrap();
        }
        assert_eq!(transport.transport.asked.len(), 1);
        assert!(!dir.join("Song.lrc").exists());
        assert_eq!(std::fs::read(other).unwrap(), b"Another recording");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn insufficient_durations_without_current_audio_cannot_match_lyrics() {
    let dir = scratch("zero_length");
    let files = [0, 999]
        .into_iter()
        .map(|duration| {
            let mut file = track(&dir, &format!("Track {duration}"), &[]);
            file.tags.properties.duration_ms = Some(duration);
            std::fs::remove_file(&file.path).unwrap();
            file
        })
        .collect();
    let catalog = shelf(&dir, files);
    let (targets, skipped) = survey(&catalog, &[], &crate::commands::fetch::EVERYTHING, false);
    assert!(targets.is_empty());
    assert_eq!(skipped.unaskable, 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_that_appeared_while_the_run_was_working_is_left_alone() {
    // The survey and the writing are separated by a network. A `.lrc` dropped
    // in by hand, or by a second copy of this program, must not be overwritten
    // by an answer that was asked for before it existed.
    let dir = scratch("raced");
    let one = track(&dir, "Crazy Train", &[]);
    let catalog = shelf(&dir, vec![one]);
    let sidecar = dir.join("Crazy Train.lrc");
    std::fs::write(&sidecar, "mine, thanks\n").expect("a file");

    let mut transport = Canned {
        answers: vec![Ok(CRAZY.to_string())],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).expect("a run");
    assert_eq!(
        std::fs::read_to_string(&sidecar).expect("still there"),
        "mine, thanks\n"
    );
}

#[test]
fn publication_preserves_a_new_adjacent_sidecar_with_different_extension_casing() {
    let dir = scratch("alternate_sidecar_during_request");
    let destination = dir.join("Song.lrc");
    let existing = dir.join("Song.LrC");
    let original = "[00:01]User supplied words\n";
    std::fs::write(&existing, original).unwrap();

    let error = write_beside(&destination, "[00:03]Provider words").unwrap_err();
    assert!(error.contains("was left alone"), "{error}");
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), original);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_occupied_mixed_case_lyrics_path_prevents_fetch_and_publication() {
    let dir = scratch("mixed_case_sidecar_blocker");
    let catalog = shelf(&dir, vec![track(&dir, "Song", &[])]);
    let blocker = dir.join("Song.LrC");
    let destination = dir.join("Song.lrc");
    std::fs::create_dir(&blocker).unwrap();
    let mut transport = Canned {
        answers: vec![Ok(CRAZY.into())],
        asked: vec![],
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).unwrap();
    assert!(transport.asked.is_empty());
    assert!(write_beside(&destination, "[00:03]Synthetic line").is_err());
    assert!(blocker.is_dir());
    assert!(!destination.is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_service_that_has_nothing_is_not_a_failure() {
    // A library of any size holds plenty LRCLIB has never seen: it answers
    // 404, and a run that called that a failure would describe a working
    // service as broken.
    let dir = scratch("missing");
    let one = track(&dir, "Crazy Train", &[]);
    let catalog = shelf(&dir, vec![one]);

    let mut transport = Canned {
        answers: vec![
            Err(Refusal::Missing),
            Ok("[]".into()),
            Err(Refusal::Missing),
        ],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).expect("a run");
    assert!(!dir.join("Crazy Train.lrc").exists(), "nothing was written");
    assert_eq!(transport.asked.len(), 3);
}

#[test]
fn an_instrumental_writes_no_file() {
    // The service knows the recording and says it has no words. Writing an
    // empty `.lrc` for it would put a claim on somebody's disk that nobody
    // made, and would then hide the track from every later run.
    let dir = scratch("instrumental");
    let one = track(&dir, "Crazy Train", &[]);
    let catalog = shelf(&dir, vec![one]);

    let mut transport = Canned {
        answers: vec![Ok(
            r#"{"instrumental":true,"plainLyrics":"","syncedLyrics":null}"#.to_string(),
        )],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&[])).expect("a run");
    assert!(!dir.join("Crazy Train.lrc").exists());
}

#[test]
fn a_dry_run_asks_nothing_and_writes_nothing() {
    let dir = scratch("dry");
    let one = track(&dir, "Crazy Train", &[]);
    let catalog = shelf(&dir, vec![one]);

    let mut asked = asked_for(&[]);
    asked.dry_run = true;
    let mut transport = Canned {
        answers: vec![Ok(CRAZY.to_string())],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked).expect("a run");
    assert!(transport.asked.is_empty(), "asked: {:?}", transport.asked);
    assert!(!dir.join("Crazy Train.lrc").exists());
}

#[test]
fn a_name_given_to_the_pass_narrows_it_instead_of_being_swallowed() {
    // The fault this program has made four times: a command taking a word and
    // answering as though nothing had been typed.
    let dir = scratch("named");
    let catalog = shelf(
        &dir,
        vec![
            track(&dir, "Crazy Train", &[]),
            track(&dir, "Mr Crowley", &[]),
        ],
    );

    let names = vec!["crowley".to_string()];
    let mut transport = Canned {
        answers: vec![Ok(CRAZY.to_string())],
        asked: Vec::new(),
    };
    run(&args(), &catalog, &mut transport, &[], &asked_for(&names)).expect("a run");
    assert_eq!(transport.asked.len(), 1, "asked: {:?}", transport.asked);
    assert!(
        transport.asked[0].contains("Mr%20Crowley"),
        "the word chose which: {}",
        transport.asked[0]
    );
}

#[test]
fn a_folder_narrows_the_pass_to_the_tracks_under_it() {
    // The pass a folder was asked for first, and the case a name cannot
    // answer: both tracks are credited to the same person, so nothing but
    // *where they are* tells them apart.
    // Canonical, as `aede scan` files its roots: on macOS the temp folder is
    // reached through a link, and a catalog filed under the unresolved
    // spelling is one the program cannot build. See `docs/design/paths.md`.
    let dir = super::super::canonical(&scratch("folder"));
    let one = dir.join("Revenge");
    let other = dir.join("Blizzard of Ozz");
    std::fs::create_dir_all(&one).expect("a folder");
    std::fs::create_dir_all(&other).expect("a folder");
    let catalog = shelf(
        &dir,
        vec![
            track(&one, "Slaves of Rot", &[]),
            track(&other, "Crazy Train", &[]),
        ],
    );

    let scope = crate::commands::fetch::Scope::of(&catalog, &[one.to_string_lossy().to_string()])
        .expect("a folder the catalog holds");
    let (targets, _) = survey(&catalog, &[], &scope, false);
    assert_eq!(
        targets.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        vec!["Slaves of Rot"]
    );

    // And without one, the whole shelf — the folder narrowed it, nothing else.
    let (all, _) = survey(&catalog, &[], &crate::commands::fetch::EVERYTHING, false);
    assert_eq!(all.len(), 2);
}

#[test]
fn a_removed_catalogued_sidecar_does_not_hide_missing_lyrics_from_acquisition() {
    let cases = [
        ("removed", true, false, "absent"),
        ("removed_uppercase", true, true, "absent"),
        ("never_present", false, false, "absent"),
        ("present", true, false, "file"),
        ("present_uppercase", true, true, "file"),
        ("present_uppercase_unremembered", false, true, "file"),
        ("present_unremembered", false, false, "file"),
        ("directory", true, false, "directory"),
        ("directory_unremembered", false, false, "directory"),
    ];
    #[cfg(unix)]
    let cases = cases.into_iter().chain([
        ("dangling_link", true, false, "link"),
        ("dangling_link_unremembered", false, false, "link"),
    ]);
    for (name, remembered, uppercase, kind) in cases {
        for again in [false, true] {
            let dir = scratch(&format!("{name}_{again}"));
            let mut file = track(&dir, "Retry Track", &[]);
            let audio = include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../aede-core/tests/fixtures/track.flac"
            ));
            std::fs::write(&file.path, audio).unwrap();
            let source =
                PlaybackSource::from_metadata(&std::fs::metadata(&file.path).unwrap()).unwrap();
            file.size = source.size;
            file.mtime = source.mtime;
            let canonical = aede_core::lyrics::sidecar_of(std::path::Path::new(&file.path));
            let sidecar = canonical.with_extension(if uppercase { "LRC" } else { "lrc" });
            let original = "[00:01]Words supplied by the user\n";
            if remembered {
                std::fs::write(&sidecar, original).unwrap();
                file.sidecar = Some(sidecar.to_string_lossy().into_owned());
                std::fs::remove_file(&sidecar).unwrap();
            }
            match kind {
                "file" => std::fs::write(&sidecar, original).unwrap(),
                "directory" => std::fs::create_dir(&sidecar).unwrap(),
                #[cfg(unix)]
                "link" => std::os::unix::fs::symlink(dir.join("absent_target"), &sidecar).unwrap(),
                _ => {}
            }
            let catalog = shelf(&dir, vec![file]);
            let catalog_path = aede_core::store::catalog_path(&dir.join("data"));
            aede_core::store::save(&catalog, &catalog_path).unwrap();
            let catalog_before = std::fs::read(&catalog_path).unwrap();
            let tags_before = catalog.files[0].tags.clone();
            let mut transport = Canned {
                answers: vec![Ok(CRAZY.into())],
                asked: Vec::new(),
            };
            let mut asked = asked_for(&[]);
            asked.again = again;
            run(&args(), &catalog, &mut transport, &[], &asked).unwrap();
            if kind == "absent" {
                assert_eq!(
                    transport.asked.len(),
                    1,
                    "{name}/{again}: a removed path is not existing lyrics"
                );
                assert_eq!(
                    aede_core::lyrics::read(&canonical).unwrap().text(),
                    "All aboard"
                );
                let words_before = std::fs::read(&canonical).unwrap();
                let mut retry = Canned {
                    answers: Vec::new(),
                    asked: Vec::new(),
                };
                run(&args(), &catalog, &mut retry, &[], &asked).unwrap();
                assert!(retry.asked.is_empty(), "a successful retry is reused");
                assert_eq!(std::fs::read(&canonical).unwrap(), words_before);
            } else {
                assert!(transport.asked.is_empty(), "{name}/{again}");
                match kind {
                    "file" => assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), original),
                    "directory" => assert!(sidecar.is_dir()),
                    #[cfg(unix)]
                    "link" => assert_eq!(
                        std::fs::read_link(&sidecar).unwrap(),
                        dir.join("absent_target")
                    ),
                    _ => unreachable!(),
                }
            }
            assert_eq!(std::fs::read(&catalog.files[0].path).unwrap(), audio);
            assert_eq!(catalog.files[0].tags, tags_before);
            assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_before);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn lyrics_album_names_select_tracks_without_bypassing_folder_or_existing_words() {
    let dir = crate::commands::canonical(&scratch("album_selection"));
    let first = dir.join("first");
    let second = dir.join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    let mut other = track(&second, "Another Song", &[]);
    for (field, value) in [
        ("artist", "Other Performer"),
        ("albumartist", "Other Performer"),
        ("album", "Other Album"),
    ] {
        other.tags.fields.insert(field.into(), vec![value.into()]);
    }
    let catalog = shelf(
        &dir,
        vec![
            track(&first, "Crazy Train", &[]),
            track(
                &first,
                "Saved Song",
                &[("lyrics", "[00:01]Already supplied")],
            ),
            other,
        ],
    );
    for (name, expected, tagged) in [
        ("blizzard of ozz", vec!["Crazy Train"], 1),
        ("ozzy osbourne", vec!["Crazy Train"], 1),
        ("crazy train", vec!["Crazy Train"], 0),
        ("nobody here", Vec::new(), 0),
    ] {
        let (targets, skipped) = survey(
            &catalog,
            &[name.into()],
            &crate::commands::fetch::EVERYTHING,
            false,
        );
        assert_eq!(
            targets
                .iter()
                .map(|target| target.title.as_str())
                .collect::<Vec<_>>(),
            expected,
            "name {name}"
        );
        assert_eq!(skipped.tagged, tagged);
    }
    let scope =
        crate::commands::fetch::Scope::of(&catalog, &[second.to_string_lossy().into_owned()])
            .unwrap();
    for (name, expected) in [("blizzard of ozz", 0), ("other album", 1)] {
        assert_eq!(
            survey(&catalog, &[name.into()], &scope, false).0.len(),
            expected
        );
    }
    let sidecar = first.join("Crazy Train.lrc");
    let words = "[00:01]Words retained on disk\n";
    std::fs::write(&sidecar, words).unwrap();
    let (targets, skipped) = survey(
        &catalog,
        &["blizzard of ozz".into()],
        &crate::commands::fetch::EVERYTHING,
        false,
    );
    assert!(targets.is_empty());
    assert_eq!(skipped.sidecar, 1);
    assert_eq!(skipped.tagged, 1);
    assert_eq!(std::fs::read_to_string(sidecar).unwrap(), words);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn isolated_sacd_tracks_cannot_publish_lyrics_to_one_shared_file_sidecar() {
    let dir = scratch("sacd_tracks");
    let source = track(&dir, "Track", &[]);
    let mut catalog = shelf(&dir, vec![source]);
    catalog.tracks[0].sacd = Some(aede_core::sacd::Selection {
        area: 0,
        track: 0,
        first_frame: 150,
        frames: 22200,
    });
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    assert!(
        targets.is_empty(),
        "per-track lyrics need their own destination before any provider request"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn synchronized_alternatives_win_before_plain_text_is_saved() {
    let target = Target {
        url: lrclib::get_url("Artist", "Song", "Album", 120),
        artist: "Artist".into(),
        title: "Song".into(),
        album: "Album".into(),
        duration_ms: 120_000,
        sidecar: std::path::PathBuf::new(),
        path: std::path::PathBuf::new(),
        source: PlaybackSource {
            size: 0,
            mtime: 0,
            mtime_ns: None,
        },
        hint: None,
    };
    let plain = r#"{"instrumental":false,"plainLyrics":"plain fallback","syncedLyrics":null}"#;
    let clearing = r#"{"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]\n[00:02]"}"#;
    let compatible = r#"[{"artistName":"Artist","trackName":"Song","albumName":"Album","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]LRCLIB alternative"}]"#;
    let better = r#"{"provider":"kugou","lyrics":"[00:02]Second source"}"#;
    for (answers, expected, count) in [
        (
            vec![Ok(plain.into()), Ok(compatible.into())],
            "[by:Aède via LRCLIB]\n[00:01]LRCLIB alternative",
            2,
        ),
        (
            vec![Ok(clearing.into()), Ok(compatible.into())],
            "[by:Aède via LRCLIB]\n[00:01]LRCLIB alternative",
            2,
        ),
        (
            vec![Ok(clearing.into()), Ok("[]".into()), Err(Refusal::Missing)],
            "[00:01]\n[00:02]",
            3,
        ),
        (
            vec![Err(Refusal::Missing), Ok("[]".into()), Ok(better.into())],
            "[by:Aède via Better Lyrics / Kugou]\n[00:02]Second source",
            3,
        ),
        (
            vec![
                Ok(plain.into()),
                Ok("[]".into()),
                Err(Refusal::Failed("HTTP 401: cache miss".into())),
            ],
            "plain fallback",
            3,
        ),
    ] {
        let mut transport = Canned {
            answers,
            asked: vec![],
        };
        let Found::Words(words) = lookup(&mut transport, &target, &[]).unwrap() else {
            panic!()
        };
        assert_eq!(words.text, expected);
        assert_eq!(transport.asked.len(), count);
        assert!(transport.asked[1].contains("/search?"));
        if count == 3 {
            assert!(
                transport.asked[2].starts_with("https://api.betterlyrics.org/kugou/getLyrics?")
            );
        }
    }
    let mut transport = Canned {
        answers: vec![Ok(plain.into()), Err(Refusal::TooManyRequests)],
        asked: vec![],
    };
    assert_eq!(
        lookup(&mut transport, &target, &[]),
        Err(Refusal::TooManyRequests)
    );
    assert_eq!(transport.asked.len(), 2);

    let misaligned = r#"{"id":20,"artistName":"Artist","trackName":"Song","albumName":"Album","duration":120,"instrumental":false,"plainLyrics":"Plain fallback","syncedLyrics":"[03:10]Wrong timeline"}"#;
    let at_input_limit = format!(
        "[00:02]{}\n",
        "x".repeat(aede_core::lyrics::MAX_INPUT_BYTES - 8)
    );
    let mut better_at_limit = Json::obj();
    better_at_limit.set("provider", "kugou".into());
    better_at_limit.set("lyrics", at_input_limit.into());
    for (fallback, expected) in [
        (
            Ok(better.into()),
            "[by:Aède via Better Lyrics / Kugou]\n[00:02]Second source",
        ),
        (Err(Refusal::Missing), "Plain fallback"),
        (Ok(better_at_limit.to_string_compact()), "Plain fallback"),
    ] {
        let mut transport = Canned {
            answers: vec![Ok("[]".into()), Ok(misaligned.into()), fallback],
            asked: vec![],
        };
        let Version::Found(Found::Words(words)) =
            version_lookup(&mut transport, &target, 120_000, 0, &[]).unwrap()
        else {
            panic!("the usable lyrics should survive an invalid LRCLIB timeline");
        };
        assert_eq!(words.text, expected);
        assert_eq!(transport.asked.len(), 3);
    }

    for (fallback, expected) in [
        (
            Ok(better.into()),
            "[by:Aède via Better Lyrics / Kugou]\n[00:02]Second source",
        ),
        (
            Err(Refusal::Missing),
            "[by:Aède via LRCLIB]\n[00:01]\n[00:02]",
        ),
    ] {
        let mut transport = Canned {
            answers: vec![Ok("[]".into()), Ok(clearing.into()), fallback],
            asked: vec![],
        };
        let Version::Found(Found::Words(words)) =
            version_lookup(&mut transport, &target, 120_000, 0, &[]).unwrap()
        else {
            panic!("a clearing-only direct answer should allow a timed fallback");
        };
        assert_eq!(words.text, expected);
        assert_eq!(transport.asked.len(), 3);
    }

    for direct in [
        r#"{"instrumental":false,"plainLyrics":"Plain fallback","syncedLyrics":"[00:02]Exact timing"}"#,
        r#"{"artistName":"Artist","trackName":"Song","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:02]Exact timing"}"#,
    ] {
        let mut transport = Canned {
            answers: vec![Ok("[]".into()), Ok(direct.into())],
            asked: vec![],
        };
        let Version::Found(Found::Words(words)) =
            version_lookup(&mut transport, &target, 120_000, 0, &[]).unwrap()
        else {
            panic!("a usable exact answer does not need a selectable provider ID");
        };
        assert!(words.synced);
        assert_eq!(words.text, "[by:Aède via LRCLIB]\n[00:02]Exact timing");
        assert_eq!(transport.asked.len(), 2);
    }
}

#[test]
fn an_unreadable_search_reply_cannot_report_a_missing_lyric() {
    let dir = scratch("malformed_lyrics_search");
    let catalog = shelf(&dir, vec![track(&dir, "Song", &[])]);
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, false);
    let target = &targets[0];
    for malformed in [
        r#"{"message":"temporarily unavailable"}"#,
        r#"[{"message":"temporarily unavailable"}]"#,
        r#"[{"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":[]}]"#,
        r#"[{"artistName":"Ozzy Osbourne","trackName":"Song","duration":-10,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Synthetic line"}]"#,
        r#"[
            {"id":5,"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Synthetic line"},
            {"id":5,"artistName":"Ozzy Osbourne","trackName":"Song","duration":296,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:03]Synthetic line"}
        ]"#,
    ] {
        let mut chooser = Canned {
            answers: vec![Ok(malformed.into())],
            asked: vec![],
        };
        assert!(matches!(
            version_lookup(&mut chooser, target, 0, 0, &[]),
            Err(Refusal::Failed(_))
        ));
        assert_eq!(chooser.asked.len(), 1);
        let mut batch = Canned {
            answers: vec![
                Err(Refusal::Missing),
                Ok(malformed.into()),
                Err(Refusal::Missing),
            ],
            asked: vec![],
        };
        assert!(matches!(
            lookup(&mut batch, target, &[]),
            Err(Refusal::Failed(_))
        ));
        assert_eq!(batch.asked.len(), 3);

        let plain = r#"{"instrumental":false,"plainLyrics":"plain fallback","syncedLyrics":null}"#;
        let mut batch = Canned {
            answers: vec![
                Ok(plain.into()),
                Ok(malformed.into()),
                Err(Refusal::Missing),
            ],
            asked: vec![],
        };
        let Found::Words(words) = lookup(&mut batch, target, &[]).unwrap() else {
            panic!("retain the usable direct answer");
        };
        assert_eq!(words.text, "plain fallback");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn track_version_lookup_uses_missing_duration_from_file_before_musicbrainz() {
    let dir = scratch("duration_fallback");
    let mut file = track(
        &dir,
        "Song",
        &[(
            "musicbrainz_recordingid",
            "3a596a84-3060-4c0b-9769-b91fb8d35163",
        )],
    );
    // A valid FLAC STREAMINFO with 96,000 samples at 48 kHz.
    let mut bytes = b"fLaC\x80\x00\x00\x22".to_vec();
    bytes.resize(42, 0);
    let info = (48_000_u64 << 44) | (1_u64 << 41) | (15_u64 << 36) | 96_000;
    bytes[18..26].copy_from_slice(&info.to_be_bytes());
    std::fs::write(&file.path, bytes).unwrap();
    let metadata = std::fs::metadata(&file.path).unwrap();
    let source = PlaybackSource::from_metadata(&metadata).unwrap();
    file.size = source.size;
    file.mtime = source.mtime;
    file.tags.properties.duration_ms = None;
    let mut catalog = shelf(&dir, vec![file]);
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, true);
    let target = &targets[0];
    let mut transport = Canned {
        answers: vec![],
        asked: vec![],
    };
    assert_eq!(
        duration(&mut transport, target, target.hint.as_ref().unwrap(), &[]).unwrap(),
        2_000
    );
    assert!(transport.asked.is_empty());

    // If no duration is readable, the exact recording is consulted.
    std::fs::write(&target.path, b"no interpretable audio header").unwrap();
    let metadata = std::fs::metadata(&target.path).unwrap();
    let source = PlaybackSource::from_metadata(&metadata).unwrap();
    catalog.files[0].size = source.size;
    catalog.files[0].mtime = source.mtime;
    let (targets, _) = survey(&catalog, &[], &super::super::fetch::EVERYTHING, true);
    let target = &targets[0];
    transport.answers.push(Ok(
        r#"{"id":"3a596a84-3060-4c0b-9769-b91fb8d35163","length":120000}"#.into(),
    ));
    assert_eq!(
        duration(&mut transport, target, target.hint.as_ref().unwrap(), &[]).unwrap(),
        120_000
    );
    assert_eq!(transport.asked.len(), 1);
    assert!(transport.asked[0].contains("/recording/3a596a84"));
    transport.answers.push(Ok(
        r#"{"id":"22222222-2222-4222-8222-222222222222","length":125000}"#.into(),
    ));
    assert_eq!(
        duration(&mut transport, target, target.hint.as_ref().unwrap(), &[]).unwrap(),
        125_000,
        "an exact recording lookup may return its merged canonical identity"
    );
    assert_eq!(transport.asked.len(), 2);
    assert!(transport.asked[1].contains("/recording/3a596a84"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_single_timed_match_still_requires_confirmation_without_a_duration() {
    let target = Target {
        url: lrclib::get_url("Artist", "Song", "Album", 0),
        title: "Song".into(),
        artist: "Artist".into(),
        album: "Album".into(),
        duration_ms: 0,
        sidecar: std::path::PathBuf::new(),
        path: std::path::PathBuf::new(),
        source: PlaybackSource {
            size: 0,
            mtime: 0,
            mtime_ns: None,
        },
        hint: None,
    };
    let mut transport = Canned {
        answers: vec![Ok(r#"[{"id":20,"artistName":"Artist","trackName":"Song","albumName":"Album","duration":122.5,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Words"}]"#.into())],
        asked: vec![],
    };
    match version_lookup(&mut transport, &target, 0, 0, &[]).unwrap() {
        Version::Options(matches) => assert_eq!(matches[0].id, 20),
        Version::Found(_) => {
            panic!("a lone search hit without a known duration requires confirmation")
        }
    }
    assert_eq!(transport.asked.len(), 1);
    transport.answers.push(Ok("[]".into()));
    assert!(matches!(
        version_lookup(&mut transport, &target, 0, 0, &[]).unwrap(),
        Version::Found(Found::Nothing)
    ));
    assert_eq!(
        transport.asked.len(),
        2,
        "unknown durations should not reach the optional cache"
    );
}

#[test]
fn track_lyrics_wait_for_explicit_choice_and_revalidate_it_before_save() {
    for migrated in [false, true] {
        let dir = scratch(&format!("choose_{migrated}"))
            .canonicalize()
            .unwrap();
        let mut file = track(&dir, "Song", &[]);
        let info = PlaybackSource::from_metadata(&std::fs::metadata(&file.path).unwrap()).unwrap();
        file.size = info.size;
        file.mtime = info.mtime;
        file.tags.properties.duration_ms = Some(120_000);
        let path = file.path.clone();
        let catalog = shelf(&dir, vec![file]);
        let reference = aede_core::user::EntityRef::of(
            &catalog,
            aede_core::model::EntityKind::Track,
            catalog.tracks[0].id,
        )
        .unwrap();
        aede_core::store::save_catalog_only(&catalog, &aede_core::store::catalog_path(&dir))
            .unwrap();
        if migrated {
            assert!(aede_core::store::sqlite::migrate(&dir).unwrap());
        }
        let sidecar = aede_core::lyrics::sidecar_of(std::path::Path::new(&path));
        let answer = r#"[
      {"id":10,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Blizzard of Ozz","duration":120,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:01]Album timing"},
      {"id":11,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Another edition","duration":121,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:02]Alt timing"},
      {"id":12,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Different take","duration":200,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:03]Other take"}
    ]"#;
        let different_take = r#"{"id":12,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Different take","duration":200,"instrumental":false,"plainLyrics":null,"syncedLyrics":"[00:03]Other take"}"#;
        let selected = r#"{"id":11,"artistName":"Ozzy Osbourne","trackName":"Song","albumName":"Another edition","duration":121,"instrumental":false,"plainLyrics":null,"syncedLyrics":"\ufeff[00:02]Alt timing"}"#;
        for (choice, response, success) in [
            (0, answer, true),
            (12, different_take, false),
            (11, selected, true),
        ] {
            let args = Args::parse(vec![
                "fetch".into(),
                "--lyrics".into(),
                format!("--lyrics-choice={choice}"),
                format!("--lyrics-track={}", reference.to_token()),
                format!("--data={}", dir.display()),
                "--".into(),
                path.clone(),
            ]);
            let mut transport = Canned {
                answers: vec![Ok(response.into())],
                asked: vec![],
            };
            let verdict = super::super::fetch::run_with(&args, &mut transport, &[]);
            assert_eq!(
                verdict.is_ok(),
                success,
                "choice {choice}: {verdict:?}; {:?}",
                transport.asked
            );
            assert_eq!(transport.asked.len(), 1);
            if choice != 0 {
                assert!(transport.asked[0].ends_with(&format!("/get/{choice}")));
            }
            if choice != 11 {
                assert!(!sidecar.exists());
            }
        }
        let words = std::fs::read_to_string(sidecar).unwrap();
        let lines = aede_core::lyrics::parse(&words);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at_ms, Some(2000));
        assert_eq!(lines[0].text, "Alt timing");
        assert_eq!(std::fs::read(&path).unwrap(), b"not really audio");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
