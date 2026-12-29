//! Backup and restore regressions through the public commands.

use std::path::{Path, PathBuf};
use std::process::Command;

use aede_core::backup::{self, Backup, Part};
use aede_core::{conclusions, model, sources, store, user};

struct Fixture {
    directory: PathBuf,
    data: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "aede_backup_safety_{name}_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        let data = directory.join("data");
        std::fs::create_dir(&data).unwrap();
        user::save(&user::UserData::default(), &user::user_path(&data)).unwrap();
        Self { directory, data }
    }

    fn run(&self, command: &str, path: &Path) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg(command)
            .arg(path)
            .arg("--yes")
            .env("AEDE_HOME", &self.data)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    }

    fn orphaned_sqlite_catalogue(&self) -> (PathBuf, PathBuf) {
        let legacy = store::catalog_path(&self.data);
        store::save_catalog_only(
            &model::build(Vec::new(), vec!["legacy-root".into()], 7, &[]),
            &legacy,
        )
        .unwrap();
        let journal = self.data.join(format!("{}-wal", store::sqlite::FILE));
        std::fs::write(&journal, b"retained recovery evidence").unwrap();
        (legacy, journal)
    }

    fn bundle(&self, path: &Path) {
        backup::write(
            &Backup {
                physical_photos: aede_core::backup::Part::Empty,
                integrity: Default::default(),
                made_at: 42,
                made_by: "audit".into(),
                catalog: Part::Held(model::build(
                    Vec::new(),
                    vec!["restored-root".into()],
                    42,
                    &[],
                )),
                conclusions: Part::Held(conclusions::Conclusions::default()),
                user: Part::Held(user::UserData::default()),
                sources: Part::Held(sources::Sources::default()),
                accounts: Part::Empty,
                parental: Part::Empty,
            },
            path,
        )
        .unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn restore_reports_a_truncated_personal_backup_as_an_unreadable_backup() {
    let fixture = Fixture::new("truncated_personal_backup");
    let archive = fixture.directory.join("personal.aede");
    let result = fixture.run("backup", &archive);
    assert!(result.status.success(), "{result:?}");
    let document = std::fs::read_to_string(&archive).unwrap();
    let truncated = document.trim_end().strip_suffix('}').unwrap();
    std::fs::write(&archive, truncated).unwrap();

    let selector = user::user_path(&fixture.data);
    let mut retained = user::UserData::default();
    retained.client_preferences.push(user::ClientPreference {
        owner: user::LOCAL_USER.into(),
        key: "phemios.retained".into(),
        value: "true".into(),
    });
    user::save(&retained, &selector).unwrap();
    let before = std::fs::read(&selector).unwrap();
    let result = fixture.run("restore", &archive);

    assert!(!result.status.success(), "{result:?}");
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("unreadable backup: invalid JSON"), "{error}");
    assert_eq!(std::fs::read(&selector).unwrap(), before);
}

#[test]
fn restore_preview_names_the_selected_personal_sqlite_database() {
    let fixture = Fixture::new("personal_sqlite_destination");
    let selector = user::user_path(&fixture.data);
    let mut personal = user::UserData::default();
    personal.client_preferences.push(user::ClientPreference {
        owner: user::LOCAL_USER.into(),
        key: "phemios.retained".into(),
        value: "true".into(),
    });
    user::save(&personal, &selector).unwrap();
    assert!(user::sqlite::migrate(&fixture.data).unwrap());
    let marker = std::fs::read(&selector).unwrap();
    let archive = fixture.directory.join("portable.aede");
    fixture.bundle(&archive);

    let result = fixture.run("restore", &archive);
    assert!(result.status.success(), "{result:?}");
    let output = String::from_utf8_lossy(&result.stdout);
    let personal = output
        .lines()
        .find(|line| line.contains("what you said"))
        .unwrap();
    assert!(personal.contains(user::sqlite::FILE), "{output}");
    assert!(!personal.contains(user::USER_FILE), "{output}");
    assert_eq!(std::fs::read(&selector).unwrap(), marker);
    assert!(
        user::load(&selector)
            .unwrap()
            .unwrap()
            .client_preferences
            .is_empty()
    );
}

