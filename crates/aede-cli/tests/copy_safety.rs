//! Copy safety regressions run against the public command and real fixtures.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    directory: PathBuf,
    music: PathBuf,
    output: PathBuf,
    data: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "aede_copy_safety_{name}_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        let music = directory.join("music");
        let output = directory.join("output");
        let data = directory.join("data");
        for path in [&music, &output, &data] {
            std::fs::create_dir(path).unwrap();
        }
        Self {
            directory,
            music,
            output,
            data,
        }
    }

    fn audio(&self, relative: &str) -> PathBuf {
        let path = self.music.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac");
        std::fs::copy(source, &path).unwrap();
        path
    }

    fn run(&self, words: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(words)
            .env("AEDE_HOME", &self.data)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    }

    fn scan(&self) {
        let result = self.run(&["scan", self.music.to_str().unwrap()]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    fn copy(&self, options: &[&str]) -> std::process::Output {
        let mut words = vec!["copy", self.output.to_str().unwrap()];
        words.extend_from_slice(options);
        self.run(&words)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn copy_all_omits_aede_state_when_the_data_directory_is_an_album_folder() {
    use aede_core::{store, user};

    let mut fixture = Fixture::new("source_protected_store");
    let source = fixture.audio("Album/01.flac");
    fixture.data = fixture.music.join("Album");
    let booklet = fixture.data.join("booklet.txt");
    std::fs::write(&booklet, b"album companion").unwrap();
    fixture.scan();
    let personal = user::user_path(&fixture.data);
    user::save(&user::UserData::default(), &personal).unwrap();
    let graph = store::catalog_path(&fixture.data);
    let backup = fixture.data.join("catalog-v1-0.sqlite3.bak");
    std::fs::write(&backup, b"migration snapshot").unwrap();
    let photo_dir = fixture.data.join(aede_core::physical::assets::DIRECTORY);
    std::fs::create_dir(&photo_dir).unwrap();
    let photo = photo_dir.join("private.png");
    std::fs::write(&photo, b"private collection image").unwrap();

    let private_files =
        [personal, graph, backup, photo].map(|path| (std::fs::read(&path).unwrap(), path));
    let result = fixture.copy(&["--replace", "--extras", "all", "--safe-names"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        std::fs::read(fixture.output.join("Album/01.flac")).unwrap(),
        std::fs::read(source).unwrap()
    );
    assert_eq!(
        std::fs::read(fixture.output.join("Album/booklet.txt")).unwrap(),
        b"album companion"
    );
    for (bytes, path) in private_files {
        let relative = path.strip_prefix(&fixture.music).unwrap();
        assert!(!fixture.output.join(relative).exists(), "{relative:?}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn copy_preflights_private_store_collisions_before_publishing_any_files() {
    use aede_core::{store, user};

    let fixture = Fixture::new("copy_protected_store");
    let source = fixture.audio("01.flac");
    let companion = fixture.music.join(user::USER_FILE);
    std::fs::write(&companion, b"ordinary companion document").unwrap();
    fixture.scan();
    let data = user::user_path(&fixture.data);
    user::save(&user::UserData::default(), &data).unwrap();
    let owner_store = std::fs::read(&data).unwrap();
    let graph = store::catalog_path(&fixture.data);
    let graph_before = std::fs::read(&graph).unwrap();
    let audio_before = std::fs::read(&source).unwrap();
    let external = fixture.copy(&["--replace", "--extras", "all", "--raw-names"]);
    assert!(external.status.success(), "{external:?}");
    assert_eq!(
        std::fs::read(fixture.output.join(user::USER_FILE)).unwrap(),
        b"ordinary companion document"
    );
    let mut failures = Vec::new();
    for preview in [true, false] {
        let mut words = vec![
            "copy",
            fixture.data.to_str().unwrap(),
            "--replace",
            "--extras",
            "all",
            "--raw-names",
        ];
        if preview {
            words.push("--dry-run");
        }
        let output = fixture.run(&words);
        if output.status.success()
            || !String::from_utf8_lossy(&output.stderr).contains("active Aède store")
            || std::fs::read(&data).unwrap() != owner_store
            || fixture.data.join("01.flac").exists()
        {
            failures.push(format!("preview={preview}: {output:?}"));
        }
    }
    assert_eq!(std::fs::read(source).unwrap(), audio_before);
    assert_eq!(std::fs::read(graph).unwrap(), graph_before);
    assert!(failures.is_empty(), "{failures:#?}");
    let separate_file = fixture.run(&[
        "copy",
        fixture.data.to_str().unwrap(),
        "--replace",
        "--extras",
        "none",
        "--raw-names",
    ]);
    assert!(separate_file.status.success(), "{separate_file:?}");
    assert_eq!(
        std::fs::read(fixture.data.join("01.flac")).unwrap(),
        audio_before
    );
    assert_eq!(std::fs::read(data).unwrap(), owner_store);
}

#[cfg(unix)]
#[test]
fn copy_rename_previews_and_playlist_refusals_display_literal_paths_without_writing() {
    let fixture = Fixture::new("literal_previews");
    let folder = "Album\u{1b}[31mred\u{1b}[0m";
    let relative = format!("{folder}/01?\u{1b}[32mgreen\u{1b}[0m.flac");
    let source = fixture.audio(&relative);
    fixture.scan();
    let original = std::fs::read(&source).unwrap();
    let snapshot = || {
        [
            "catalog.json",
            "catalog.sqlite3",
            "conclusions.json",
            "user.json",
            "sources.json",
        ]
        .map(|name| std::fs::read(fixture.data.join(name)).ok())
    };
    let before = snapshot();
    let shown = relative.replace('\u{1b}', "\\u{1b}");
    let mut failures = Vec::new();
    for color in [false, true] {
        for words in [
            vec!["playlist", "--dry-run"],
            vec![
                "copy",
                fixture.output.to_str().unwrap(),
                "--dry-run",
                "--safe-names",
                "--extras",
                "none",
            ],
        ] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
            command
                .args(&words)
                .env("AEDE_HOME", &fixture.data)
                .env("AEDE_DELEGATED_DATA_DIR", &fixture.data);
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
            let output = if words[0] == "playlist" {
                assert!(!result.status.success(), "{words:?}: {result:?}");
                assert!(result.stdout.is_empty(), "{result:?}");
                let error = String::from_utf8(result.stderr).unwrap();
                assert!(error.contains("unsupported control character"), "{error}");
                assert!(!error.contains(&relative));
                assert_eq!(error.contains('\u{1b}'), color);
                error
            } else {
                assert!(result.status.success(), "{words:?}: {result:?}");
                assert!(result.stderr.is_empty(), "{result:?}");
                let output = String::from_utf8(result.stdout).unwrap();
                assert_eq!(output.contains('\u{1b}'), color);
                output
            };
            if !output.contains(&shown) {
                failures.push(format!(
                    "color={color}, {words:?}: preview lost literal path {shown:?}: {output:?}"
                ));
            }
            assert_eq!(snapshot(), before);
            assert_eq!(std::fs::read(&source).unwrap(), original);
            assert!(std::fs::read_dir(&fixture.output).unwrap().next().is_none());
            assert!(
                !source
                    .parent()
                    .unwrap()
                    .join(format!("{folder}.m3u"))
                    .exists()
            );
        }
    }
    assert!(failures.is_empty(), "literal M0 previews: {failures:#?}");
}

#[cfg(unix)]
#[test]
fn m0_audit_safe_copy_adapts_superscript_device_names_and_playlist_entries() {
    let fixture = Fixture::new("superscript_devices");
    let mut original = Vec::new();
    for name in ["COM¹", "LPT³"] {
        let source = fixture.audio(&format!("Album/{name}.flac"));
        original.push((name, source.clone(), std::fs::read(&source).unwrap()));
    }
    fixture.scan();
    let stores = [
        "catalog.json",
        "catalog.sqlite3",
        "conclusions.json",
        "user.json",
        "sources.json",
    ];
    let snapshot = || stores.map(|name| std::fs::read(fixture.data.join(name)).ok());
    let before = snapshot();
    let result = fixture.copy(&[
        "--safe-names",
        "--extras",
        "none",
        "--playlists",
        "--verify",
    ]);
    assert!(result.status.success(), "{result:?}");
    let playlist = std::fs::read_to_string(fixture.output.join("aede-selection.m3u8")).unwrap();
    let mut failures = Vec::new();
    for (name, source, bytes) in original {
        let relative = format!("Album/{name}_.flac");
        let target = fixture.output.join(&relative);
        if !std::fs::read(&target).is_ok_and(|written| written == bytes) {
            failures.push(format!("safe copy did not publish {relative:?}"));
        }
        if !playlist.lines().any(|line| line == relative) {
            failures.push(format!(
                "selection playlist did not retain adapted {relative:?}: {playlist:?}"
            ));
        }
        if fixture.output.join(format!("Album/{name}.flac")).exists() {
            failures.push(format!("safe copy retained reserved Windows name {name:?}"));
        }
        assert_eq!(std::fs::read(source).unwrap(), bytes);
    }
    assert_eq!(snapshot(), before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(unix)]
#[test]
fn m0_audit_copy_failures_keep_literal_source_paths_and_reasons() {
    let fixture = Fixture::new("literal_failures");
    let name = "a\u{1b}[31mb.flac";
    let shown = "a\\u{1b}[31mb.flac";
    let source = fixture.audio(&format!("Album/{name}"));
    fixture.scan();
    let source_bytes = std::fs::read(&source).unwrap();
    let target = fixture.output.join("Album").join(name);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"retained different-size output").unwrap();
    let names = [
        "catalog.json",
        "catalog.sqlite3",
        "conclusions.json",
        "user.json",
        "sources.json",
    ];
    let snapshot = || names.map(|name| std::fs::read(fixture.data.join(name)).ok());
    let before = snapshot();
    let mut failures = Vec::new();
    for color in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command
            .args([
                "copy",
                fixture.output.to_str().unwrap(),
                "--extras",
                "none",
                "--raw-names",
            ])
            .env("AEDE_HOME", &fixture.data)
            .env("AEDE_DELEGATED_DATA_DIR", &fixture.data);
        if color {
            command
                .env_remove("NO_COLOR")
                .env("AEDE_DELEGATED_CHILD", "1")
                .env("AEDE_DELEGATED_STDOUT_TTY", "1");
        } else {
            command
                .env("NO_COLOR", "1")
                .env_remove("AEDE_DELEGATED_CHILD")
                .env_remove("AEDE_DELEGATED_STDOUT_TTY");
        }
        let result = command.output().unwrap();
        assert!(
            !result.status.success(),
            "a mismatching destination must be retained"
        );
        let output = String::from_utf8(result.stdout).unwrap();
        let (_, report) = output
            .rsplit_once("Failed")
            .expect("the final copy failure table must be reached");
        assert!(report.contains("existing size differs"), "{output:?}");
        if report.matches(shown).count() != 2 {
            failures.push(format!(
                "color={color}: source and reason must both retain {shown:?}: {report:?}"
            ));
        }
        if !color {
            assert!(
                !output.contains('\u{1b}'),
                "NO_COLOR must not expose terminal instructions"
            );
        } else {
            assert!(
                output.contains("\u{1b}[1m"),
                "application headings must keep their own styles"
            );
        }
        assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"retained different-size output"
        );
        assert_eq!(snapshot(), before);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn dry_run_refuses_invalid_worker_counts_without_writing() {
    let fixture = Fixture::new("invalid_threads");
    fixture.audio("Album/01.flac");
    fixture.scan();
    let result = fixture.copy(&["--dry-run", "--threads", "invalid", "--extras", "none"]);
    assert!(
        !result.status.success(),
        "invalid option must be refused in preview too"
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("threads"));
    assert_eq!(std::fs::read_dir(&fixture.output).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn unreadable_requested_companions_are_reported_before_audio_is_written() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new("unreadable_extras");
    let source = fixture.audio("Album/01.flac");
    fixture.scan();
    let extras = source.parent().unwrap().join("spectrograms");
    std::fs::create_dir(&extras).unwrap();
    std::fs::write(extras.join("01.png"), b"requested companion").unwrap();
    let permissions = std::fs::metadata(&extras).unwrap().permissions();
    std::fs::set_permissions(&extras, std::fs::Permissions::from_mode(0o000)).unwrap();
    let inaccessible = std::fs::read_dir(&extras).is_err();
    let result = fixture.copy(&["--extras", "all", "--safe-names"]);
    std::fs::set_permissions(&extras, permissions).unwrap();
    if inaccessible {
        assert!(
            !result.status.success(),
            "an unreadable requested folder must be reported"
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("spectrograms"));
        assert_eq!(std::fs::read_dir(&fixture.output).unwrap().count(), 0);
    } else {
        // Privileged Unix test users can read folders despite mode 000.
        assert!(result.status.success());
        assert!(fixture.output.join("Album/spectrograms/01.png").is_file());
    }
}

#[cfg(unix)]
#[test]
fn stale_catalog_special_sources_are_refused_even_in_preview() {
    let fixture = Fixture::new("special_source");
    let source = fixture.audio("Album/01.flac");
    fixture.scan();
    std::fs::remove_file(&source).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let result = fixture.copy(&["--dry-run", "--extras", "none", "--safe-names"]);
    assert!(
        !result.status.success(),
        "a FIFO must not be scheduled as an audio file"
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("ordinary file"));
    assert_eq!(std::fs::read_dir(&fixture.output).unwrap().count(), 0);
}

#[test]
fn dry_run_preserves_preexisting_files_without_probing_or_creating_folders() {
    let fixture = Fixture::new("dry_run");
    fixture.audio("Album/01.flac");
    fixture.scan();
    let sentinel = fixture.output.join("aede-name-probe?.tmp");
    let sentinel = if std::fs::write(&sentinel, b"user content").is_ok() {
        sentinel
    } else {
        let sentinel = fixture.output.join("user-content.txt");
        std::fs::write(&sentinel, b"user content").unwrap();
        sentinel
    };
    let result = fixture.copy(&["--dry-run", "--extras", "none", "--playlists"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"user content");
    assert_eq!(std::fs::read_dir(&fixture.output).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn a_destination_subfolder_link_cannot_replace_library_audio() {
    let fixture = Fixture::new("parent_link");
    let source = fixture.audio("Album/01.flac");
    fixture.scan();
    let original = std::fs::read(&source).unwrap();
    std::os::unix::fs::symlink(fixture.music.join("Album"), fixture.output.join("Album")).unwrap();
    let result = fixture.copy(&["--replace", "--extras", "none"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("symbolic links"));
    assert_eq!(std::fs::read(source).unwrap(), original);
}

#[test]
fn resuming_a_plain_copy_uses_the_current_source_size() {
    let fixture = Fixture::new("changed_source_size");
    let source = fixture.audio("Album/01.flac");
    let original = std::fs::read(&source).unwrap();
    fixture.scan();
    let options = ["--extras", "none"];
    let first = fixture.copy(&options);
    assert!(first.status.success(), "{first:?}");
    let target = fixture.output.join("Album").join("01.flac");
    assert_eq!(std::fs::read(&target).unwrap(), original);

    let replacement = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/hires.flac"),
    )
    .unwrap();
    assert_ne!(replacement.len(), original.len());
    std::fs::write(&source, &replacement).unwrap();
    let stale = fixture.copy(&options);
    assert!(!stale.status.success(), "old copy accepted: {stale:?}");
    assert!(String::from_utf8_lossy(&stale.stdout).contains("aede scan"));
    assert_eq!(std::fs::read(&target).unwrap(), original);
    assert_eq!(std::fs::read(&source).unwrap(), replacement);

    fixture.scan();
    let refresh = fixture.copy(&["--extras", "none", "--replace", "--verify"]);
    assert!(refresh.status.success(), "{refresh:?}");
    assert_eq!(std::fs::read(&target).unwrap(), replacement);
    assert!(fixture.copy(&options).status.success());
}

#[test]
fn existing_byte_verification_preserves_mismatches_until_explicit_replacement() {
    let fixture = Fixture::new("existing");
    let source = fixture.audio("Album/01.flac");
    fixture.scan();
    let target = fixture.output.join("Album/01.flac");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"different-size existing output").unwrap();
    assert!(!fixture.copy(&["--extras", "none"]).status.success());
    assert_eq!(
        std::fs::read(&target).unwrap(),
        b"different-size existing output"
    );
    assert!(
        fixture
            .copy(&["--extras", "none", "--replace"])
            .status
            .success()
    );
    assert!(fixture.copy(&["--extras", "none"]).status.success());
    assert!(
        fixture
            .copy(&["--extras", "none", "--verify-existing"])
            .status
            .success()
    );
    let mut wrong = std::fs::read(&target).unwrap();
    wrong[0] ^= 1;
    std::fs::write(&target, &wrong).unwrap();
    let result = fixture.copy(&["--extras", "none", "--verify-existing"]);
    assert!(!result.status.success());
    assert_eq!(std::fs::read(&target).unwrap(), wrong);
    assert!(
        fixture
            .copy(&["--extras", "none", "--verify-existing", "--replace"])
            .status
            .success()
    );
    assert_eq!(
        std::fs::read(&target).unwrap(),
        std::fs::read(source).unwrap()
    );
    assert_eq!(
        std::fs::read_dir(target.parent().unwrap()).unwrap().count(),
        1,
        "all private temporary outputs were removed"
    );
}

#[test]
fn destination_playlists_name_the_adapted_converted_audio() {
    if aede_core::copy::transcode::find_ffmpeg().is_none() {
        assert!(
            std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none(),
            "destination conversion regression requires ffmpeg"
        );
        eprintln!("destination conversion test needs ffmpeg");
        return;
    }
    let fixture = Fixture::new("playlists");
    // '?' is not a valid source component on Windows, so exercise the safe
    // ASCII layout there while preserving the same conversion assertions.
    let relative = if cfg!(windows) {
        "Album/01.flac"
    } else {
        "Album?/01?.flac"
    };
    let source = fixture.audio(relative);
    let sidecar = source.parent().unwrap().join("album.m3u");
    let original = format!(
        "#EXTM3U\n#EXTINF:1,Track\n{}\nmissing.flac\n",
        source.file_name().unwrap().to_string_lossy()
    );
    std::fs::write(&sidecar, &original).unwrap();
    fixture.scan();
    let result = fixture.copy(&[
        "--extras",
        "all",
        "--safe-names",
        "--compress",
        "mp3",
        "--quality",
        "V0",
        "--playlists",
        "--verify",
    ]);
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let folder = if cfg!(windows) { "Album" } else { "Album_" };
    let name = if cfg!(windows) { "01.mp3" } else { "01_.mp3" };
    let target = fixture.output.join(folder).join(name);
    assert!(target.is_file());
    let selection = std::fs::read_to_string(fixture.output.join("aede-selection.m3u8")).unwrap();
    assert!(
        selection
            .lines()
            .any(|line| line == format!("{folder}/{name}"))
    );
    let copied_sidecar =
        std::fs::read_to_string(fixture.output.join(folder).join("album.m3u")).unwrap();
    assert!(copied_sidecar.lines().any(|line| line == name));
    assert!(!copied_sidecar.contains("missing.flac"));
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), original);
    let check = fixture.copy(&[
        "--extras",
        "none",
        "--safe-names",
        "--compress",
        "mp3",
        "--quality",
        "V0",
        "--verify-existing",
    ]);
    assert!(
        check.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let wrong = b"an unrelated existing converted output";
    std::fs::write(&target, wrong).unwrap();
    let mismatch = fixture.copy(&[
        "--extras",
        "none",
        "--safe-names",
        "--compress",
        "mp3",
        "--quality",
        "V0",
        "--verify-existing",
    ]);
    assert!(!mismatch.status.success());
    assert_eq!(std::fs::read(&target).unwrap(), wrong);
    std::fs::write(&target, b"").unwrap();
    let empty = fixture.copy(&["--extras", "none", "--safe-names", "--compress", "mp3"]);
    assert!(!empty.status.success());
    assert_eq!(std::fs::read(&target).unwrap(), b"");
    let replaced = fixture.copy(&[
        "--extras",
        "none",
        "--safe-names",
        "--compress",
        "mp3",
        "--replace",
    ]);
    assert!(replaced.status.success());
    assert!(std::fs::metadata(&target).unwrap().len() > 0);
}

#[test]
fn composed_and_decomposed_album_names_copy_both_files_without_merging() {
    let fixture = Fixture::new("unicode");
    fixture.audio("one/Café/01.flac");
    fixture.audio("two/Cafe\u{301}/01.flac");
    let first = fixture.music.join("one");
    let second = fixture.music.join("two");
    let result = fixture.run(&["scan", first.to_str().unwrap(), second.to_str().unwrap()]);
    assert!(result.status.success());
    let result = fixture.copy(&["--extras", "none", "--safe-names"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let folders: Vec<_> = std::fs::read_dir(&fixture.output)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(folders.len(), 2, "two albums must have distinct folders");
    assert!(
        folders
            .iter()
            .all(|folder| folder.join("01.flac").is_file())
    );
}

#[test]
fn converted_copy_resumes_without_ffmpeg_when_no_encoding_is_pending() {
    let fixture = Fixture::new("encoder_free_resume");
    let source = fixture.audio("Album/01.flac");
    fixture.scan();
    let target = fixture.output.join("Album/01.mp3");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    let existing = b"existing nonempty output accepted by the resume heuristic";
    std::fs::write(&target, existing).unwrap();
    let original = std::fs::read(&source).unwrap();
    let run = |options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args([
                "copy",
                fixture.output.to_str().unwrap(),
                "--compress",
                "mp3",
                "--extras",
                "all",
                "--safe-names",
            ])
            .args(options)
            .env("AEDE_HOME", &fixture.data)
            .env("NO_COLOR", "1")
            .env("PATH", &fixture.data)
            .output()
            .unwrap()
    };
    let resumed = run(&["--verify"]);
    assert!(
        resumed.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&resumed.stdout),
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert!(String::from_utf8_lossy(&resumed.stdout).contains("Already there"));
    for options in [["--replace"], ["--verify-existing"]] {
        let refused = run(&options);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("ffmpeg"));
        assert_eq!(std::fs::read(&target).unwrap(), existing);
    }

    std::fs::write(&target, b"").unwrap();
    let report = b"the copied report";
    std::fs::write(source.with_extension("log"), report).unwrap();
    let empty = run(&[]);
    assert!(!empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stdout).contains("existing encoded output is empty"));
    assert!(!String::from_utf8_lossy(&empty.stderr).contains("ffmpeg"));
    assert_eq!(std::fs::read(&target).unwrap(), b"");
    assert_eq!(
        std::fs::read(fixture.output.join("Album/01.log")).unwrap(),
        report
    );

    std::fs::remove_file(&target).unwrap();
    let missing = run(&[]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("ffmpeg"));
    assert!(!target.exists());
    assert_eq!(std::fs::read(&source).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn m0_audit_copy_refuses_current_aliases_of_retained_watched_roots() {
    use aede_core::{conclusions, store};
    use std::os::unix::fs::symlink;

    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let fixture = Fixture::new(if sqlite {
            "root_alias_sqlite"
        } else {
            "root_alias_json"
        });
        let source = fixture.audio("Album/01.flac");
        let source_before = std::fs::read(&source).unwrap();
        let original_root = fixture.music.canonicalize().unwrap();
        let offline_parent = fixture.directory.join("offline");
        let offline_root = offline_parent.join("Music");
        std::fs::create_dir_all(&offline_root).unwrap();
        let retained_offline = offline_root.canonicalize().unwrap();
        let scanned = fixture.run(&[
            "scan",
            fixture.music.to_str().unwrap(),
            offline_root.to_str().unwrap(),
        ]);
        assert!(
            scanned.status.success(),
            "{}",
            String::from_utf8_lossy(&scanned.stderr)
        );
        if sqlite {
            let migrated = fixture.run(&["migrate-sqlite"]);
            assert!(
                migrated.status.success(),
                "{}",
                String::from_utf8_lossy(&migrated.stderr)
            );
        }
        let active = store::catalog_path(&fixture.data);
        assert_eq!(store::sqlite::is_catalog(&active), sqlite);
        let catalog = store::load(&active).unwrap().unwrap();
        assert_eq!(catalog.tracks.len(), 1);
        assert!(
            catalog
                .roots
                .contains(&original_root.to_str().unwrap().to_string())
        );
        assert!(
            catalog
                .roots
                .contains(&retained_offline.to_str().unwrap().to_string())
        );
        let snapshots: Vec<_> = [
            store::CATALOG_FILE,
            store::sqlite::FILE,
            conclusions::CONCLUSIONS_FILE,
            "user.json",
            "sources.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(fixture.data.join(name)).ok()))
        .collect();

        // Finish the move before copying. The retained root still reaches every
        // original through an ordinary directory symlink; no writer races here.
        let actual = fixture.directory.join("actual");
        std::fs::rename(&fixture.music, &actual).unwrap();
        symlink(&actual, &fixture.music).unwrap();
        std::fs::remove_dir(&offline_root).unwrap();
        let inside = actual.join("Exports");
        std::fs::create_dir(&inside).unwrap();
        assert_eq!(
            fixture.music.canonicalize().unwrap(),
            actual.canonicalize().unwrap()
        );
        assert_eq!(std::fs::read(&source).unwrap(), source_before);
        assert!(std::fs::read_dir(&inside).unwrap().next().is_none());
        assert!(std::fs::read_dir(&offline_parent).unwrap().next().is_none());

        // A current physical descendant and an ancestor of an unavailable
        // retained root must both refuse before creating destination entries.
        for (case, destination) in [
            ("current alias", &inside),
            ("unavailable root", &offline_parent),
        ] {
            let result = fixture.run(&[
                "copy",
                destination.to_str().unwrap(),
                "--extras",
                "none",
                "--safe-names",
                "--threads",
                "1",
            ]);
            let stderr = String::from_utf8_lossy(&result.stderr);
            if result.status.success() || !stderr.contains("watched folder") {
                failures.push(format!("sqlite={sqlite} {case}: expected watched-root refusal, status={:?}, stdout={}, stderr={stderr}", result.status, String::from_utf8_lossy(&result.stdout)));
            }
            if std::fs::read_dir(destination).unwrap().next().is_some() {
                failures.push(format!(
                    "sqlite={sqlite} {case}: copy published inside a protected tree"
                ));
            }
        }

        // Resolving a moved watched root must not block a genuinely external
        // destination, nor reject it just because another root is unavailable.
        let external = fixture.copy(&[
            "--extras",
            "none",
            "--safe-names",
            "--verify",
            "--threads",
            "1",
        ]);
        assert!(
            external.status.success(),
            "{}",
            String::from_utf8_lossy(&external.stderr)
        );
        assert_eq!(
            std::fs::read(fixture.output.join("Album/01.flac")).unwrap(),
            source_before
        );
        assert_eq!(std::fs::read(&source).unwrap(), source_before);
        assert_eq!(
            std::fs::read(actual.join("Album/01.flac")).unwrap(),
            source_before
        );
        for (name, before) in snapshots {
            assert_eq!(
                std::fs::read(fixture.data.join(name)).ok(),
                before,
                "sqlite={sqlite}: copy changed {name}"
            );
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
