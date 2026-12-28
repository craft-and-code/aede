//! Output safety must be checked before a command mutates personal data.

use aede_core::model::{self, EntityKind, ScannedFile};
use aede_core::user::{self, EntityRef, LOCAL_USER, UserData};
use aede_core::{json, store, tags};
use std::path::PathBuf;
use std::process::Command;

struct OutputDirectory(PathBuf);

impl Drop for OutputDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn export_reports_a_failed_standard_output_write() {
    let fixture = OutputDirectory(
        std::env::temp_dir().join(format!("aede-catalogue-full-stdout-{}", std::process::id())),
    );
    let catalogue = store::catalog_path(&fixture.0);
    store::save_catalog_only(&model::Catalog::default(), &catalogue).unwrap();

    for format in ["--json", "--csv"] {
        let stdout = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["export", format, "--data"])
            .arg(&fixture.0)
            .env("NO_COLOR", "1")
            .stdout(stdout)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(1), "{format}: {error}");
        assert!(
            error.contains("cannot write export to standard output"),
            "{format}: {error}"
        );
    }
}

#[test]
fn export_preserves_sqlite_migration_backups_and_future_catalogue_paths() {
    let directory = OutputDirectory(std::env::temp_dir().join(format!(
        "aede-catalogue-archive-output-{}",
        std::process::id()
    )));
    let data = directory.0.join("data");
    let catalogue = store::catalog_path(&data);
    store::save_catalog_only(&model::Catalog::default(), &catalogue).unwrap();
    let before = std::fs::read(&catalogue).unwrap();
    let migration = data.join("catalog-v1-0.sqlite3.bak");
    std::fs::write(&migration, b"retained migration backup").unwrap();

    let run = |words: &[&str], output: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(words)
            .arg(output)
            .arg("--data")
            .arg(&data)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    let future = data.join(store::sqlite::FILE);
    let misplaced = future.join("report.json");
    let independent = directory.0.join("catalog-v1-0.sqlite3.bak");
    let exported = run(&["export", "--json", "--output"], &independent);
    assert!(exported.status.success(), "{exported:?}");
    assert!(independent.is_file());
    let mut failures = Vec::new();
    for (words, destination, protected) in [
        (
            &["export", "--json", "--output"][..],
            migration.as_path(),
            "migration backup",
        ),
        (
            &["backup", "--yes"][..],
            migration.as_path(),
            "migration backup",
        ),
        (
            &["export", "--json", "--output"][..],
            misplaced.as_path(),
            "active Aède store",
        ),
    ] {
        std::fs::write(&migration, b"retained migration backup").unwrap();
        let result = run(words, destination);
        if result.status.success()
            || !String::from_utf8_lossy(&result.stderr).contains(protected)
            || std::fs::read(&migration).unwrap() != b"retained migration backup"
        {
            failures.push(format!("{destination:?}: {result:?}"));
        }
    }

    assert_eq!(std::fs::read(catalogue).unwrap(), before);
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(
        !future.exists(),
        "an export cannot occupy a future catalogue's path"
    );
}

#[cfg(unix)]
#[test]
fn structural_export_reserves_a_missing_store_target_without_blocking_other_reports() {
    let fixture = OutputDirectory(
        std::env::temp_dir().join(format!("aede-dangling-store-output-{}", std::process::id())),
    );
    let data = fixture.0.join("data");
    let catalogue = store::catalog_path(&data);
    let contents = model::Catalog::default();
    store::save_catalog_only(&contents, &catalogue).unwrap();
    let before = std::fs::read(&catalogue).unwrap();

    let link = aede_core::conclusions::conclusions_path(&data);
    let relative_target = std::path::Path::new("../offline/conclusions.json");
    let target = fixture.0.join("offline/conclusions.json");
    std::os::unix::fs::symlink(relative_target, &link).unwrap();
    let run = |destination: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["export", "--json", "--output"])
            .arg(destination)
            .arg("--data")
            .arg(&data)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };

    let report = fixture.0.join("reports/catalog.json");
    let exported = run(&report);
    assert!(exported.status.success(), "{exported:?}");
    assert_eq!(
        std::fs::read_to_string(report).unwrap(),
        store::to_json(&contents).to_string_pretty()
    );

    for destination in [&target, &target.join("report.json")] {
        let refused = run(destination);
        assert!(!refused.status.success(), "{refused:?}");
        assert!(String::from_utf8_lossy(&refused.stderr).contains("active Aède store"));
    }
    assert!(!target.parent().unwrap().exists());
    assert_eq!(std::fs::read_link(link).unwrap(), relative_target);
    assert_eq!(std::fs::read(catalogue).unwrap(), before);
}