#[test]
fn m0_audit_restore_admits_integrity_only_archives_and_describes_the_actual_destination() {
    let fixture = Fixture::new("integrity_only_restore");
    let mut retained = user::UserData::default();
    retained.client_preferences.push(user::ClientPreference {
        owner: user::LOCAL_USER.into(),
        key: "phemios.retained".into(),
        value: "true".into(),
    });
    user::save(&retained, &user::user_path(&fixture.data)).unwrap();
    store::save_catalog_only(
        &model::Catalog {
            roots: vec!["keep-this-root".into()],
            ..Default::default()
        },
        &store::catalog_path(&fixture.data),
    )
    .unwrap();
    sources::save(
        &sources::Sources::default(),
        &sources::sources_path(&fixture.data),
    )
    .unwrap();
    let unrelated: Vec<_> = [store::CATALOG_FILE, user::USER_FILE, sources::SOURCES_FILE]
        .into_iter()
        .map(|name| {
            (
                fixture.data.join(name),
                std::fs::read(fixture.data.join(name)).unwrap(),
            )
        })
        .collect();
    let digest = flaccompagnon_core::hash::FileDigest {
        md5: "a".repeat(32),
        sha256: "b".repeat(64),
        crc32: "c".repeat(8),
    };
    let evidence = aede_core::integrity_store::Store {
        legacy_captured: true,
        rip_references: std::collections::BTreeMap::from([(
            "release:retained-edition".into(),
            std::collections::BTreeMap::from([("track:retained-source".into(), digest)]),
        )]),
        ..Default::default()
    };
    let evidence_json = aede_core::integrity_store::to_json(&evidence).unwrap();
    let archive = fixture.directory.join("integrity-only.json");
    for version in [5, backup::BACKUP_FORMAT_VERSION] {
        let bundle = Backup {
            physical_photos: Part::Empty,
            integrity: Part::Held(evidence_json.clone()),
            made_at: 42,
            made_by: "audit".into(),
            catalog: Part::Empty,
            conclusions: Part::Empty,
            user: Part::Empty,
            sources: Part::Empty,
            accounts: Part::Empty,
            parental: Part::Empty,
        };
        let mut document = backup::to_json(&bundle);
        document.set("format_version", version.into());
        std::fs::write(&archive, document.to_string_pretty()).unwrap();
        let archive_before = std::fs::read(&archive).unwrap();
        let result = fixture.run("restore", &archive);
        assert_eq!(std::fs::read(&archive).unwrap(), archive_before);
        for (path, before) in &unrelated {
            assert_eq!(std::fs::read(path).unwrap(), *before, "{}", path.display());
        }
        assert!(
            result.status.success(),
            "an independently restorable integrity part was refused (version {version}): {result:?}"
        );
        let output = String::from_utf8_lossy(&result.stdout);
        let summary = output
            .lines()
            .find(|line| line.contains("integrity references"))
            .expect("integrity must appear before confirmation");
        assert!(summary.contains("nothing there yet"), "{output}");
        assert!(output.contains("1 store restored"), "{output}");
        let restored = aede_core::integrity_store::load(&fixture.data)
            .unwrap()
            .unwrap();
        assert_eq!(
            aede_core::integrity_store::to_json(&restored).unwrap(),
            evidence_json
        );
        std::fs::remove_file(aede_core::integrity_store::path(&fixture.data)).unwrap();
    }
}

