//! Legacy conclusions remain available without a read-side migration write.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use aede_core::{backup, conclusions, json, store};

struct LegacyLibrary {
    root: PathBuf,
    data: PathBuf,
}

impl LegacyLibrary {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "aede_legacy_storage_{}_{nonce}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let music = root.join("music");
        std::fs::create_dir_all(&music).unwrap();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../aede-core/tests/fixtures/track.flac"),
            music.join("track.flac"),
        )
        .unwrap();
        let library = Self {
            data: root.join("data"),
            root,
        };
        library.run(&["scan", music.to_str().unwrap()]);
        let path = store::catalog_path(&library.data);
        let mut legacy = json::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut files = legacy.get("file").unwrap().as_arr().unwrap().to_vec();
        let mut integrity = json::Json::obj();
        integrity.set("state", "intact".into());
        integrity.set("method", "flac-frame-crc".into());
        integrity.set("checked_at", 1_700_000_500u64.into());
        files[0].set("integrity", integrity);
        let mut fingerprint = json::Json::obj();
        fingerprint.set("data", "legacy-fingerprint".into());
        fingerprint.set("seconds", 120u32.into());
        files[0].set("fingerprint", fingerprint);
        legacy.set("file", json::Json::Arr(files));
        let mut analysis = json::Json::obj();
        analysis.set("path", "/music/not-yet-scanned.flac".into());
        analysis.set("source", "flaccompagnon".into());
        legacy.set("analysis", json::Json::Arr(vec![analysis]));
        std::fs::write(path, legacy.to_string_compact()).unwrap();
        assert!(!conclusions::conclusions_path(&library.data).exists());
        library
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(args)
            .arg("--data")
            .arg(&self.data)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
}