#[test]
fn exports_and_backups_preserve_retained_eac_observations() {
    let fixture = OutputDirectory(
        std::env::temp_dir().join(format!("aede-eac-export-output-{}", std::process::id())),
    );
    let data = fixture.0.join("data");
    store::save_catalog_only(&model::Catalog::default(), &store::catalog_path(&data)).unwrap();
    let evidence = data.join("eac");
    std::fs::create_dir(&evidence).unwrap();
    let observation = evidence.join("11111111111111111111111111111111.json");
    let original = br#"{"version":1,"stamps":[],"report":{"reference":"release:example","checked_at":null,"current":false,"logs":[]}}"#;
    std::fs::write(&observation, original).unwrap();

    for words in [&["export", "--output"][..], &["backup", "--yes"][..]] {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("--data")
            .arg(&data)
            .args(words)
            .arg(&observation)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("EAC observation"));
        assert_eq!(std::fs::read(&observation).unwrap(), original);
    }
}

#[cfg(unix)]
#[test]
fn a_broken_store_link_does_not_block_an_independent_structural_export() {
    let fixture = OutputDirectory(
        std::env::temp_dir().join(format!("aede-cyclic-store-link-{}", std::process::id())),
    );
    let data = fixture.0.join("data");
    store::save_catalog_only(&model::Catalog::default(), &store::catalog_path(&data)).unwrap();
    let sources = aede_core::sources::sources_path(&data);
    let name = sources.file_name().unwrap();
    std::os::unix::fs::symlink(name, &sources).unwrap();
    let report = fixture.0.join("catalogue-export.json");
    let run = |option: &str, destination: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["export", option, "--data"])
            .arg(&data)
            .arg("--output")
            .arg(destination)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    let exported = run("--json", &report);
    assert!(exported.status.success(), "{exported:?}");
    let original = std::fs::read(&report).unwrap();
    assert!(!run("--graph", &report).status.success());
    assert!(!run("--json", &sources).status.success());
    assert_eq!(std::fs::read(&report).unwrap(), original);
    assert_eq!(std::fs::read_link(&sources).unwrap(), PathBuf::from(name));
}

#[cfg(unix)]
#[test]
fn graph_export_distinguishes_unavailable_layers_from_absent_ones() {
    let fixture = OutputDirectory(std::env::temp_dir().join(format!(
        "aede-unavailable-graph-layer-{}",
        std::process::id()
    )));
    let data = fixture.0.join("data");
    store::save_catalog_only(&model::Catalog::default(), &store::catalog_path(&data)).unwrap();
    let report = fixture.0.join("graph.json");
    let run = |option: &str| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["export", option, "--data"])
            .arg(&data)
            .arg("--output")
            .arg(&report)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    let baseline = run("--graph");
    assert!(baseline.status.success(), "{baseline:?}");
    let previous = std::fs::read(&report).unwrap();

    for store in [
        aede_core::conclusions::conclusions_path(&data),
        aede_core::sources::sources_path(&data),
        user::user_path(&data),
    ] {
        let missing = fixture.0.join("offline").join(store.file_name().unwrap());
        std::os::unix::fs::symlink(&missing, &store).unwrap();
        let failure = run("--graph");
        assert!(!failure.status.success(), "{store:?}: {failure:?}");
        assert!(
            String::from_utf8_lossy(&failure.stderr).contains("store link target is unavailable")
        );
        assert_eq!(std::fs::read(&report).unwrap(), previous);
        let structural = run("--json");
        assert!(structural.status.success(), "{structural:?}");
        std::fs::write(&report, &previous).unwrap();
        std::fs::remove_file(store).unwrap();
    }
}