#[test]
fn a_backup_cannot_replace_an_active_store_or_library_audio() {
    let fixture = Fixture::new("protected_output");
    let path = user::user_path(&fixture.data);
    let original = std::fs::read(&path).unwrap();
    let result = fixture.run("backup", &path);
    assert!(
        !result.status.success(),
        "a backup must preserve active personal data"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);

    let audio = fixture.directory.join("original.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let original = std::fs::read(&audio).unwrap();
    let result = fixture.run("backup", &audio);
    assert!(!result.status.success());
    assert!(std::fs::read(audio).unwrap() == original);
}

#[test]
fn restore_refuses_invalid_later_destinations_before_replacing_any_store() {
    let fixture = Fixture::new("restore_preflight");
    let catalog_path = store::catalog_path(&fixture.data);
    store::save_catalog_only(
        &model::build(Vec::new(), vec!["current-root".into()], 1, &[]),
        &catalog_path,
    )
    .unwrap();
    let before = std::fs::read(&catalog_path).unwrap();
    let bundle = fixture.directory.join("archive.json");
    fixture.bundle(&bundle);
    std::fs::create_dir(sources::sources_path(&fixture.data)).unwrap();
    let result = fixture.run("restore", &bundle);
    assert!(!result.status.success());
    assert_eq!(
        std::fs::read(catalog_path).unwrap(),
        before,
        "no earlier store may be replaced before known-invalid destinations are rejected"
    );
    assert!(!conclusions::conclusions_path(&fixture.data).exists());
}

#[test]
fn restore_keeps_integrity_evidence_when_sqlite_has_pending_recovery_files() {
    use aede_core::integrity_store;

    let fixture = Fixture::new("restore_pending_sqlite");
    let held = integrity_store::Store::default();
    integrity_store::save(&held, &fixture.data).unwrap();
    let integrity = integrity_store::path(&fixture.data);
    let original = std::fs::read(&integrity).unwrap();

    let archive = fixture.directory.join("archive.json");
    fixture.bundle(&archive);
    let mut backup = backup::read(&archive).unwrap();
    let incoming = integrity_store::Store {
        legacy_captured: true,
        ..held
    };
    backup.integrity = Part::Held(integrity_store::to_json(&incoming).unwrap());
    backup::write(&backup, &archive).unwrap();

    let database = fixture.data.join(store::sqlite::FILE);
    let unreadable = b"not an SQLite database";
    std::fs::write(&database, unreadable).unwrap();
    let journal = fixture.data.join(format!("{}-wal", store::sqlite::FILE));
    std::fs::write(&journal, b"retained recovery evidence").unwrap();

    let preview = Command::new(env!("CARGO_BIN_EXE_aede"))
        .arg("restore")
        .arg(&archive)
        .env("AEDE_HOME", &fixture.data)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(!preview.status.success(), "{preview:?}");
    let error = String::from_utf8_lossy(&preview.stderr);
    assert!(error.contains("pending journal files"), "{error}");
    assert!(!error.contains("no terminal to confirm"), "{error}");

    let response = fixture.run("restore", &archive);
    assert!(!response.status.success(), "{response:?}");
    assert!(String::from_utf8_lossy(&response.stderr).contains("pending journal files"));
    assert_eq!(std::fs::read(&integrity).unwrap(), original);
    assert_eq!(std::fs::read(&database).unwrap(), unreadable);
    assert_eq!(
        std::fs::read(&journal).unwrap(),
        b"retained recovery evidence"
    );

    std::fs::remove_file(journal).unwrap();
    let response = fixture.run("restore", &archive);
    assert!(response.status.success(), "{response:?}");
    assert!(
        integrity_store::Store::capture(&fixture.data)
            .unwrap()
            .unwrap()
            .legacy_captured
    );
}

#[test]
fn backup_does_not_capture_legacy_catalogue_when_sqlite_recovery_is_pending() {
    let fixture = Fixture::new("backup_pending_recovery");
    let (legacy, journal) = fixture.orphaned_sqlite_catalogue();
    let original = std::fs::read(&legacy).unwrap();
    let path = fixture.directory.join("backup.aede");

    let response = fixture.run("backup", &path);
    assert!(response.status.success(), "{response:?}");
    let archive = backup::read(&path).unwrap();
    assert!(matches!(archive.catalog, Part::Unreadable(_)));
    assert!(
        archive.user.held().is_some(),
        "personal data is still backed up"
    );
    let user_path = user::user_path(&fixture.data);
    std::fs::remove_file(&user_path).unwrap();
    let response = fixture.run("restore", &path);
    assert!(response.status.success(), "{response:?}");
    assert!(user::load(&user_path).unwrap().is_some());
    assert_eq!(std::fs::read(legacy).unwrap(), original);
    assert_eq!(
        std::fs::read(journal).unwrap(),
        b"retained recovery evidence"
    );
}

#[test]
fn scan_preserves_the_legacy_snapshot_when_sqlite_recovery_is_pending() {
    let fixture = Fixture::new("scan_pending_recovery");
    let (legacy, journal) = fixture.orphaned_sqlite_catalogue();
    let before = [&legacy, &journal].map(|path| std::fs::read(path).unwrap());

    let response = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["scan", "--json"])
        .env("AEDE_HOME", &fixture.data)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(!response.status.success(), "{response:?}");
    assert!(String::from_utf8_lossy(&response.stderr).contains("pending journal files"));
    assert_eq!(
        [&legacy, &journal].map(|path| std::fs::read(path).unwrap()),
        before
    );
    assert!(!conclusions::conclusions_path(&fixture.data).exists());
}

