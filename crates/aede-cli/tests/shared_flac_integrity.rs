//! The album shield's CLI worker must use the analysis core, regardless of host tools.
#[path = "annotation_command_support/mod.rs"]
#[allow(dead_code)]
mod support;

#[test]
fn m2_jobs_audit_exact_decode_worker_reports_missing_files_without_losing_other_verdicts() {
    use std::process::{Command, Stdio};

    let library = support::PersonalLibrary::new();
    let music = std::fs::canonicalize(&library.dir).unwrap().join("music");
    std::fs::create_dir(&music).unwrap();
    let present = music.join("01-present.flac");
    let missing = music.join("02-missing.flac");
    let unlisted = music.join("03-unlisted.flac");
    let replaced = music.join("04-replaced.flac");
    let unknown = music.join("unknown.flac");
    let absent_folder = music.join("absent-folder");
    let original = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-core/tests/fixtures/track.flac"),
    )
    .unwrap();
    for path in [&present, &missing, &unlisted, &replaced] {
        std::fs::write(path, &original).unwrap();
    }
    let mut catalog = aede_core::model::build(
        [&present, &missing, &replaced]
            .into_iter()
            .enumerate()
            .map(|(index, path)| {
                let mut tags = aede_core::tags::RawTags::default();
                tags.insert("title", format!("Track {}", index + 1));
                tags.insert("artist", "Fixture Artist");
                tags.insert("album", "Fixture Album");
                tags.insert("tracknumber", (index + 1).to_string());
                aede_core::model::ScannedFile {
                    path: path.to_str().unwrap().into(),
                    size: original.len() as u64,
                    mtime: aede_core::clock::mtime_seconds(&std::fs::metadata(path).unwrap()),
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec![music.to_str().unwrap().into()],
        1,
        &[],
    );
    for file in &mut catalog.files {
        file.properties.codec = "flac".into();
    }
    assert_eq!(catalog.releases.len(), 1);
    assert_eq!(catalog.releases[0].track_ids.len(), 3);
    aede_core::store::save(&catalog, &aede_core::store::catalog_path(&library.dir)).unwrap();
    std::fs::remove_file(&missing).unwrap();
    let replacement = include_bytes!("../../aede-core/tests/fixtures/hires.flac");
    assert_ne!(replacement.len(), original.len());
    std::fs::write(&replaced, replacement).unwrap();
    let stored = ["catalog.json", "conclusions.json", "user.json"]
        .map(|name| std::fs::read(library.dir.join(name)).ok());
    for (selected, expected) in [
        (vec![&present], Some(vec![(&present, "ok")])),
        (vec![&unlisted], None),
        (vec![&unknown], None),
        (vec![&absent_folder], None),
        (
            vec![&present, &missing],
            Some(vec![(&present, "ok"), (&missing, "ko")]),
        ),
        (vec![&missing], Some(vec![(&missing, "ko")])),
        (
            vec![&present, &replaced],
            Some(vec![(&present, "ok"), (&replaced, "ko")]),
        ),
    ] {
        // This is the exact file-vector argument shape of JobRequest::Check.
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["check", "--decode-test", "--json"])
            .arg(format!("--data={}", library.dir.display()))
            .arg("--")
            .args(&selected)
            .env_remove("AEDE_DELEGATED_CHILD")
            .env_remove("AEDE_DELEGATED_DATA_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&output.stdout);
        let report = aede_core::json::parse(&shown);
        if let Some(expected) = expected {
            let failed = expected.iter().any(|(_, status)| *status == "ko");
            assert_eq!(output.status.code(), Some(i32::from(failed)));
            let report = report.unwrap_or_else(|error| {
                panic!(
                    "every selected catalogue file needs a verdict, including an unavailable one: selected={selected:?}, stdout={shown:?}, stderr={:?}, parse={error}",
                    String::from_utf8_lossy(&output.stderr)
                )
            });
            let rows = report.get("files").unwrap().as_arr().unwrap();
            assert_eq!(rows.len(), expected.len());
            for (row, (path, status)) in rows.iter().zip(expected) {
                assert_eq!(row.field_str("path").as_deref(), path.to_str());
                assert_eq!(row.field_str("status").as_deref(), Some(status));
                if path == &replaced {
                    assert!(
                        row.field_str("message")
                            .unwrap()
                            .contains("changed since the scan")
                    );
                }
            }
        } else {
            assert!(!output.status.success(), "unknown selection {selected:?}");
            assert!(report.is_err(), "unknown paths cannot select another file");
        }
        assert_eq!(
            ["catalog.json", "conclusions.json", "user.json"]
                .map(|name| std::fs::read(library.dir.join(name)).ok()),
            stored
        );
        assert_eq!(std::fs::read(&present).unwrap(), original);
        assert_eq!(std::fs::read(&unlisted).unwrap(), original);
        assert_eq!(std::fs::read(&replaced).unwrap().as_slice(), replacement);
        assert!(!missing.exists());
    }
}

#[cfg(unix)]
#[test]
fn album_decode_worker_uses_analysis_core_instead_of_an_installed_flac_program() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};
    let library = support::PersonalLibrary::new();
    let path = library.dir.join("source.flac");
    let original = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-core/tests/fixtures/track.flac"),
    )
    .unwrap();
    std::fs::write(&path, &original).unwrap();
    let mut catalog = library.catalog.clone();
    catalog.files[0].path = path.to_str().unwrap().into();
    catalog.files[0].properties.codec = "flac".into();
    let metadata = std::fs::metadata(&path).unwrap();
    catalog.files[0].size = metadata.len();
    catalog.files[0].mtime = aede_core::clock::mtime_seconds(&metadata);
    aede_core::store::save(&catalog, &aede_core::store::catalog_path(&library.dir)).unwrap();
    let bin = library.dir.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = library.dir.join("external-was-run");
    let program = bin.join("flac");
    std::fs::write(
        &program,
        b"#!/bin/sh\nprintf called > \"$AEDE_TEST_MARKER\"\nexit 17\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["check", "--decode-test", "--json"])
        .arg(format!("--data={}", library.dir.display()))
        .env("PATH", &bin)
        .env("AEDE_TEST_MARKER", &marker)
        .env_remove("AEDE_DELEGATED_CHILD")
        .env_remove("AEDE_DELEGATED_DATA_DIR")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = aede_core::json::parse(&String::from_utf8(output.stdout).unwrap()).unwrap();
    let rows = value.get("files").unwrap().as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].field_str("status").as_deref(), Some("ok"));
    assert!(
        rows[0]
            .field_str("verifier")
            .unwrap()
            .contains("FlacCompagnon")
    );
    assert!(!marker.exists());
    assert_eq!(std::fs::read(path).unwrap(), original);
}