#[test]
fn m0_audit_csv_separator_refusals_preserve_existing_reports_and_literal_text() {
    let directory = OutputDirectory(std::env::temp_dir().join(format!(
        "aede-csv-separator-admission-{}",
        std::process::id()
    )));
    let title = "Say \"Hello\", then\nkeep this\rline";
    let mut tags = tags::RawTags::default();
    tags.insert("title", title);
    tags.insert("artist", "Artist");
    tags.insert("album", "Album");
    let catalog = model::build(
        vec![ScannedFile {
            path: "/music/Album/01 quoted.flac".into(),
            size: 123,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        1,
        &[],
    );
    let catalog_path = store::catalog_path(&directory.0);
    let user_path = user::user_path(&directory.0);
    store::save(&catalog, &catalog_path).unwrap();
    let mut data = UserData::default();
    let reference = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    data.entry(LOCAL_USER, &reference, 1).note = Some("Keep this private note".into());
    user::save(&data, &user_path).unwrap();
    let catalog_before = std::fs::read(&catalog_path).unwrap();
    let user_before = std::fs::read(&user_path).unwrap();
    let report = directory.0.join("tracks.csv");
    let previous = b"previous complete report\r\n";
    let run = |separator: &str| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["export", "--csv", "--tracks", "--separator", separator])
            .arg(format!("--data={}", directory.0.display()))
            .arg(format!("--output={}", report.display()))
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    let mut accepted = Vec::new();
    for separator in ["\"", "\r", "\n"] {
        std::fs::write(&report, previous).unwrap();
        let result = run(separator);
        if result.status.success() || std::fs::read(&report).unwrap() != previous {
            accepted.push(format!(
                "separator={separator:?}, success={}, report_preserved={}",
                result.status.success(),
                std::fs::read(&report).unwrap() == previous
            ));
        }
        assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_before);
        assert_eq!(std::fs::read(&user_path).unwrap(), user_before);
    }
    for separator in [",", ";", "tab", "|"] {
        let result = run(separator);
        assert!(result.status.success(), "{separator:?}: {result:?}");
        let text = std::fs::read_to_string(&report).unwrap();
        assert!(
            text.contains("\"Say \"\"Hello\"\", then\nkeep this\rline\""),
            "valid delimiters must retain quoted multiline values: {text:?}"
        );
    }
    assert_eq!(std::fs::read(&catalog_path).unwrap(), catalog_before);
    assert_eq!(std::fs::read(&user_path).unwrap(), user_before);
    assert!(
        accepted.is_empty(),
        "CSV structural delimiters must be refused before report replacement: {accepted:#?}"
    );
}