#[test]
fn restore_refuses_json_fallback_with_orphaned_sqlite_recovery_files() {
    let fixture = Fixture::new("restore_pending_recovery");
    let (legacy, journal) = fixture.orphaned_sqlite_catalogue();
    let current_user = user::user_path(&fixture.data);
    let original = [&legacy, &journal, &current_user].map(|path| std::fs::read(path).unwrap());
    let archive = fixture.directory.join("backup.aede");
    fixture.bundle(&archive);

    let response = fixture.run("restore", &archive);
    assert!(!response.status.success(), "{response:?}");
    let error = String::from_utf8_lossy(&response.stderr);
    assert!(error.contains("pending journal files"), "{error}");
    assert_eq!(
        [&legacy, &journal, &current_user].map(|path| std::fs::read(path).unwrap()),
        original
    );
    assert!(!conclusions::conclusions_path(&fixture.data).exists());
    assert!(!fixture.data.join(store::sqlite::FILE).exists());

    std::fs::remove_file(journal).unwrap();
    let response = fixture.run("restore", &archive);
    assert!(response.status.success(), "{response:?}");
    assert_eq!(
        store::load_catalog_only(&legacy)
            .unwrap()
            .unwrap()
            .scanned_at,
        42
    );
}

#[test]
fn restore_preserves_the_input_archive_when_it_names_a_store_destination() {
    let fixture = Fixture::new("restore_input_alias");
    let bundle = store::catalog_path(&fixture.data);
    fixture.bundle(&bundle);
    let before = std::fs::read(&bundle).unwrap();
    let result = fixture.run("restore", &bundle);
    assert!(
        !result.status.success(),
        "restoring must not overwrite its source archive"
    );
    assert_eq!(std::fs::read(bundle).unwrap(), before);
}

#[test]
fn restore_preserves_its_archive_when_case_aliases_name_a_store_destination() {
    let fixture = Fixture::new("restore_case_alias");
    let bundle = store::catalog_path(&fixture.data);
    fixture.bundle(&bundle);
    let before = std::fs::read(&bundle).unwrap();
    let alias = fixture.data.join("CATALOG.JSON");
    if alias.exists() {
        let result = fixture.run("restore", &alias);
        assert!(
            !result.status.success(),
            "filesystem aliases of the input archive must be refused"
        );
        assert_eq!(std::fs::read(&bundle).unwrap(), before);
    } else {
        // On a case-sensitive filesystem this spelling is a missing file.
        let result = fixture.run("restore", &alias);
        assert!(!result.status.success());
        assert_eq!(std::fs::read(&bundle).unwrap(), before);
    }
}

