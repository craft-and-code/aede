//! Scan previews report changes without publishing any of the independent stores.

use std::path::{Path, PathBuf};
use std::process::Command;

use aede_core::json::{self, Json};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT_SANDBOX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = NEXT_SANDBOX.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "aede_scan_preview_{}_{nonce}_{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn fixture(&self, relative: &str) -> PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
            &path,
        )
        .unwrap();
        path
    }

    fn run(&self, data: &Path, extra: &[&str]) -> Json {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("--data")
            .arg(data)
            .arg("scan")
            .args(extra)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        json::parse(&String::from_utf8(output.stdout).unwrap()).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_replacement_scan_describes_removal_from_the_catalogue() {
    let sandbox = Sandbox::new();
    let dropped = sandbox.fixture("previous/track.flac");
    let retained = sandbox.fixture("retained/track.flac");
    let data = sandbox.0.join("data");
    let initial_root = dropped.parent().unwrap().to_str().unwrap();
    let retained_root = retained.parent().unwrap().to_str().unwrap();
    sandbox.run(&data, &[initial_root, retained_root, "--json"]);
    let catalog_path = aede_core::store::catalog_path(&data);
    let before = std::fs::read(&catalog_path).unwrap();

    for (dry_run, label) in [
        (true, "Would remove from catalogue"),
        (false, "Removed from catalogue"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command
            .arg("--data")
            .arg(&data)
            .args(["scan", "--replace", retained_root]);
        if dry_run {
            command.arg("--dry-run");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains(label), "{stdout}");
        assert!(dropped.is_file());
        if dry_run {
            assert_eq!(std::fs::read(&catalog_path).unwrap(), before);
        }
    }
    let catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
    assert_eq!(catalog.files.len(), 1);
    assert_eq!(Path::new(&catalog.files[0].path), retained.as_path());
}

#[test]
fn a_replacement_scan_validates_relative_ancestors_before_selecting_a_root() {
    let sandbox = Sandbox::new();
    let original = sandbox.fixture("original/track.flac");
    sandbox.fixture("retained/track.flac");
    sandbox.fixture("hop/track.flac");
    let data = sandbox.0.join("data");
    sandbox.run(
        &data,
        &[original.parent().unwrap().to_str().unwrap(), "--json"],
    );
    let catalog_path = aede_core::store::catalog_path(&data);
    let before = std::fs::read(&catalog_path).unwrap();
    let replace = |root: &Path, flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .current_dir(&sandbox.0)
            .arg("--data")
            .arg(&data)
            .args(["scan", "--replace", "--json"])
            .arg(root)
            .args(flags)
            .output()
            .unwrap()
    };

    for (ancestor, reason) in [
        ("hop/track.flac", "path ancestor is not a directory"),
        ("missing", "parent of an absent component is unknown"),
    ] {
        let root = Path::new(ancestor).join("..").join("retained");
        for flags in [&["--dry-run"][..], &[]] {
            let output = replace(&root, flags);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{output:?}");
            assert!(stderr.contains(reason), "{stderr}");
            assert_eq!(std::fs::read(&catalog_path).unwrap(), before);
        }
    }

    let valid = Path::new("hop").join("..").join("retained");
    let output = replace(&valid, &["--dry-run"]);
    assert!(output.status.success(), "{output:?}");
    let preview = json::parse(&String::from_utf8(output.stdout).unwrap()).unwrap();
    let retained = sandbox.0.join("retained");
    assert_eq!(
        preview.get("roots"),
        Some(&Json::Arr(vec![retained.to_str().unwrap().into()]))
    );
    assert_eq!(std::fs::read(&catalog_path).unwrap(), before);
}

#[test]
fn an_explicit_hidden_root_survives_scans_of_its_watched_parent() {
    let sandbox = Sandbox::new();
    let visible = sandbox.fixture("music/visible/main.flac");
    let explicit = sandbox.fixture("music/.archive/album/track.flac");
    let implicit = sandbox.fixture("music/.elsewhere/track.flac");
    let parent = sandbox.0.join("music");
    let visible_root = visible.parent().unwrap().to_str().unwrap();
    let selected = explicit.parent().unwrap().to_str().unwrap();
    let expected_roots = Json::Arr(vec![parent.to_str().unwrap().into(), selected.into()]);
    let expected_added = Json::Arr(vec![explicit.to_str().unwrap().into()]);

    for (backend, sqlite) in [("json", false), ("sqlite", true)] {
        let data = sandbox.0.join(backend);
        if sqlite {
            let migration = Command::new(env!("CARGO_BIN_EXE_aede"))
                .arg("--data")
                .arg(&data)
                .arg("migrate-sqlite")
                .output()
                .unwrap();
            assert!(migration.status.success(), "{migration:?}");
        }
        sandbox.run(&data, &[parent.to_str().unwrap(), "--json"]);
        let path = aede_core::store::catalog_path(&data);
        let before = std::fs::read(&path).unwrap();
        let preview = sandbox.run(&data, &[visible_root, selected, "--dry-run", "--json"]);
        assert_eq!(preview.get("added"), Some(&expected_added), "{backend}");
        assert_eq!(preview.get("roots"), Some(&expected_roots), "{backend}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{backend}");

        sandbox.run(&data, &[selected, "--json"]);
        let inclusive = sandbox.run(&data, &["--include-hidden", "--json"]);
        assert_eq!(inclusive.get("roots"), Some(&expected_roots), "{backend}");
        let normal = sandbox.run(&data, &["--json"]);
        assert_eq!(normal.get("roots"), Some(&expected_roots), "{backend}");
        assert_eq!(
            normal.get("removed"),
            Some(&Json::Arr(vec![implicit.to_str().unwrap().into()])),
            "{backend}"
        );
        let stored = aede_core::store::load(&path).unwrap().unwrap();
        assert!(
            stored
                .files
                .iter()
                .any(|file| file.path == explicit.to_str().unwrap())
        );
    }
}

#[test]
fn adding_a_parent_keeps_an_unavailable_watched_child_in_json_and_sqlite() {
    for (backend, sqlite) in [("json", false), ("sqlite", true)] {
        let sandbox = Sandbox::new();
        let song = sandbox.fixture("music/archive/album/song.flac");
        let visible = sandbox.fixture("music/new.flac");
        let album = song.parent().unwrap();
        let parent = visible.parent().unwrap().to_str().unwrap();
        let selected = album.to_str().unwrap();
        let data = sandbox.0.join(backend);
        if sqlite {
            let migration = Command::new(env!("CARGO_BIN_EXE_aede"))
                .arg("--data")
                .arg(&data)
                .arg("migrate-sqlite")
                .output()
                .unwrap();
            assert!(migration.status.success(), "{migration:?}");
        }
        sandbox.run(&data, &[selected, "--json"]);
        let catalog_path = aede_core::store::catalog_path(&data);
        let before = std::fs::read(&catalog_path).unwrap();
        let source_bytes = std::fs::read(&song).unwrap();
        let away = sandbox.0.join("offline");
        std::fs::rename(album, &away).unwrap();
        let expected_roots = Json::Arr(vec![parent.into(), selected.into()]);

        for flags in [&[parent, "--json", "--dry-run"][..], &[parent, "--json"]] {
            let result = sandbox.run(&data, flags);
            assert_eq!(result.get("roots"), Some(&expected_roots), "{backend}");
            assert_eq!(result.get("removed").unwrap().as_arr().unwrap().len(), 0);
            assert_eq!(
                result.get("counts").unwrap().field_u64("preserved"),
                Some(1)
            );
            assert_eq!(
                result.get("counts").unwrap().field_u64("catalogued"),
                Some(2)
            );
            if flags.contains(&"--dry-run") {
                assert_eq!(std::fs::read(&catalog_path).unwrap(), before);
            }
        }

        std::fs::rename(away, album).unwrap();
        let recovered = sandbox.run(&data, &["--json"]);
        assert_eq!(
            recovered.get("roots"),
            Some(&Json::Arr(vec![parent.into()]))
        );
        assert_eq!(
            recovered.get("counts").unwrap().field_u64("catalogued"),
            Some(2)
        );
        assert_eq!(std::fs::read(&song).unwrap(), source_bytes);
    }
}

#[cfg(unix)]
#[test]
fn adding_a_parent_keeps_watched_children_that_now_require_following_a_link() {
    for link_ancestor in [false, true] {
        let sandbox = Sandbox::new();
        let song = sandbox.fixture("music/archive/album/song.flac");
        let visible = sandbox.fixture("music/new.flac");
        let album = song.parent().unwrap();
        let parent = visible.parent().unwrap().to_str().unwrap();
        let selected = album.to_str().unwrap();
        let data = sandbox.0.join("data");
        sandbox.run(&data, &[selected, "--json"]);

        let replaced = if link_ancestor {
            album.parent().unwrap()
        } else {
            album
        };
        let away = sandbox.0.join("elsewhere");
        std::fs::rename(replaced, &away).unwrap();
        std::os::unix::fs::symlink(&away, replaced).unwrap();

        let result = sandbox.run(&data, &[parent, "--json"]);
        assert_eq!(
            result.get("roots"),
            Some(&Json::Arr(vec![parent.into(), selected.into()]))
        );
        assert_eq!(result.get("removed").unwrap().as_arr().unwrap().len(), 0);
        assert_eq!(
            result.get("counts").unwrap().field_u64("catalogued"),
            Some(2)
        );
        assert_eq!(
            sandbox
                .run(&data, &["--json"])
                .get("counts")
                .unwrap()
                .field_u64("catalogued"),
            Some(2)
        );
    }
}

#[test]
fn rejected_automatic_rescans_leave_watched_policy_unchanged_and_retryable() {
    let sandbox = Sandbox::new();
    let song = sandbox.fixture("music/album/song.flac");
    let album = song.parent().unwrap().to_str().unwrap();
    let music = song.parent().unwrap().parent().unwrap().to_str().unwrap();
    let data = sandbox.0.join("data");
    let catalog_path = aede_core::store::catalog_path(&data);
    let user_path = aede_core::user::user_path(&data);
    let roots = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("--data")
            .arg(&data)
            .arg("roots")
            .args(args)
            .output()
            .unwrap()
    };

    for (flags, removes_root) in [(["--exclude", album], false), (["--remove", music], true)] {
        sandbox.run(&data, &[music, "--json"]);
        let before = std::fs::read(&catalog_path).unwrap();
        let source = std::fs::read(&song).unwrap();
        let malformed = b"{ unreadable";
        std::fs::write(&user_path, malformed).unwrap();
        let error = roots(&flags);
        assert!(!error.status.success());
        assert!(String::from_utf8_lossy(&error.stderr).contains("user.json"));
        assert_eq!(std::fs::read(&catalog_path).unwrap(), before);
        assert_eq!(std::fs::read(&user_path).unwrap(), malformed);

        std::fs::remove_file(&user_path).unwrap();
        let retry = roots(&flags);
        assert!(retry.status.success(), "{retry:?}");
        let catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
        assert!(catalog.files.is_empty());
        if removes_root {
            assert!(catalog.roots.is_empty());
        } else {
            assert_eq!(catalog.roots, [music]);
            assert_eq!(catalog.excluded, [album]);
            // Return to the original policy for the root-removal case.
            assert!(roots(&["--exclude", album, "--remove"]).status.success());
        }
        assert_eq!(std::fs::read(&song).unwrap(), source);
    }
}