impl Drop for LegacyLibrary {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

#[cfg(unix)]
fn run_fingerprint(library: &LegacyLibrary, mode: &str, helper: &str) -> std::process::Output {
    use std::os::unix::fs::PermissionsExt;

    let program = library.root.join("fpcalc");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\n[ \"$1\" != \"-version\" ] || exit 0\n{helper}\nprintf 'DURATION=42\\nFINGERPRINT=test-fingerprint\\n'\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o700)).unwrap();
    Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["fingerprint", mode, "--data"])
        .arg(&library.data)
        .env("PATH", &library.root)
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn fingerprint_refuses_audio_replaced_before_or_during_the_helper() {
    for sqlite in [false, true] {
        for already_changed in [false, true] {
            let library = LegacyLibrary::new();
            if sqlite {
                library.run(&["migrate-sqlite"]);
            }
            let catalog = store::catalog_path(&library.data);
            let contents = std::fs::read(&catalog).unwrap();
            let retained = conclusions::conclusions_path(&library.data);
            let before = std::fs::read(&retained).ok();
            let audio = library.root.join("music/track.flac");
            let helper = if already_changed {
                std::fs::write(&audio, b"changed before the helper").unwrap();
                "exit 17"
            } else {
                "printf 'changed during the helper' > \"$3\""
            };
            let result = run_fingerprint(&library, "--full", helper);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                stderr.contains("file changed") && stderr.contains("run aede scan"),
                "sqlite={sqlite}, already_changed={already_changed}: {stderr}"
            );
            assert_eq!(std::fs::read(catalog).unwrap(), contents);
            assert_eq!(std::fs::read(retained).ok(), before);
            assert_eq!(
                std::fs::read(&audio).unwrap(),
                if already_changed {
                    b"changed before the helper".as_slice()
                } else {
                    b"changed during the helper".as_slice()
                }
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn fingerprint_updates_conclusions_without_republishing_the_catalogue() {
    for sqlite in [false, true] {
        let library = LegacyLibrary::new();
        if sqlite {
            library.run(&["migrate-sqlite"]);
        }
        let catalog = store::catalog_path(&library.data);
        let before = std::fs::read(&catalog).unwrap();
        let audio = library.root.join("music/track.flac");
        let original = std::fs::read(&audio).unwrap();
        let result = run_fingerprint(&library, "--full", "");
        assert!(result.status.success(), "{result:?}");
        assert!(
            std::fs::read(&catalog).unwrap() == before,
            "fingerprinting must only publish its own independent store"
        );
        let saved = store::load(&catalog).unwrap().unwrap();
        let file = &saved.files[0];
        assert_eq!(file.fingerprint.as_ref().unwrap().data, "test-fingerprint");
        assert_eq!(file.integrity.as_ref().unwrap().checked_at, 1_700_000_500);
        assert_eq!(saved.analyses.len(), 1);
        assert_eq!(std::fs::read(audio).unwrap(), original);
    }
}

#[test]
fn importing_and_forgetting_analyses_only_updates_conclusions() {
    for sqlite in [false, true] {
        let library = LegacyLibrary::new();
        if sqlite {
            library.run(&["migrate-sqlite"]);
        }
        let catalog_path = store::catalog_path(&library.data);
        let graph_before = std::fs::read(&catalog_path).unwrap();
        let conclusions_path = conclusions::conclusions_path(&library.data);
        let conclusions_before = std::fs::read(&conclusions_path).ok();
        let report = library.root.join("import.json");
        std::fs::write(
            &report,
            r#"{"format":"flaccompagnon-report","version":1,"report":{"files":[]}}"#,
        )
        .unwrap();
        library.run(&["import", report.to_str().unwrap()]);
        assert_eq!(std::fs::read(&catalog_path).unwrap(), graph_before);
        assert_eq!(std::fs::read(&conclusions_path).ok(), conclusions_before);

        std::fs::write(&report, r#"{"format":"flaccompagnon-report","version":1,"report":{"files":[{"path":"/elsewhere/new-measurement.flac","dr_db":10}]}}"#).unwrap();
        library.run(&["import", report.to_str().unwrap()]);
        assert_eq!(std::fs::read(&catalog_path).unwrap(), graph_before);
        let stored = conclusions::load(&conclusions_path).unwrap().unwrap();
        assert_eq!(stored.analyses.len(), 2);
        assert!(stored.analyses.iter().any(|analysis| analysis.path
            == "/elsewhere/new-measurement.flac"
            && analysis.dr_db == Some(10.0)));
        assert_eq!(stored.files.len(), 1);

        let removed = library.run(&["import", "--forget", "--pending", "--yes"]);
        assert!(String::from_utf8_lossy(&removed.stdout).contains("conclusions.json"));
        assert_eq!(std::fs::read(&catalog_path).unwrap(), graph_before);
        let retained = conclusions::load(&conclusions_path).unwrap().unwrap();
        assert!(retained.analyses.is_empty());
        assert_eq!(retained.files.len(), 1);
        assert!(
            store::load(&catalog_path)
                .unwrap()
                .unwrap()
                .analyses
                .is_empty()
        );
    }
}

#[test]
fn read_backup_and_graph_export_preserve_legacy_conclusions_without_migrating_the_source() {
    let library = LegacyLibrary::new();
    let path = store::catalog_path(&library.data);
    let original = std::fs::read(&path).unwrap();
    library.run(&["stats"]);
    assert!(!conclusions::conclusions_path(&library.data).exists());

    let bundle = library.root.join("backup.json");
    library.run(&["backup", bundle.to_str().unwrap()]);
    let saved = backup::read(&bundle).unwrap();
    let saved_conclusions = saved.conclusions.held().unwrap();
    assert_eq!(saved_conclusions.files.len(), 1);
    assert_eq!(saved_conclusions.analyses.len(), 1);
    let graph = library.root.join("graph.json");
    library.run(&["export", "--graph", "--output", graph.to_str().unwrap()]);
    let exported = json::parse(&std::fs::read_to_string(graph).unwrap()).unwrap();
    let gathered = conclusions::from_json(exported.get("conclusions").unwrap()).unwrap();
    assert_eq!(gathered.files.len(), 1);
    assert_eq!(gathered.analyses.len(), 1);
    assert_eq!(
        gathered
            .files
            .values()
            .next()
            .unwrap()
            .fingerprint
            .as_ref()
            .unwrap()
            .data,
        "legacy-fingerprint"
    );
    assert!(!conclusions::conclusions_path(&library.data).exists());
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn structural_catalogue_export_survives_unreadable_independent_conclusions() {
    for sqlite in [false, true] {
        let library = LegacyLibrary::new();
        if sqlite {
            library.run(&["migrate-sqlite"]);
        }
        let baseline = library.run(&["export", "--json"]).stdout;
        let catalogue = store::catalog_path(&library.data);
        let original = std::fs::read(&catalogue).unwrap();
        let conclusions = conclusions::conclusions_path(&library.data);
        let damaged = b"{broken conclusions";
        std::fs::write(&conclusions, damaged).unwrap();

        assert_eq!(library.run(&["export"]).stdout, baseline);
        let output = library.root.join("export.json");
        library.run(&["export", "--json", "--output", output.to_str().unwrap()]);
        assert_eq!(std::fs::read(output).unwrap(), baseline);

        for args in [["export", "--graph"], ["export", "--csv"]] {
            let result = Command::new(env!("CARGO_BIN_EXE_aede"))
                .args(args)
                .arg("--data")
                .arg(&library.data)
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success() && result.stdout.is_empty(),
                "{args:?}: {result:?}"
            );
            assert!(error.contains("unreadable conclusions"), "{error}");
        }
        assert_eq!(std::fs::read(catalogue).unwrap(), original);
        assert_eq!(std::fs::read(conclusions).unwrap(), damaged);
    }
}

#[test]
fn a_first_full_scan_migrates_legacy_conclusions_without_losing_them() {
    let library = LegacyLibrary::new();
    library.run(&["scan", "--full"]);
    let catalog = store::load(&store::catalog_path(&library.data))
        .unwrap()
        .unwrap();
    assert_eq!(
        catalog.files[0].integrity.as_ref().unwrap().checked_at,
        1_700_000_500
    );
    assert!(conclusions::conclusions_path(&library.data).exists());
    assert_eq!(
        catalog.files[0].fingerprint.as_ref().unwrap().data,
        "legacy-fingerprint"
    );
    assert_eq!(catalog.analyses.len(), 1);
}

#[test]
fn reset_refuses_a_replacement_catalog_after_the_prompt() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    for sqlite in [false, true] {
        let library = LegacyLibrary::new();
        if sqlite {
            library.run(&["migrate-sqlite"]);
        }
        let path = store::catalog_path(&library.data);
        let mut child = Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("reset")
            .env("AEDE_DELEGATED_CHILD", "1")
            .env("AEDE_DELEGATED_STDIN_TTY", "1")
            .env("AEDE_DELEGATED_DATA_DIR", &library.data)
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut output = Vec::new();
        while !output.ends_with(b"to confirm:") {
            assert_ne!(reader.read_until(b':', &mut output).unwrap(), 0);
        }
        let previous = library.root.join("previous");
        std::fs::rename(&path, &previous).unwrap();
        std::fs::copy(&previous, &path).unwrap();
        child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(!result.status.success(), "sqlite={sqlite}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("changed"));
        assert_eq!(
            std::fs::read(path).unwrap(),
            std::fs::read(previous).unwrap()
        );
        if !sqlite {
            assert!(!conclusions::conclusions_path(&library.data).exists());
        }
    }
}

#[cfg(unix)]
#[test]
fn reset_refuses_linked_sqlite_files_before_reading_them() {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let library = LegacyLibrary::new();
        library.run(&["migrate-sqlite"]);
        let path = store::catalog_path(&library.data);
        let before = std::fs::read(&path).unwrap();
        let other = library.root.join("unrelated");
        if suffix.is_empty() {
            std::fs::hard_link(&path, &other).unwrap();
        } else {
            std::fs::write(&other, []).unwrap();
            std::fs::hard_link(
                &other,
                library.data.join(format!("catalog.sqlite3{suffix}")),
            )
            .unwrap();
        }
        let result = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["reset", "--yes", "--data"])
            .arg(&library.data)
            .output()
            .unwrap();
        assert!(!result.status.success(), "suffix={suffix:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        if !suffix.is_empty() {
            assert_eq!(std::fs::metadata(other).unwrap().len(), 0);
        }
    }
}

#[test]
fn reset_preserves_legacy_conclusions_before_removing_the_catalog() {
    let library = LegacyLibrary::new();
    let catalog = store::catalog_path(&library.data);
    let mut legacy = json::parse(&std::fs::read_to_string(&catalog).unwrap()).unwrap();
    legacy.set(
        "roots",
        json::Json::Arr(vec!["/music/\x1b]52;c;dGVzdA==\x07\rname".into()]),
    );
    std::fs::write(&catalog, legacy.to_string_compact()).unwrap();
    let result = library.run(&["reset", "--yes"]);
    let displayed = String::from_utf8(result.stdout).unwrap();
    assert!(
        !displayed
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t')),
        "reset emitted terminal instructions from a stored root: {displayed:?}"
    );
    let data = std::path::absolute(&library.data).unwrap();
    let quoted = data.to_string_lossy().replace('\'', "'\\''");
    let expected =
        format!(r"aede scan --data '{quoted}' -- $'/music/\033]52;c;dGVzdA==\007\rname'");
    assert!(
        displayed.lines().any(|line| line.trim_start() == expected),
        "reset did not show a reusable scan command: {displayed:?}"
    );
    assert!(!store::catalog_path(&library.data).exists());
    let retained = conclusions::load(&conclusions::conclusions_path(&library.data))
        .unwrap()
        .unwrap();
    assert_eq!(retained.files.len(), 1);
    assert_eq!(retained.analyses.len(), 1);
    let record = retained.files.values().next().unwrap();
    assert_eq!(record.integrity.as_ref().unwrap().checked_at, 1_700_000_500);
    assert_eq!(
        record.fingerprint.as_ref().unwrap().data,
        "legacy-fingerprint"
    );
}

#[cfg(unix)]
#[test]
fn reset_keeps_the_catalog_when_legacy_conclusions_cannot_be_published() {
    let library = LegacyLibrary::new();
    let catalog = store::catalog_path(&library.data);
    let before = std::fs::read(&catalog).unwrap();
    let target = library.root.join("untouched.json");
    std::os::unix::fs::symlink(&target, conclusions::conclusions_path(&library.data)).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["reset", "--yes"])
        .arg("--data")
        .arg(&library.data)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(std::fs::read(catalog).unwrap(), before);
    assert!(!target.exists());
}

#[test]
fn reset_refuses_to_discard_inline_evidence_beside_unreadable_conclusions() {
    let library = LegacyLibrary::new();
    let catalog = store::catalog_path(&library.data);
    let before = std::fs::read(&catalog).unwrap();
    let conclusions = conclusions::conclusions_path(&library.data);
    let damaged = b"{ interrupted document";
    std::fs::write(&conclusions, damaged).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["reset", "--yes", "--data"])
        .arg(&library.data)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unreadable conclusions"));
    assert_eq!(std::fs::read(catalog).unwrap(), before);
    assert_eq!(std::fs::read(conclusions).unwrap(), damaged);
}

#[test]
fn legacy_blank_fingerprints_are_missing_before_and_after_sqlite_migration() {
    for version in 1..=store::FORMAT_VERSION {
        let library = LegacyLibrary::new();
        let legacy = store::catalog_path(&library.data);
        let retained = conclusions::conclusions_path(&library.data);
        let mut document = json::parse(&std::fs::read_to_string(&legacy).unwrap()).unwrap();
        document.set("format_version", version.into());
        let mut files = document.get("file").unwrap().as_arr().unwrap().to_vec();
        let mut print = files[0].get("fingerprint").unwrap().clone();
        print.set("data", " \t".into());
        files[0].set("fingerprint", print.clone());
        document.set("file", json::Json::Arr(files));
        let original = document.to_string_compact();
        std::fs::write(&legacy, &original).unwrap();
        let check = || {
            let path = store::catalog_path(&library.data);
            let graph = store::load(&path).unwrap().unwrap();
            assert!(graph.files[0].fingerprint.is_none(), "version {version}");
            assert_eq!(
                graph.files[0].integrity.as_ref().unwrap().checked_at,
                1_700_000_500
            );
            assert_eq!(graph.analyses[0].path, "/music/not-yet-scanned.flac");
            library.run(&["fingerprint", "--list"]);
            assert_eq!(std::fs::read(&legacy).unwrap(), original.as_bytes());
        };
        check();
        assert!(!retained.exists());

        // Older writers could also leave the same placeholder in the separate file.
        let graph = store::load(&legacy).unwrap().unwrap();
        let mut results = conclusions::to_json(&conclusions::Conclusions::from_catalog(&graph));
        let mut files = results.get("file").unwrap().as_arr().unwrap().to_vec();
        files[0].set("fingerprint", print);
        results.set("file", json::Json::Arr(files));
        let bytes = results.to_string_compact();
        std::fs::write(&retained, &bytes).unwrap();
        check();
        assert_eq!(std::fs::read(&retained).unwrap(), bytes.as_bytes());
        library.run(&["migrate-sqlite"]);
        assert!(store::sqlite::is_catalog(&store::catalog_path(
            &library.data
        )));
        check();
        assert_eq!(std::fs::read(&retained).unwrap(), bytes.as_bytes());

        #[cfg(unix)]
        {
            let result = run_fingerprint(&library, "--missing", "");
            assert!(result.status.success(), "{result:?}");
            let current = store::load(&store::catalog_path(&library.data))
                .unwrap()
                .unwrap();
            let file = &current.files[0];
            assert_eq!(file.fingerprint.as_ref().unwrap().data, "test-fingerprint");
            assert_eq!(file.integrity, graph.files[0].integrity);
            assert_eq!(current.analyses, graph.analyses);
            assert_eq!(std::fs::read(&legacy).unwrap(), original.as_bytes());
        }
    }
}

#[test]
fn sqlite_migration_preserves_inline_conclusions_and_portable_backup() {
    let library = LegacyLibrary::new();
    let legacy = library.data.join(store::CATALOG_FILE);
    let original = std::fs::read(&legacy).unwrap();
    let archive = library.root.join("backup.json");
    library.run(&["migrate-sqlite"]);
    library.run(&["migrate-sqlite"]);
    let database = store::catalog_path(&library.data);
    assert!(store::sqlite::is_catalog(&database));
    assert_eq!(std::fs::read(&legacy).unwrap(), original);
    let catalog = store::load(&database).unwrap().unwrap();
    assert_eq!(catalog.tracks.len(), 1);
    assert!(catalog.files[0].integrity.is_some());
    assert!(catalog.files[0].fingerprint.is_some());
    let retained = conclusions::load(&conclusions::conclusions_path(&library.data))
        .unwrap()
        .unwrap();
    assert_eq!(retained.analyses.len(), 1);

    library.run(&["backup", archive.to_str().unwrap()]);
    let portable = backup::read(&archive).unwrap();
    assert_eq!(portable.catalog.held().unwrap().tracks.len(), 1);
    library.run(&["reset", "--yes"]);
    assert!(
        store::load(&store::catalog_path(&library.data))
            .unwrap()
            .is_none()
    );
    library.run(&["restore", archive.to_str().unwrap(), "--yes"]);
    assert_eq!(store::load(&database).unwrap().unwrap().tracks.len(), 1);
    assert_eq!(std::fs::read(&legacy).unwrap(), original);
}

#[test]
fn m0_audit_scan_does_not_restore_a_fingerprint_rejected_by_metadata_refresh() {
    // Reuse the real Vorbis fixture as two valid logical streams. The serial
    // and page CRC changes match the existing Core chained-Vorbis fixture.
    let first = include_bytes!("../../aede-core/tests/fixtures/track.ogg").to_vec();
    let mut second = first.clone();
    let mut offset = 0;
    while offset < second.len() {
        assert_eq!(&second[offset..offset + 4], b"OggS");
        let count = usize::from(second[offset + 26]);
        let body: usize = second[offset + 27..offset + 27 + count]
            .iter()
            .map(|&size| usize::from(size))
            .sum();
        let end = offset + 27 + count + body;
        let page = &mut second[offset..end];
        page[14..18].copy_from_slice(&0x76543210u32.to_le_bytes());
        page[22..26].fill(0);
        let checksum = aede_core::audit::crc::crc32_ogg(page);
        page[22..26].copy_from_slice(&checksum.to_le_bytes());
        offset = end;
    }
    let audio = [first, second].concat();
    let mut failures = Vec::new();
    for (sqlite, full) in [(false, false), (false, true), (true, false), (true, true)] {
        for changed_duration in [false, true] {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "aede_refresh_fingerprint_{}_{nonce}_{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let music = root.join("music");
            std::fs::create_dir_all(&music).unwrap();
            let source = music.join("chain.ogg");
            std::fs::write(&source, &audio).unwrap();
            let library = LegacyLibrary {
                data: root.join("data"),
                root,
            };
            library.run(&["scan", music.to_str().unwrap()]);
            if sqlite {
                library.run(&["migrate-sqlite"]);
            }
            let catalog_file = store::catalog_path(&library.data);
            let mut old = store::load(&catalog_file).unwrap().unwrap();
            assert_eq!(old.files.len(), 1);
            assert_eq!(old.files[0].properties.duration_ms, Some(2000));
            assert_eq!(old.tracks[0].duration_ms, Some(2000));
            assert!(old.file_mtime_subseconds.contains_key(&old.files[0].path));
            old.file_metadata_revisions.clear();
            if changed_duration {
                // A former reader admitted only the first logical stream.
                old.files[0].properties.duration_ms = Some(1000);
                old.tracks[0].duration_ms = Some(1000);
            }
            old.files[0].integrity = Some(aede_core::model::IntegrityRecord {
                verdict: aede_core::audit::integrity::Verdict::Intact,
                method: "ogg-page-crc".into(),
                checked_at: 42,
            });
            old.files[0].fingerprint = Some(aede_core::fingerprint::Fingerprint {
                data: if changed_duration {
                    "legacy-prefix"
                } else {
                    "complete-programme"
                }
                .into(),
                seconds: if changed_duration { 1 } else { 2 },
            });
            store::save(&old, &catalog_file).unwrap();
            let held = conclusions::load(&conclusions::conclusions_path(&library.data))
                .unwrap()
                .unwrap();
            assert_eq!(
                held.files[&old.files[0].path].fingerprint,
                old.files[0].fingerprint
            );
            let expected = old.files[0]
                .fingerprint
                .clone()
                .filter(|_| !changed_duration);

            // The Core already enforces this distinction. The real command
            // must not undo it while attaching the independent conclusions.
            let roots: Vec<_> = old.roots.iter().map(PathBuf::from).collect();
            let (core, report) =
                aede_core::scan::scan(&roots, Some(&old), &Default::default(), |_| {}).unwrap();
            assert_eq!(report.read, 1);
            assert_eq!(core.files[0].fingerprint, expected);
            assert_eq!(core.files[0].integrity, old.files[0].integrity);

            let output = if full {
                library.run(&["scan", "--full", "--json"])
            } else {
                library.run(&["scan", "--json"])
            };
            let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            assert_eq!(report.get("counts").unwrap().field_u64("read"), Some(1));
            let loaded = store::load(&catalog_file).unwrap().unwrap();
            assert_eq!(loaded.files[0].properties.duration_ms, Some(2000));
            assert_eq!(loaded.tracks[0].duration_ms, Some(2000));
            assert_eq!(loaded.files[0].integrity, old.files[0].integrity);
            if loaded.files[0].fingerprint != expected {
                failures.push(format!("sqlite={sqlite}, full={full}, changed_duration={changed_duration}: CLI restored {:?}, expected {expected:?}", loaded.files[0].fingerprint));
            }
            let held = conclusions::load(&conclusions::conclusions_path(&library.data))
                .unwrap()
                .unwrap();
            assert_eq!(
                held.files[&old.files[0].path].integrity,
                old.files[0].integrity
            );
            if held.files[&old.files[0].path].fingerprint != expected {
                failures.push(format!("sqlite={sqlite}, full={full}, changed_duration={changed_duration}: stale fingerprint was republished in conclusions.json"));
            }
            let output = library.run(&["scan", "--json"]);
            let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            assert_eq!(report.get("counts").unwrap().field_u64("read"), Some(0));
            assert_eq!(report.get("counts").unwrap().field_u64("reused"), Some(1));
            let cached = store::load(&catalog_file).unwrap().unwrap();
            if cached.files[0].fingerprint != expected {
                failures.push(format!("sqlite={sqlite}, full={full}, changed_duration={changed_duration}: the next cached scan still holds the rejected fingerprint"));
            }
            assert_eq!(cached.files[0].integrity, old.files[0].integrity);
            assert_eq!(std::fs::read(&source).unwrap(), audio);
            assert!(!library.data.join("sources.json").exists());
            assert!(!library.data.join("user.json").exists());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