#[test]
fn malformed_archives_leave_current_stores_unchanged() {
    let fixture = Fixture::new("corrupt_archive");
    let current = user::user_path(&fixture.data);
    let before = std::fs::read(&current).unwrap();
    let archive = fixture.directory.join("archive.json");
    for text in ["{", "not json", "{\"format_version\":999}"] {
        std::fs::write(&archive, text).unwrap();
        let result = fixture.run("restore", &archive);
        assert!(!result.status.success());
        assert_eq!(std::fs::read(&current).unwrap(), before);
        assert!(!store::catalog_path(&fixture.data).exists());
        assert!(!conclusions::conclusions_path(&fixture.data).exists());
        assert!(!sources::sources_path(&fixture.data).exists());
    }
}

#[cfg(unix)]
#[test]
fn restore_refuses_special_files_without_waiting_for_input() {
    let fixture = Fixture::new("special_archive");
    let archive = fixture.directory.join("archive.json");
    assert!(
        Command::new("mkfifo")
            .arg(&archive)
            .status()
            .unwrap()
            .success()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_aede"))
        .arg("restore")
        .arg(&archive)
        .arg("--yes")
        .env("AEDE_HOME", &fixture.data)
        .env("NO_COLOR", "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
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
    assert!(!timed_out, "restore must refuse a FIFO before opening it");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("ordinary file"));
}

#[test]
fn readable_parts_restore_while_an_unsupported_part_and_its_destination_remain_untouched() {
    let fixture = Fixture::new("partial_archive");
    let archive = fixture.directory.join("archive.json");
    fixture.bundle(&archive);
    let mut document = aede_core::json::parse(&std::fs::read_to_string(&archive).unwrap()).unwrap();
    let mut source_document = document.get("sources").unwrap().clone();
    source_document.set("format_version", 999u32.into());
    document.set("sources", source_document);
    std::fs::write(&archive, document.to_string_pretty()).unwrap();
    let original = std::fs::read(&archive).unwrap();
    // Skipped parts are never preflighted for writing or deleted.
    let source_folder = sources::sources_path(&fixture.data);
    std::fs::create_dir(&source_folder).unwrap();
    std::fs::write(source_folder.join("sentinel"), b"retain this").unwrap();
    let result = fixture.run("restore", &archive);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("3 stores restored"));
    assert_eq!(
        std::fs::read(source_folder.join("sentinel")).unwrap(),
        b"retain this"
    );
    assert!(store::catalog_path(&fixture.data).is_file());
    assert!(conclusions::conclusions_path(&fixture.data).is_file());
    assert_eq!(std::fs::read(archive).unwrap(), original);
}

#[test]
fn parental_rules_round_trip_privately_and_legacy_empty_parts_preserve_them() {
    let fixture = Fixture::new("parental_restore");
    let policy_path = aede_core::parental::path(&fixture.data);
    let mut policies = aede_core::parental::ParentalStore::default();
    let policy = aede_core::parental::Policy {
        enabled: true,
        radio_allowed: false,
        ..Default::default()
    };
    policies.set_policy("child", policy, 0).unwrap();
    policies.save(&policy_path).unwrap();
    let bundle = fixture.directory.join("private-backup.json");
    let result = fixture.run("backup", &bundle);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let held = backup::read(&bundle).unwrap();
    assert!(
        !held
            .parental
            .held()
            .unwrap()
            .policy("child")
            .policy
            .radio_allowed
    );
    std::fs::remove_file(&policy_path).unwrap();
    let restored = fixture.run("restore", &bundle);
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    assert!(
        !aede_core::parental::ParentalStore::load(&policy_path)
            .unwrap()
            .policy("child")
            .policy
            .radio_allowed
    );
    let empty_parental = fixture.directory.join("older-backup.json");
    fixture.bundle(&empty_parental);
    let before = std::fs::read(&policy_path).unwrap();
    assert!(fixture.run("restore", &empty_parental).status.success());
    assert_eq!(std::fs::read(&policy_path).unwrap(), before);
    assert!(!fixture.run("backup", &policy_path).status.success());
    assert_eq!(std::fs::read(&policy_path).unwrap(), before);
}