#[cfg(unix)]
#[test]
fn removing_an_exact_saved_folder_keeps_its_separately_saved_link_target() {
    let sandbox = Sandbox::new();
    let target = sandbox.0.join("target");
    let old = sandbox.0.join("old");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &old).unwrap();
    let target_key = target.to_str().unwrap();
    let old_key = old.to_str().unwrap();

    for (name, exclusion) in [("watched", false), ("excluded", true)] {
        let data = sandbox.0.join(name);
        let path = aede_core::store::catalog_path(&data);
        let mut catalog = aede_core::model::Catalog::default();
        let entries = if exclusion {
            &mut catalog.excluded
        } else {
            &mut catalog.roots
        };
        entries.extend([old_key.to_owned(), target_key.to_owned()]);
        aede_core::store::save(&catalog, &path).unwrap();

        let remove = || {
            let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
            command
                .arg("--data")
                .arg(&data)
                .args(["roots", "--no-scan", "--remove"]);
            if exclusion {
                command.arg("--exclude");
            }
            let output = command.arg(&old).output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let catalog = aede_core::store::load(&path).unwrap().unwrap();
            if exclusion {
                catalog.excluded
            } else {
                catalog.roots
            }
        };
        assert_eq!(remove(), [target_key]);
        assert!(
            remove().is_empty(),
            "an unsaved alias still resolves to its target"
        );
    }
}

