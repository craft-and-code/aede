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
    assert!(displayed.contains("\\u{1b}]52;c;dGVzdA==\\u{7}\\rname"));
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
