//! Local diagnostic output keeps its pagination and literal display contracts.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use aede_core::model::{self, ScannedFile};
use aede_core::{json, store, tags};

struct Library(PathBuf);

impl Library {
    fn new(files: Vec<ScannedFile>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "aede-doctor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        store::save(
            &model::build(files, vec!["/music".into()], 1, &[]),
            &store::catalog_path(&directory),
        )
        .unwrap();
        Self(directory)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command
            .arg("doctor")
            .arg("--data")
            .arg(&self.0)
            .args(args)
            .env("NO_COLOR", "1");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn track(album: &str) -> ScannedFile {
    let mut tags = tags::RawTags::default();
    for (key, value) in [
        ("album", album),
        ("artist", "A"),
        ("title", album),
        ("tracknumber", "1"),
        ("date", "2020"),
    ] {
        tags.insert(key, value);
    }
    tags.properties.codec = "flac".into();
    tags.properties.lossless = true;
    tags.properties.duration_ms = Some(1000);
    ScannedFile {
        path: format!("/music/{album}/01.flac"),
        size: 1,
        mtime: 1,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    }
}

#[test]
fn acoustic_matches_keep_the_json_type_and_explain_the_evidence() {
    let mut files = vec![track("First album"), track("Second album")];
    for file in &mut files {
        file.fingerprint = Some(aede_core::fingerprint::Fingerprint {
            data: "AQAAcxUmUaEk".into(),
            seconds: 1,
        });
    }
    let library = Library::new(files);
    let human = library.text(&["--all"]);
    assert!(human.contains("matching acoustic fingerprint"), "{human}");
    assert!(!human.contains("recoverable"), "{human}");

    let output = library.text(&["--json", "--all"]);
    let report = json::parse(&output).unwrap();
    let acoustic = report
        .as_arr()
        .unwrap()
        .iter()
        .find(|issue| issue.field_str("type").as_deref() == Some("the same audio"))
        .unwrap();
    let detail = acoustic.field_str("detail").unwrap();
    assert!(
        detail.contains("2 files share an acoustic fingerprint"),
        "{detail}"
    );
    assert!(!detail.contains("recoverable"), "{detail}");
}

#[test]
fn doctor_zero_disc_tags_agree_in_human_and_json_reports_without_rewriting_stores() {
    let mut files = Vec::new();
    for (album, numbers) in [("Complete", [1, 2]), ("Incomplete", [1, 3])] {
        for (index, number) in numbers.into_iter().enumerate() {
            let mut scanned = track(album);
            scanned.path = format!("/music/{album}/{index:02}.flac");
            scanned.tags.fields.remove("title");
            scanned.tags.insert("title", format!("Song {number}"));
            scanned.tags.fields.remove("tracknumber");
            scanned
                .tags
                .insert("tracknumber", format!("{number}/{}", numbers[1]));
            scanned.tags.insert(
                "discnumber",
                if album == "Complete" && index == 1 {
                    "1/1"
                } else {
                    "0/1"
                },
            );
            files.push(scanned);
        }
    }
    let catalog = model::build(files, vec!["/music".into()], 100, &[]);
    let expected = "\"Incomplete\" disc 1: missing tracks 2";
    let mut failures = Vec::new();
    for backend in [store::CATALOG_FILE, store::sqlite::FILE] {
        let library = Library::new(Vec::new());
        store::save_catalog_only(&catalog, &library.0.join(backend)).unwrap();
        assert_eq!(store::catalog_path(&library.0), library.0.join(backend));
        let snapshots: Vec<_> = [
            store::CATALOG_FILE,
            store::sqlite::FILE,
            "conclusions.json",
            "user.json",
            "sources.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.0.join(name)).ok()))
        .collect();
        let report = json::parse(&library.text(&["--all", "--json"])).unwrap();
        let details: Vec<_> = report
            .as_arr()
            .unwrap()
            .iter()
            .filter(|row| row.get("type").and_then(json::Json::as_str) == Some("incomplete album"))
            .map(|row| row.get("detail").and_then(json::Json::as_str).unwrap())
            .collect();
        if details != [expected] {
            failures.push(format!(
                "{backend}: zero-disc JSON report invented gaps: {details:?}"
            ));
        }
        let human = library.text(&["--all"]);
        if !human.contains(expected) || human.contains("disc 0") || human.contains("missing disc 1")
        {
            failures.push(format!(
                "{backend}: zero-disc human report invented gaps: {human}"
            ));
        }
        for (name, bytes) in snapshots {
            assert_eq!(
                std::fs::read(library.0.join(name)).ok(),
                bytes,
                "doctor changed {name}"
            );
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn severity_filter_and_pagination_select_the_same_human_and_json_issues() {
    let library = Library::new(["Alpha", "Beta", "Gamma"].map(track).to_vec());
    let full = json::parse(&library.text(&["--severity=info", "--all", "--json"])).unwrap();
    let page =
        json::parse(&library.text(&["--severity=info", "--limit=1", "--offset=1", "--json"]))
            .unwrap();
    let rows = page.as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0], full.as_arr().unwrap()[1]);
    let human = library.text(&["--severity=info", "--limit=1", "--offset=1"]);
    assert!(human.contains("Beta"), "{human}");
    assert!(
        !human.contains("Alpha") && !human.contains("Gamma"),
        "{human}"
    );
    let beyond = json::parse(&library.text(&["--offset=100", "--json"])).unwrap();
    assert!(beyond.as_arr().unwrap().is_empty());

    let no_errors = library.text(&["--severity=error"]);
    assert!(
        no_errors.contains("No issue found at this severity."),
        "{no_errors}"
    );
    let json_no_errors = json::parse(&library.text(&["--severity=error", "--json"])).unwrap();
    assert!(json_no_errors.as_arr().unwrap().is_empty());
}

#[test]
fn invalid_windows_are_refused_even_for_json_or_an_empty_severity() {
    let library = Library::new(vec![track("Album")]);
    for args in [
        vec!["--limit=bad", "--json"],
        vec!["--all", "--limit=2", "--json"],
        vec!["--severity=error", "--offset=bad"],
    ] {
        let output = library.run(&args);
        assert!(!output.status.success(), "{args:?}");
        assert!(
            output.stdout.is_empty(),
            "invalid windows must be refused before any report is printed"
        );
    }
}

#[test]
fn terminal_control_bytes_in_details_and_paths_are_shown_literally() {
    let album = "Album\u{1b}[31m\rInjected";
    let library = Library::new(vec![track(album)]);
    let human = library.text(&["--all"]);
    assert!(
        !human.contains('\u{1b}') && !human.contains('\r'),
        "{human:?}"
    );
    let machine = json::parse(&library.text(&["--all", "--json"])).unwrap();
    assert!(machine.as_arr().unwrap().iter().any(|issue| {
        issue
            .get("detail")
            .and_then(|detail| detail.as_str())
            .is_some_and(|detail| detail.contains(album))
    }));
}

#[test]
fn extreme_announced_totals_finish_without_enumerating_billions_of_missing_positions() {
    let mut scanned = track("Large totals");
    scanned.tags.insert("tracktotal", u32::MAX.to_string());
    scanned.tags.insert("disctotal", u32::MAX.to_string());
    let library = Library::new(vec![scanned]);
    let mut child = library
        .command(&["--all"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let timed_out = loop {
        if child.try_wait().unwrap().is_some() {
            break false;
        }
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            break true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let output = child.wait_with_output().unwrap();
    assert!(
        !timed_out,
        "untrusted total tags must not trigger an unbounded diagnostic walk"
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let human = String::from_utf8(output.stdout).unwrap();
    assert!(
        human.contains("missing tracks 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13…"),
        "{human}"
    );
    assert!(
        human.contains("missing discs 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13… of 4294967295"),
        "{human}"
    );
}

#[test]
fn m0_audit_doctor_mixed_quality_uses_selected_member_audio() {
    fn inspect(
        catalog: &model::Catalog,
        name: &str,
        expected: Option<&str>,
        failures: &mut Vec<String>,
    ) {
        let catalog = store::from_json(&store::to_json(catalog))
            .expect("selected programmes must survive strict catalogue validation");
        assert_eq!(
            (catalog.releases.len(), catalog.tracks.len()),
            (1, 2),
            "{name}"
        );
        let library = Library::new(Vec::new());
        store::save_catalog_only(&catalog, &store::catalog_path(&library.0)).unwrap();
        let snapshots: Vec<_> = [
            store::CATALOG_FILE,
            store::sqlite::FILE,
            "conclusions.json",
            "user.json",
            "sources.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.0.join(name)).ok()))
        .collect();
        let report = json::parse(&library.text(&["--all", "--json"])).unwrap();
        let mixed: Vec<_> = report
            .as_arr()
            .unwrap()
            .iter()
            .filter(|issue| {
                issue.get("type").and_then(|value| value.as_str())
                    == Some("mixed quality within an album")
            })
            .collect();
        if mixed.len() != usize::from(expected.is_some()) {
            failures.push(format!(
                "{name}: expected {} mixed-quality issue, got {mixed:?}",
                usize::from(expected.is_some())
            ));
        }
        if let (Some(wanted), [issue]) = (expected, mixed.as_slice()) {
            let detail = issue
                .get("detail")
                .and_then(|value| value.as_str())
                .unwrap();
            if !detail.contains(wanted) || detail.contains("data-image") {
                failures.push(format!("{name}: wrong programme-quality detail {detail:?}"));
            }
            let paths: Vec<_> = catalog
                .files
                .iter()
                .map(|file| json::Json::Str(file.path.clone()))
                .collect();
            assert_eq!(
                issue.get("files"),
                Some(&json::Json::Arr(paths)),
                "{name}: list each physical source once"
            );
        }
        let human = library.text(&["--all"]);
        if human.contains("mixed quality within an album") != expected.is_some() {
            failures.push(format!(
                "{name}: human mixed-quality summary disagrees: {human}"
            ));
        }
        for (name, before) in snapshots {
            assert_eq!(
                std::fs::read(library.0.join(name)).ok(),
                before,
                "doctor changed {name}"
            );
        }
    }

    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/data-images");
    let source = fixtures.join("bridge.iso");
    let source_before = std::fs::read(&source).unwrap();
    let native = tags::read(&source).unwrap();
    let entries = &native.data_image.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].tags.properties.codec, "flac");
    assert_eq!(entries[1].tags.properties.codec, "pcm");
    let mut failures = Vec::new();
    for (name, expected) in [
        ("codecs", Some("codecs: flac, pcm")),
        ("sample rates", Some("sample rates: 44100, 48000")),
        ("uniform ISO", None),
    ] {
        let mut image = track("Image album");
        image.path = source.to_str().unwrap().into();
        image.size = source_before.len() as u64;
        image.tags = native.clone();
        let metadata = image.tags.data_image.as_mut().unwrap();
        for (index, entry) in metadata.entries.iter_mut().enumerate() {
            entry.tags.fields.clear();
            for (key, value) in [
                ("artist", "Ensemble"),
                ("album", "Image album"),
                ("date", "2020"),
            ] {
                entry.tags.insert(key, value);
            }
            entry.tags.insert("title", format!("Song {}", index + 1));
            entry.tags.insert("tracknumber", (index + 1).to_string());
            if name != "codecs" {
                // Exercise retained member properties independently of the physical image.
                entry.tags.properties.codec = "flac".into();
                entry.tags.properties.sample_rate = Some(if name == "sample rates" && index == 1 {
                    48_000
                } else {
                    44_100
                });
            }
        }
        let catalog = model::build(
            vec![image],
            vec![fixtures.to_str().unwrap().into()],
            100,
            &[],
        );
        assert!(
            catalog
                .tracks
                .iter()
                .all(|track| track.image_member.is_some())
        );
        inspect(&catalog, name, expected, &mut failures);
    }

    for mixed in [false, true] {
        let mut files = Vec::new();
        for index in 0..2 {
            let mut item = track("Ordinary album");
            item.path = format!("/music/Ordinary album/0{}.flac", index + 1);
            item.tags.fields.remove("title");
            item.tags.insert("title", format!("Song {}", index + 1));
            item.tags.fields.remove("tracknumber");
            item.tags.insert("tracknumber", (index + 1).to_string());
            item.tags.properties.sample_rate =
                Some(if mixed && index == 1 { 48_000 } else { 44_100 });
            files.push(item);
        }
        let catalog = model::build(files, vec!["/music".into()], 100, &[]);
        inspect(
            &catalog,
            "ordinary",
            mixed.then_some("sample rates: 44100, 48000"),
            &mut failures,
        );
    }

    let cue_library = Library::new(Vec::new());
    let cue_folder = cue_library.0.join("audio");
    std::fs::create_dir(&cue_folder).unwrap();
    let ape = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    let sheet = "PERFORMER \"Ensemble\"\nTITLE \"CUE album\"\nFILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nTITLE \"First\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Second\"\nINDEX 01 00:01:00\n";
    std::fs::write(cue_folder.join("programme.ape"), ape).unwrap();
    std::fs::write(cue_folder.join("disc.cue"), sheet).unwrap();
    let (cue, scanned) = aede_core::scan::scan(
        std::slice::from_ref(&cue_folder),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert!(
        cue.tracks
            .iter()
            .all(|track| cue.image_entry(track).unwrap().is_cue())
    );
    inspect(&cue, "uniform CUE", None, &mut failures);
    assert_eq!(
        std::fs::read(cue_folder.join("programme.ape")).unwrap(),
        ape
    );
    assert_eq!(
        std::fs::read_to_string(cue_folder.join("disc.cue")).unwrap(),
        sheet
    );

    let sacd_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/raw-stereo.iso");
    let sacd_before = std::fs::read(&sacd_path).unwrap();
    let mut sacd = track("SACD album");
    sacd.path = sacd_path.to_str().unwrap().into();
    sacd.size = sacd_before.len() as u64;
    sacd.tags = tags::read(&sacd_path).unwrap();
    let sacd = model::build(
        vec![sacd],
        vec![sacd_path.parent().unwrap().to_str().unwrap().into()],
        100,
        &[],
    );
    assert!(sacd.tracks.iter().all(|track| track.sacd.is_some()));
    inspect(&sacd, "uniform SACD", None, &mut failures);
    assert_eq!(std::fs::read(sacd_path).unwrap(), sacd_before);
    assert_eq!(std::fs::read(source).unwrap(), source_before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