#[test]
fn human_preview_distinguishes_reports_read_from_analyses_already_held() {
    let sandbox = Sandbox::new();
    let song = sandbox.fixture("music/song.flac");
    let music = song.parent().unwrap();
    let data = sandbox.0.join("data");
    let report = |files: Vec<Json>| {
        let mut contents = Json::obj();
        contents.set("root", music.to_str().unwrap().into());
        contents.set("files", Json::Arr(files));
        let mut report = Json::obj();
        report.set("format", aede_core::analysis::FLACCOMPAGNON_FORMAT.into());
        report.set("version", 1u32.into());
        report.set("report", contents);
        report.to_string_compact()
    };
    let metadata = std::fs::metadata(&song).unwrap();
    let mut file = Json::obj();
    file.set("path", song.to_str().unwrap().into());
    file.set("size_bytes", metadata.len().into());
    file.set(
        "modified_unix",
        aede_core::clock::mtime_seconds(&metadata).into(),
    );
    let sidecar = music.join("report.json");
    std::fs::write(&sidecar, report(vec![file])).unwrap();
    sandbox.run(&data, &[music.to_str().unwrap(), "--json"]);
    std::fs::write(&sidecar, report(Vec::new())).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_aede"))
        .arg("--data")
        .arg(&data)
        .args(["scan", "--dry-run", "--no-color"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    for label in ["Reports read", "Analyses in catalogue"] {
        assert!(
            text.lines().any(|line| line.trim().starts_with(label)
                && line.split_whitespace().last() == Some("1")),
            "{label}: {text}"
        );
    }
    assert!(!text.contains("Analyses imported"), "{text}");
}

#[test]
fn a_catalogue_from_a_newer_version_is_preserved_in_preview_and_on_scan() {
    let sandbox = Sandbox::new();
    let song = sandbox.fixture("music/song.flac");
    let root = song.parent().unwrap().to_str().unwrap();
    let source_before = std::fs::read(&song).unwrap();
    let data = sandbox.0.join("data");
    sandbox.run(&data, &[root, "--json"]);
    let catalog = aede_core::store::catalog_path(&data);
    let mut future = json::parse(&std::fs::read_to_string(&catalog).unwrap()).unwrap();
    let version = aede_core::store::FORMAT_VERSION + 1;
    future.set("format_version", version.into());
    future.set("future_field", "preserve this evidence".into());
    let unchanged = future.to_string_pretty();
    std::fs::write(&catalog, &unchanged).unwrap();
    let snapshot = || {
        [
            "catalog.json",
            "conclusions.json",
            "sources.json",
            "user.json",
        ]
        .map(|name| std::fs::read(data.join(name)).ok())
    };
    let before = snapshot();

    for flags in [
        &["--dry-run", "--json"][..],
        &["--full"][..],
        &["--replace"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("--data")
            .arg(&data)
            .args(["scan", root])
            .args(flags)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{flags:?}: {output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains(&format!("version {version}")) && error.contains("newer"),
            "{error}"
        );
        assert_eq!(snapshot(), before, "{flags:?}");
    }
    assert_eq!(std::fs::read(song).unwrap(), source_before);
}

#[test]
#[cfg(unix)]
fn scan_previews_display_literal_changes_and_failures_without_rewriting_stores() {
    use std::io::Write;
    let sandbox = Sandbox::new();
    let music = sandbox.0.join("music");
    let changed = sandbox.fixture("music/c\u{1b}[31mr.flac");
    let removed = sandbox.fixture("music/r\u{1b}[31mr.flac");
    let data = sandbox.0.join("data");
    sandbox.run(&data, &[music.to_str().unwrap(), "--json"]);
    std::fs::OpenOptions::new()
        .append(true)
        .open(&changed)
        .unwrap()
        .write_all(b"\0")
        .unwrap();
    std::fs::remove_file(&removed).unwrap();
    let added = sandbox.fixture("music/a\u{1b}[31mr.flac");
    let broken = music.join("b\u{1b}[31mr.flac");
    std::fs::write(&broken, b"not an audio file").unwrap();
    let originals: Vec<_> = [&changed, &added, &broken]
        .into_iter()
        .map(|path| (path, std::fs::read(path).unwrap()))
        .collect();
    let snapshot = || {
        [
            "catalog.json",
            "catalog.sqlite3",
            "conclusions.json",
            "user.json",
            "sources.json",
        ]
        .map(|name| std::fs::read(data.join(name)).ok())
    };
    let before = snapshot();
    let mut failures = Vec::new();
    for color in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command.args(["scan", "--dry-run"]).env("AEDE_HOME", &data);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("AEDE_DELEGATED_") {
                command.env_remove(key);
            }
        }
        if color {
            command
                .env_remove("NO_COLOR")
                .env("AEDE_DELEGATED_CHILD", "1")
                .env("AEDE_DELEGATED_STDOUT_TTY", "1");
        } else {
            command.env("NO_COLOR", "1");
        }
        let result = command.output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        for path in [&added, &changed, &removed, &broken] {
            let wanted = path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\u{1b}', "\\u{1b}");
            if !output.contains(&wanted) {
                failures.push(format!(
                    "color={color}: scan preview lost {wanted:?}: {output:?}"
                ));
            }
        }
        assert_eq!(output.contains('\u{1b}'), color);
        assert_eq!(snapshot(), before);
    }
    let report = sandbox.run(&data, &["--dry-run", "--json"]);
    for (field, path) in [
        ("added", &added),
        ("changed", &changed),
        ("removed", &removed),
    ] {
        assert_eq!(
            report.get(field),
            Some(&Json::Arr(vec![path.to_str().unwrap().into()]))
        );
    }
    assert_eq!(
        report.get("unreadable").unwrap().as_arr().unwrap()[0]
            .field_str("path")
            .as_deref(),
        broken.to_str()
    );
    assert_eq!(snapshot(), before);
    for (path, bytes) in originals {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "literal scan reports: {failures:#?}");
}

#[test]
fn scan_preview_reports_added_and_removed_lyrics_while_reusing_audio_metadata() {
    let sandbox = Sandbox::new();
    let audio = sandbox.fixture("music/song.flac");
    let root = audio.parent().unwrap().to_str().unwrap();
    let data = sandbox.0.join("data");
    sandbox.run(&data, &[root, "--json"]);
    let catalogue = aede_core::store::catalog_path(&data);
    let sidecar = audio.with_extension("LRC");
    let original_audio = std::fs::read(&audio).unwrap();
    let expected = Json::Arr(vec![audio.to_str().unwrap().into()]);

    for add in [true, false] {
        if add {
            std::fs::write(&sidecar, "[00:01.00]Words").unwrap();
        } else {
            std::fs::remove_file(&sidecar).unwrap();
        }
        let before = std::fs::read(&catalogue).unwrap();
        let preview = sandbox.run(&data, &["--dry-run", "--json"]);
        assert_eq!(preview.get("changed"), Some(&expected));
        assert_eq!(preview.get("counts").unwrap().field_u64("reused"), Some(1));
        assert_eq!(std::fs::read(&catalogue).unwrap(), before);

        let published = sandbox.run(&data, &["--json"]);
        assert_eq!(published.get("changed"), Some(&expected));
        let saved = aede_core::store::load(&catalogue).unwrap().unwrap();
        assert_eq!(
            saved.files[0].lyrics_path.as_deref().map(Path::new),
            add.then_some(sidecar.as_path())
        );
    }
    assert_eq!(std::fs::read(&audio).unwrap(), original_audio);
}

#[test]
fn dry_run_reports_changes_without_changing_any_store_or_watched_root() {
    let sandbox = Sandbox::new();
    let changed = sandbox.fixture("music/changed.flac");
    let removed = sandbox.fixture("music/gone.flac");
    let added = sandbox.fixture("another/new.flac");
    let data = sandbox.0.join("data");
    let second = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let set_modified = |fraction| {
        std::fs::File::options()
            .write(true)
            .open(&changed)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(second + std::time::Duration::from_nanos(fraction)),
            )
            .unwrap();
    };
    set_modified(100_000_000);
    let original = sandbox.run(
        &data,
        &[sandbox.0.join("music").to_str().unwrap(), "--json"],
    );
    assert_eq!(original.get("dry_run"), Some(&Json::Bool(false)));
    let user_path = aede_core::user::user_path(&data);
    aede_core::user::save(&Default::default(), &user_path).unwrap();
    aede_core::conclusions::save(
        &Default::default(),
        &aede_core::conclusions::conclusions_path(&data),
    )
    .unwrap();
    let sources = data.join("sources.json");
    std::fs::write(&sources, b"preserve independent source data").unwrap();
    let files = [
        aede_core::store::catalog_path(&data),
        aede_core::conclusions::conclusions_path(&data),
        user_path,
        sources,
    ];
    let before: Vec<_> = files
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    set_modified(800_000_000);
    std::fs::remove_file(&removed).unwrap();
    let preview = sandbox.run(
        &data,
        &[
            sandbox.0.join("another").to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
    );
    assert_eq!(preview.get("dry_run"), Some(&Json::Bool(true)));
    for (name, expected) in [("added", added), ("changed", changed), ("removed", removed)] {
        assert_eq!(
            preview.get(name),
            Some(&Json::Arr(vec![expected.to_string_lossy().as_ref().into()])),
            "{name}"
        );
    }
    for (path, bytes) in files.iter().zip(before) {
        assert_eq!(
            std::fs::read(path).unwrap(),
            bytes,
            "{} was mutated by a preview",
            path.display()
        );
    }
    let stored = aede_core::store::load(&files[0]).unwrap().unwrap();
    assert_eq!(
        stored.roots.len(),
        1,
        "preview must not watch the proposed new root"
    );
}

#[test]
fn first_scan_preview_does_not_create_the_data_directory() {
    let sandbox = Sandbox::new();
    sandbox.fixture("music/01.flac");
    let data = sandbox.0.join("not-created");
    let preview = sandbox.run(
        &data,
        &[
            sandbox.0.join("music").to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
    );
    assert_eq!(preview.get("counts").unwrap().field_u64("added"), Some(1));
    assert!(!data.exists());
}

#[test]
fn an_unavailable_watched_root_does_not_block_other_folders_or_drop_its_tracks() {
    let sandbox = Sandbox::new();
    let absent = sandbox.fixture("offline/01.flac");
    let accessible = sandbox.fixture("online/01.flac");
    let data = sandbox.0.join("data");
    sandbox.run(
        &data,
        &[
            sandbox.0.join("offline").to_str().unwrap(),
            sandbox.0.join("online").to_str().unwrap(),
            "--json",
        ],
    );
    std::fs::remove_dir_all(absent.parent().unwrap()).unwrap();
    let added = sandbox.fixture("online/02.flac");
    let preview = sandbox.run(&data, &["--dry-run", "--json"]);
    assert_eq!(
        preview.get("counts").unwrap().field_u64("preserved"),
        Some(1)
    );
    assert_eq!(
        preview.get("counts").unwrap().field_u64("catalogued"),
        Some(3)
    );
    assert_eq!(
        preview.get("added"),
        Some(&Json::Arr(vec![added.to_string_lossy().as_ref().into()]))
    );
    assert!(preview.get("removed").unwrap().as_arr().unwrap().is_empty());
    let published = sandbox.run(&data, &["--json"]);
    assert_eq!(
        published.get("counts").unwrap().field_u64("preserved"),
        Some(1)
    );
    let catalog = aede_core::store::load(&aede_core::store::catalog_path(&data))
        .unwrap()
        .unwrap();
    for path in [absent, accessible, added] {
        assert!(
            catalog
                .files
                .iter()
                .any(|file| Path::new(&file.path) == path)
        );
    }
}

#[test]
fn scan_captures_legacy_note_identity_before_publishing_a_moved_track() {
    let sandbox = Sandbox::new();
    let original = sandbox.fixture("music/Old/01.flac");
    let data = sandbox.0.join("data");
    sandbox.run(
        &data,
        &[sandbox.0.join("music").to_str().unwrap(), "--json"],
    );
    let before = aede_core::store::load(&aede_core::store::catalog_path(&data))
        .unwrap()
        .unwrap();
    let old_reference =
        aede_core::user::EntityRef::of(&before, aede_core::model::EntityKind::Track, 0).unwrap();
    let mut personal = aede_core::user::UserData::default();
    personal
        .entry(aede_core::user::LOCAL_USER, &old_reference, 1)
        .note = Some("keep this note".into());
    assert!(
        personal.track_identities.is_empty(),
        "this represents legacy data without identity evidence"
    );
    aede_core::user::save(&personal, &aede_core::user::user_path(&data)).unwrap();
    let moved = sandbox.0.join("music/New/01.flac");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&original, &moved).unwrap();
    sandbox.run(&data, &["--json"]);
    let after = aede_core::store::load(&aede_core::store::catalog_path(&data))
        .unwrap()
        .unwrap();
    let personal = aede_core::user::load(&aede_core::user::user_path(&data))
        .unwrap()
        .unwrap();
    let target =
        aede_core::user::EntityRef::of(&after, aede_core::model::EntityKind::Track, 0).unwrap();
    assert_eq!(
        personal
            .find(aede_core::user::LOCAL_USER, &target)
            .unwrap()
            .note
            .as_deref(),
        Some("keep this note")
    );
    assert_eq!(Path::new(&target.key), moved);
}

#[test]
fn scan_keeps_a_note_waiting_when_a_same_named_file_has_different_bytes() {
    let sandbox = Sandbox::new();
    let original = sandbox.fixture("music/Old/01.flac");
    let data = sandbox.0.join("data");
    sandbox.run(
        &data,
        &[sandbox.0.join("music").to_str().unwrap(), "--json"],
    );
    let before = aede_core::store::load(&aede_core::store::catalog_path(&data))
        .unwrap()
        .unwrap();
    let old_reference =
        aede_core::user::EntityRef::of(&before, aede_core::model::EntityKind::Track, 0).unwrap();
    let mut personal = aede_core::user::UserData::default();
    personal
        .entry(aede_core::user::LOCAL_USER, &old_reference, 1)
        .note = Some("original bytes".into());
    aede_core::user::save(&personal, &aede_core::user::user_path(&data)).unwrap();
    let replacement = sandbox.fixture("music/Other/01.flac");
    let mut bytes = std::fs::read(&replacement).unwrap();
    bytes.push(0);
    std::fs::write(&replacement, bytes).unwrap();
    std::fs::remove_file(&original).unwrap();
    sandbox.run(&data, &["--json"]);
    let after = aede_core::store::load(&aede_core::store::catalog_path(&data))
        .unwrap()
        .unwrap();
    let personal = aede_core::user::load(&aede_core::user::user_path(&data))
        .unwrap()
        .unwrap();
    assert_eq!(personal.annotations[0].target, old_reference);
    assert!(old_reference.resolve(&after).is_none());
}