#[test]
fn track_json_is_written_to_the_requested_file_with_its_rich_fields() {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = OutputDirectory(std::env::temp_dir().join(format!(
        "aede-track-json-output-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )));
    let mut tags = tags::RawTags::default();
    tags.insert("title", "Only song");
    tags.insert("artist", "Artist");
    let catalog = model::build(
        vec![ScannedFile {
            path: "/music/song.flac".into(),
            size: 123,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        1,
        &[],
    );
    store::save(&catalog, &store::catalog_path(&dir.0)).unwrap();
    let output = dir.0.join("reports/song.json");
    let result = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["track", "Only song", "--json"])
        .arg(format!("--data={}", dir.0.display()))
        .arg(format!("--output={}", output.display()))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result);
    assert!(
        output.is_file(),
        "JSON was printed instead of saved: {:?}",
        result
    );
    let saved = json::parse(&std::fs::read_to_string(&output).unwrap()).unwrap();
    let tracks = saved.as_arr().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].field_str("title").as_deref(), Some("Only song"));
    assert_eq!(
        tracks[0].field_str("path").as_deref(),
        Some("/music/song.flac")
    );
    assert_eq!(tracks[0].field_u64("size"), Some(123));
    assert!(tracks[0].get("credits").unwrap().as_arr().is_some());
}

#[test]
fn playlist_refuses_a_catalogued_file_where_a_folder_is_required() {
    let fixture = OutputDirectory(
        std::env::temp_dir().join(format!("aede-playlist-file-operand-{}", std::process::id())),
    );
    let album = fixture.0.join("Album");
    let data = fixture.0.join("data");
    let source = album.join("01.flac");
    let audio = include_bytes!("../../aede-core/tests/fixtures/track.flac");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::write(&source, audio).unwrap();
    let (catalog, _) = aede_core::scan::scan(
        std::slice::from_ref(&album),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    store::save_catalog_only(&catalog, &store::catalog_path(&data)).unwrap();
    let run = |selection: &std::path::Path, preview: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command.arg("playlist").arg("--data").arg(&data);
        if preview {
            command.arg("--dry-run");
        }
        command
            .arg(selection)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };

    for preview in [false, true] {
        let output = run(&source, preview);
        assert!(!output.status.success(), "{output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("01.flac") && error.contains("not a folder"),
            "{error}"
        );
    }
    let preview = run(&album, true);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Album.m3u"));
    assert!(!album.join("Album.m3u").exists());
    assert_eq!(std::fs::read(source).unwrap(), audio);
}

#[test]
fn playlist_preview_reports_unwritable_destinations_without_planning_them() {
    let fixture = OutputDirectory(std::env::temp_dir().join(format!(
        "aede-playlist-preview-output-{}",
        std::process::id()
    )));
    let root = fixture.0.join("music");
    let data = fixture.0.join("data");
    let ready = root.join("Ready/Ready.m3u");
    let blocked = root.join("Blocked/Blocked.m3u");
    let offline = root.join("Offline");
    std::fs::create_dir_all(ready.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&blocked).unwrap();
    let tracks = ["Ready", "Blocked", "Offline"]
        .into_iter()
        .map(|album| {
            let mut tags = tags::RawTags::default();
            tags.insert("album", album);
            tags.insert("artist", "Artist");
            ScannedFile {
                path: root.join(album).join("01.flac").to_str().unwrap().into(),
                size: 123,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let catalog = model::build(tracks, vec![root.to_str().unwrap().into()], 1, &[]);
    let catalog_path = store::catalog_path(&data);
    store::save_catalog_only(&catalog, &catalog_path).unwrap();
    let before = std::fs::read(&catalog_path).unwrap();
    let run = |options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("playlist")
            .arg("--data")
            .arg(&data)
            .args(options)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };

    let preview = run(&["--dry-run"]);
    assert!(!preview.status.success(), "{preview:?}");
    let report = String::from_utf8(preview.stdout).unwrap();
    let (plan, failures) = report.split_once("What could not be written").unwrap();
    assert!(plan.contains("Ready.m3u"), "{report}");
    assert!(
        !plan.contains("Blocked.m3u") && !plan.contains("Offline.m3u"),
        "{report}"
    );
    assert!(
        failures.contains("Blocked.m3u") && failures.contains("Offline.m3u"),
        "{report}"
    );
    assert!(!ready.exists());

    let write = run(&[]);
    assert!(!write.status.success(), "{write:?}");
    assert!(
        std::fs::read_to_string(ready)
            .unwrap()
            .ends_with("01.flac\n")
    );
    assert!(blocked.is_dir());
    assert!(!offline.exists());
    assert_eq!(std::fs::read(catalog_path).unwrap(), before);
}

#[test]
fn export_checks_raw_parent_components_before_creating_a_destination() {
    let directory = OutputDirectory(std::env::temp_dir().join(format!(
        "aede-export-parent-components-{}",
        std::process::id()
    )));
    let data = directory.0.join("data");
    store::save_catalog_only(&model::Catalog::default(), &store::catalog_path(&data)).unwrap();
    std::fs::create_dir(directory.0.join("existing")).unwrap();
    std::fs::write(directory.0.join("file"), b"ordinary file").unwrap();
    let original = directory.0.join("original");
    let audio = include_bytes!("../../aede-core/tests/fixtures/track.flac");
    std::fs::write(&original, audio).unwrap();

    let run = |arg: &str| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .current_dir(&directory.0)
            .arg("--data")
            .arg(&data)
            .args(["export", "--output", arg])
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    for (argument, reason) in [
        ("missing/../original", "parent of an absent component"),
        ("file/../report.json", "path ancestor is not a directory"),
    ] {
        let output = run(argument);
        assert!(!output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{output:?}"
        );
    }
    assert_eq!(std::fs::read(&original).unwrap(), audio.as_slice());
    assert!(!directory.0.join("missing").exists());
    assert!(!directory.0.join("report.json").exists());

    let output = run("existing/../report.json");
    assert!(output.status.success(), "{output:?}");
    assert!(directory.0.join("report.json").is_file());
}

#[test]
fn unsafe_outputs_are_refused_before_a_manual_reattachment_is_saved() {
    let dir = std::env::temp_dir().join(format!("aede-export-preflight-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let catalog = model::build(
        vec![ScannedFile {
            path: "/new/a.flac".into(),
            size: 1,
            mtime: 1,
            tags: tags::RawTags::default(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/new".into()],
        1,
        &[],
    );
    store::save(&catalog, &store::catalog_path(&dir)).unwrap();
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &from, 1).note = Some("keep the original attachment".into());
    user::save(&data, &user::user_path(&dir)).unwrap();
    let before = std::fs::read(user::user_path(&dir)).unwrap();
    let audio = dir.join("original.flac");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-core/tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let audio_before = std::fs::read(&audio).unwrap();
    let outputs = vec![user::user_path(&dir), audio.clone(), dir.clone()];
    #[cfg(unix)]
    let outputs = {
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&audio, &link).unwrap();
        outputs
            .into_iter()
            .chain(std::iter::once(link))
            .collect::<Vec<_>>()
    };
    for output in outputs {
        let result = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args([
                "notes",
                "--relink=track:/old/a.flac",
                "--to=track:/new/a.flac",
                "--json",
            ])
            .arg(format!("--data={}", dir.display()))
            .arg(format!("--output={}", output.display()))
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(
            !result.status.success(),
            "accepted unsafe output {}",
            output.display()
        );
        assert_eq!(
            std::fs::read(user::user_path(&dir)).unwrap(),
            before,
            "the relink was saved before refusing {}: {}",
            output.display(),
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(std::fs::read(&audio).unwrap(), audio_before);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
