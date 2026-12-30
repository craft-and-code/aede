//! Public parsing, operation modes and terminal diagnostics retain strict input.

#[path = "annotation_command_support/mod.rs"]
#[allow(dead_code)]
mod support;

#[cfg(unix)]
#[path = "cli_validation_support/mod.rs"]
mod terminal_paths;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use aede_core::model::Catalog;
#[cfg(feature = "fetch")]
use aede_core::model::EntityKind;
#[cfg(feature = "fetch")]
use aede_core::user::EntityRef;
use aede_core::user::{self, LOCAL_USER, SameArtist};
use aede_core::{spectrum, store};
use support::PersonalLibrary;

fn run(data: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(arguments)
        .env("AEDE_HOME", data)
        .env("NO_COLOR", "1")
        .env_remove("AEDE_DELEGATED_CHILD")
        .env_remove("AEDE_DELEGATED_DATA_DIR")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn snapshots(data: &Path) -> [Option<Vec<u8>>; 6] {
    [
        "catalog.json",
        "conclusions.json",
        "sources.json",
        "user.json",
        "accounts.json",
        "parental.json",
    ]
    .map(|name| std::fs::read(data.join(name)).ok())
}

fn unsafe_controls(text: &str) -> bool {
    text.chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
}

#[test]
fn doctor_reports_an_invalid_severity_before_reading_the_catalogue() {
    let library = PersonalLibrary::new();
    let missing_data = library.dir.join("missing-doctor-data");
    let output = run(&missing_data, &["doctor", "--severity=critical"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("--severity takes error, warning or info"),
        "{error}"
    );
    assert!(output.stdout.is_empty());
    assert!(!missing_data.exists());
}

#[test]
fn fingerprint_missing_and_full_are_distinct_cli_modes() {
    let library = PersonalLibrary::new();
    let result = run(&library.dir, &["fingerprint", "--missing", "--full"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("mutually exclusive"));
}

#[cfg(feature = "fetch")]
#[test]
fn exact_artist_summary_selectors_reach_the_handler_in_both_value_syntaxes() {
    let library = PersonalLibrary::new();
    let mut catalog = library.catalog.clone();
    let mut other = catalog.artists[0].clone();
    other.id += 1;
    other.key = "artist ensemble".into();
    other.name = "Artist Ensemble".into();
    catalog.artists.push(other);
    store::save(&catalog, &store::catalog_path(&library.dir)).unwrap();
    let before = snapshots(&library.dir);
    let reference = EntityRef::of(&catalog, EntityKind::Artist, 1)
        .unwrap()
        .to_token();
    let inline = format!("--artist-ref={reference}");
    let mut failures = Vec::new();
    for arguments in [
        vec!["fetch", "--summaries", &inline, "--dry-run"],
        vec![
            "fetch",
            "--summaries",
            "--artist-ref",
            &reference,
            "--dry-run",
        ],
    ] {
        let result = run(&library.dir, &arguments);
        let output = String::from_utf8(result.stdout).unwrap();
        let error = String::from_utf8(result.stderr).unwrap();
        if !result.status.success() || !output.contains("nothing here matches artist ensemble") {
            failures.push(format!(
                "{arguments:?}: {:?}, {output:?}, {error:?}",
                result.status
            ));
        }
        assert_eq!(snapshots(&library.dir), before, "preview changed stores");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(feature = "fetch")]
#[test]
fn artist_summary_selector_refusals_name_missing_or_invalid_references() {
    let library = PersonalLibrary::new();
    let before = snapshots(&library.dir);
    for (arguments, message) in [
        (
            vec!["fetch", "--summaries", "--artist-ref", "--dry-run"],
            "expects a value",
        ),
        (
            vec![
                "fetch",
                "--summaries",
                "--artist-ref=artist:absent",
                "--dry-run",
            ],
            "absent or ambiguous",
        ),
        (
            vec![
                "fetch",
                "--summaries",
                "--artist-ref=release:wrong",
                "--dry-run",
            ],
            "requires an artist reference",
        ),
    ] {
        let result = run(&library.dir, &arguments);
        assert!(!result.status.success(), "accepted {arguments:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains(message), "{arguments:?}: {error}");
        assert_eq!(snapshots(&library.dir), before);
    }
}

#[test]
fn full_decode_refuses_worker_options_it_cannot_honor_without_touching_stores() {
    let library = PersonalLibrary::new();
    store::save(&Catalog::default(), &store::catalog_path(&library.dir)).unwrap();
    let before = snapshots(&library.dir);
    let mut accepted = Vec::new();
    for option in ["--threads=invalid", "--threads=-1", "--threads=1"] {
        for json in [false, true] {
            let mut arguments = vec!["check", "--decode-test", option];
            if json {
                arguments.push("--json");
            }
            let result = run(&library.dir, &arguments);
            let error = String::from_utf8(result.stderr).unwrap();
            if result.status.success() || !error.contains("threads") {
                accepted.push(format!("{arguments:?}: {:?}, {error:?}", result.status));
            }
            assert_eq!(snapshots(&library.dir), before);
        }
    }
    assert!(accepted.is_empty(), "{}", accepted.join("\n"));
}

#[test]
fn full_decode_uses_the_catalog_even_when_cached_conclusions_are_unreadable() {
    let library = PersonalLibrary::new();
    store::save(&Catalog::default(), &store::catalog_path(&library.dir)).unwrap();
    let album = library.dir.join("album");
    std::fs::create_dir(&album).unwrap();
    let audio = album.join("track.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let scanned = run(&library.dir, &["scan", album.to_str().unwrap()]);
    assert!(scanned.status.success(), "{scanned:?}");

    let conclusions = aede_core::conclusions::conclusions_path(&library.dir);
    std::fs::write(&conclusions, b"{").unwrap();
    let before = snapshots(&library.dir);
    let decode = run(
        &library.dir,
        &["check", "--decode-test", "--json", audio.to_str().unwrap()],
    );
    assert!(decode.status.success(), "{decode:?}");
    let document = aede_core::json::parse(std::str::from_utf8(&decode.stdout).unwrap()).unwrap();
    let files = document.get("files").unwrap().as_arr().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0]
            .get("status")
            .and_then(aede_core::json::Json::as_str),
        Some("ok")
    );

    let integrity = run(&library.dir, &["check"]);
    assert!(!integrity.status.success(), "{integrity:?}");
    assert_eq!(snapshots(&library.dir), before);
}

#[test]
fn spectrum_refuses_invalid_workers_for_empty_current_and_preview_selections() {
    let mut failures = Vec::new();
    for mode in ["empty", "current", "preview"] {
        let library = PersonalLibrary::new();
        let audio = library.dir.join("track.flac");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
            &audio,
        )
        .unwrap();
        let audio_before = std::fs::read(&audio).unwrap();
        let mut catalog = library.catalog.clone();
        catalog.files[0].path = audio.to_str().unwrap().into();
        if mode == "empty" {
            catalog = Catalog::default();
        }
        let picture = spectrum::picture_for(&audio);
        if mode == "current" {
            std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
            // A current image carries the renderer/source stamp; arbitrary
            // bytes are historical/corrupt output that must be regenerated.
            spectrum::render(
                "unused-decoder",
                &audio,
                &picture,
                spectrum::Size::Half,
                None,
            )
            .unwrap();
            assert!(!spectrum::out_of_date(&audio, &picture));
        }
        let picture_before = std::fs::read(&picture).ok();
        store::save(&catalog, &store::catalog_path(&library.dir)).unwrap();
        let before = snapshots(&library.dir);
        for option in ["--threads=invalid", "--threads=-1", "--threads=1.5"] {
            let mut arguments = vec!["spectrum", option];
            if mode == "preview" {
                arguments.push("--dry-run");
            }
            let result = run(&library.dir, &arguments);
            let error = String::from_utf8(result.stderr).unwrap();
            if result.status.success() || !error.contains("threads") {
                failures.push(format!(
                    "{mode} {arguments:?}: {:?}, {error:?}",
                    result.status
                ));
            }
            assert_eq!(snapshots(&library.dir), before);
            assert_eq!(std::fs::read(&audio).unwrap(), audio_before);
            assert_eq!(std::fs::read(&picture).ok(), picture_before);
        }
        if mode == "preview" {
            let result = run(&library.dir, &["spectrum", "--threads=1", "--dry-run"]);
            assert!(result.status.success(), "valid preview: {result:?}");
            assert_eq!(std::fs::read(&picture).ok(), picture_before);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn argument_diagnostics_show_terminal_instructions_literally() {
    let library = PersonalLibrary::new();
    let controls = "literal\u{1b}[2J\u{7}\r\u{85}";
    let option = format!("--{controls}");
    let before = snapshots(&library.dir);
    let mut failures = Vec::new();
    for arguments in [
        vec![controls],
        vec!["stats", &option],
        vec![controls, "--json"],
        vec!["stats", controls],
        vec!["album", "--role", controls],
        vec!["--data", controls],
    ] {
        let result = run(&library.dir, &arguments);
        assert_eq!(result.status.code(), Some(2), "{arguments:?}");
        assert!(result.stdout.is_empty(), "{arguments:?}: {result:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        if unsafe_controls(&error) || !error.contains("literal\\u{1b}[2J\\u{7}\\r\\u{85}") {
            failures.push(format!("{arguments:?}: {error:?}"));
        }
        assert_eq!(snapshots(&library.dir), before);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn reset_refuses_a_misleading_scope_even_with_confirmation() {
    let library = PersonalLibrary::new();
    let before = snapshots(&library.dir);
    assert!(before[0].is_some());
    for args in [
        vec!["reset", "Shelf", "--yes"],
        vec!["reset", "--yes", "--", "--folder"],
    ] {
        let output = run(&library.dir, &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("takes no argument"));
        assert_eq!(snapshots(&library.dir), before);
    }
}

#[cfg(unix)]
#[test]
fn reset_and_missing_data_diagnostics_escape_the_data_path_and_preserve_the_catalog() {
    let library = PersonalLibrary::new();
    let data = library
        .dir
        .join("literal\u{1b}[2J\u{7}\r\u{1b}[31mred\u{1b}[0m");
    std::fs::create_dir(&data).unwrap();
    store::save(&library.catalog, &store::catalog_path(&data)).unwrap();
    let before = snapshots(&data);
    let mut failures = Vec::new();
    for arguments in [vec!["reset"], vec!["--data"]] {
        let result = run(&data, &arguments);
        assert!(!result.status.success(), "{arguments:?}: {result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        let error = String::from_utf8(result.stderr).unwrap();
        let combined = format!("{output}{error}");
        if unsafe_controls(&combined)
            || !combined.contains("literal\\u{1b}[2J\\u{7}\\r\\u{1b}[31mred\\u{1b}[0m")
        {
            failures.push(format!("{arguments:?}: {combined:?}"));
        }
        assert_eq!(snapshots(&data), before);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn roots_refuses_stray_paths_before_listing_or_editing_exclusions() {
    let library = PersonalLibrary::new();
    let excluded = library.dir.join("Separate shelf");
    std::fs::create_dir(&excluded).unwrap();
    let folder = excluded.to_str().unwrap();
    let before = snapshots(&library.dir);
    for args in [
        vec!["roots", "Shelf"],
        vec!["roots", "--exclude", folder, "extra", "--no-scan"],
        vec!["roots", "--exclude=", "--no-scan"],
        vec!["roots", "--remove", "", "--no-scan"],
    ] {
        let result = run(&library.dir, &args);
        assert!(!result.status.success(), "{args:?}: {result:?}");
        assert_eq!(snapshots(&library.dir), before, "{args:?}");
    }

    let added = run(&library.dir, &["roots", "--exclude", folder, "--no-scan"]);
    assert!(added.status.success(), "{added:?}");
    let before_removal = snapshots(&library.dir);
    let removal = run(
        &library.dir,
        &[
            "roots",
            "--exclude",
            folder,
            "--remove",
            "extra",
            "--no-scan",
        ],
    );
    assert!(!removal.status.success(), "{removal:?}");
    assert_eq!(snapshots(&library.dir), before_removal);
}

#[test]
fn roots_requires_one_remove_path_and_only_defers_actual_changes() {
    let library = PersonalLibrary::new();
    let watched = library.dir.join("Separate shelf");
    std::fs::create_dir(&watched).unwrap();
    let watched = watched.canonicalize().unwrap();
    let prefix = watched.with_file_name("Separate");
    let mut catalog = library.catalog.clone();
    catalog.roots = vec![watched.to_str().unwrap().into()];
    let path = store::catalog_path(&library.dir);
    store::save_catalog_only(&catalog, &path).unwrap();
    let before = snapshots(&library.dir);

    let args = [
        "roots",
        "--remove",
        prefix.to_str().unwrap(),
        "shelf",
        "--no-scan",
    ];
    let ambiguous = run(&library.dir, &args);
    assert!(!ambiguous.status.success(), "{ambiguous:?}");
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("exactly one folder"));
    let listing = run(&library.dir, &["roots", "--no-scan"]);
    assert!(!listing.status.success(), "{listing:?}");
    assert_eq!(snapshots(&library.dir), before);

    let removed = run(
        &library.dir,
        &["roots", "--remove", watched.to_str().unwrap(), "--no-scan"],
    );
    assert!(removed.status.success(), "{removed:?}");
    assert!(
        store::load_catalog_only(&path)
            .unwrap()
            .unwrap()
            .roots
            .is_empty()
    );
}

#[test]
fn deferred_root_changes_keep_the_independent_conclusions_document_verbatim() {
    use aede_core::conclusions;

    for sqlite in [false, true] {
        let library = PersonalLibrary::new();
        let watched = library.dir.join("music");
        std::fs::create_dir(&watched).unwrap();
        let watched = watched.canonicalize().unwrap();
        let mut catalog = library.catalog.clone();
        catalog.roots = vec![watched.to_str().unwrap().into()];
        let path = library.dir.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &path).unwrap();

        let independent = conclusions::conclusions_path(&library.dir);
        let mut retained = conclusions::to_json(&conclusions::Conclusions::default());
        retained.set("future_field", "keep this data and formatting".into());
        let original = format!("{}\n", retained.to_string_pretty());
        std::fs::write(&independent, &original).unwrap();
        let result = run(
            &library.dir,
            &["roots", "--exclude", watched.to_str().unwrap(), "--no-scan"],
        );
        assert!(result.status.success(), "{result:?}");
        assert_eq!(std::fs::read_to_string(&independent).unwrap(), original);
        assert_eq!(
            store::load_catalog_only(&path).unwrap().unwrap().excluded,
            catalog.roots
        );
        assert_eq!(library.data().annotations.len(), 1);

        let unreadable = b"unfinished conclusions";
        std::fs::write(&independent, unreadable).unwrap();
        let listing = run(&library.dir, &["roots"]);
        assert!(listing.status.success(), "{listing:?}");
        assert!(String::from_utf8_lossy(&listing.stdout).contains("Never read"));
        assert_eq!(std::fs::read(independent).unwrap(), unreadable.as_slice());
    }
}

#[cfg(unix)]
#[test]
fn root_changes_escape_displayed_paths_without_rewriting_the_path_or_audio() {
    let library = PersonalLibrary::new();
    let music = library.dir.join("literal\u{1b}]0;title\u{7}\r");
    std::fs::create_dir(&music).unwrap();
    let audio = music.join("track.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let audio_before = std::fs::read(&audio).unwrap();
    let literal_path = music.canonicalize().unwrap().to_str().unwrap().to_owned();
    let mut catalog = library.catalog.clone();
    catalog.roots = vec![literal_path.clone()];
    store::save(&catalog, &store::catalog_path(&library.dir)).unwrap();
    assert_eq!(
        store::load(&store::catalog_path(&library.dir))
            .unwrap()
            .unwrap()
            .roots
            .as_slice(),
        std::slice::from_ref(&literal_path)
    );
    let mut failures = Vec::new();
    for arguments in [
        vec!["roots", "--exclude", &literal_path, "--no-scan"],
        vec!["roots", "--exclude", &literal_path, "--remove", "--no-scan"],
        vec!["roots", "--remove", &literal_path, "--no-scan"],
    ] {
        let result = run(&library.dir, &arguments);
        assert!(result.status.success(), "{arguments:?}: {result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        if unsafe_controls(&output) || !output.contains("literal\\u{1b}]0;title\\u{7}\\r") {
            failures.push(format!("{arguments:?}: {output:?}"));
        }
        let saved = store::load(&store::catalog_path(&library.dir))
            .unwrap()
            .unwrap();
        if arguments.contains(&"--exclude") && !arguments.contains(&"--remove") {
            assert_eq!(
                saved.excluded.as_slice(),
                std::slice::from_ref(&literal_path)
            );
        } else {
            assert!(saved.excluded.is_empty());
        }
        if arguments.contains(&"--exclude") {
            assert_eq!(saved.roots.as_slice(), std::slice::from_ref(&literal_path));
        } else {
            assert!(saved.roots.is_empty());
        }
        assert_eq!(std::fs::read(&audio).unwrap(), audio_before);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(unix)]
#[test]
fn scan_roots_check_and_spectrum_preserve_known_style_tokens_in_literal_paths() {
    let library = PersonalLibrary::new();
    let data = library.dir.join("dataliteral\u{1b}[31mred\u{1b}[0m");
    let music = library.dir.join("watchedliteral\u{1b}[31mred\u{1b}[0m");
    let excluded = music.join("excludedliteral\u{1b}[31mred\u{1b}[0m");
    std::fs::create_dir(&data).unwrap();
    std::fs::create_dir_all(&excluded).unwrap();
    std::fs::copy(user::user_path(&library.dir), user::user_path(&data)).unwrap();
    let personal_before = std::fs::read(user::user_path(&data)).unwrap();
    let audio = music.join("track.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let audio_before = std::fs::read(&audio).unwrap();
    let music = music.canonicalize().unwrap();
    let excluded = excluded.canonicalize().unwrap();
    let audio = audio.canonicalize().unwrap();
    let catalog_path = store::catalog_path(&data);
    let mut failures = Vec::new();
    let mut literal_line = |output: &str, boundary: &str, marker: &str, context: &str| {
        let expected = format!("{marker}\\u{{1b}}[31mred\\u{{1b}}[0m");
        if !output.lines().any(|line| {
            line.contains(context) && line.contains(&expected) && !unsafe_controls(line)
        }) {
            failures.push(format!(
                "{boundary} did not preserve {expected:?}: {output:?}"
            ));
        }
    };

    let result = run(&data, &["scan", music.to_str().unwrap()]);
    assert!(result.status.success(), "scan failed: {result:?}");
    let output = String::from_utf8(result.stdout).unwrap();
    literal_line(&output, "scan catalog footer", "dataliteral", "catalog:");
    let mut catalog = store::load(&catalog_path).unwrap().unwrap();
    assert_eq!(
        catalog.roots.iter().map(Path::new).collect::<Vec<_>>(),
        [&music]
    );
    assert_eq!(Path::new(&catalog.files[0].path), audio);
    let integrity = aede_core::audit::integrity::check(&audio).unwrap();
    catalog.files[0].integrity = Some(aede_core::model::IntegrityRecord {
        verdict: integrity.verdict,
        method: integrity.method.into(),
        checked_at: 1,
    });
    catalog.excluded = vec![excluded.to_str().unwrap().into()];
    store::save(&catalog, &catalog_path).unwrap();
    let before = snapshots(&data);

    for arguments in [
        vec!["roots"],
        vec!["check", music.to_str().unwrap()],
        vec!["spectrum", "--dry-run"],
    ] {
        let result = run(&data, &arguments);
        assert!(result.status.success(), "{arguments:?}: {result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        match arguments[0] {
            "roots" => {
                let (watched_table, excluded_table) = output.split_once("Never read").unwrap();
                literal_line(
                    watched_table,
                    "watched-root table",
                    "watchedliteral",
                    "watchedliteral",
                );
                literal_line(
                    excluded_table,
                    "excluded-root table",
                    "excludedliteral",
                    "excludedliteral",
                );
                literal_line(&output, "roots catalog footer", "dataliteral", "catalog:");
            }
            "check" => literal_line(&output, "check scope", "watchedliteral", "  in "),
            "spectrum" => literal_line(
                &output,
                "spectrum picture",
                "watchedliteral",
                "spectrograms",
            ),
            _ => unreachable!(),
        }
        assert_eq!(snapshots(&data), before, "{arguments:?} changed stores");
        let saved = store::load(&catalog_path).unwrap().unwrap();
        assert_eq!(
            saved.roots.iter().map(Path::new).collect::<Vec<_>>(),
            [&music]
        );
        assert_eq!(
            saved.excluded.iter().map(Path::new).collect::<Vec<_>>(),
            [&excluded]
        );
        assert_eq!(Path::new(&saved.files[0].path), audio);
        assert_eq!(std::fs::read(&audio).unwrap(), audio_before);
        assert_eq!(
            std::fs::read(user::user_path(&data)).unwrap(),
            personal_before
        );
        assert!(!spectrum::picture_for(&audio).exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn stats_refuses_copy_encoding_options_instead_of_printing_an_unfiltered_answer() {
    let library = PersonalLibrary::new();
    let before = snapshots(&library.dir);
    let mut accepted = Vec::new();
    for option in [
        "--compress=flac",
        "--quality=5",
        "--compress=invalid",
        "--quality=invalid",
    ] {
        let result = run(&library.dir, &["stats", option]);
        if result.status.success() || result.stderr.is_empty() {
            accepted.push(option);
        }
        assert_eq!(snapshots(&library.dir), before);
    }
    assert!(accepted.is_empty(), "accepted {accepted:?}");
}

#[test]
fn merge_refuses_an_unsupported_source_in_every_operation_mode() {
    let mut failures = Vec::new();
    for arguments in [
        vec!["merge", "--list", "--source=musicbrainz"],
        vec!["merge", "New Spelling", "Artist", "--source=musicbrainz"],
        vec!["merge", "--forget", "alias", "--source=musicbrainz"],
    ] {
        let library = PersonalLibrary::new();
        let mut personal = library.data();
        personal.same_artist.push(SameArtist {
            owner: LOCAL_USER.into(),
            spelling: "alias".into(),
            filed_as: "artist".into(),
            created_at: 1,
        });
        library.save(&personal);
        let before = snapshots(&library.dir);
        let result = run(&library.dir, &arguments);
        let error = String::from_utf8(result.stderr).unwrap();
        if result.status.success() || !error.contains("source") || snapshots(&library.dir) != before
        {
            failures.push(format!(
                "{arguments:?}: {:?}, {error:?}, stores unchanged={}",
                result.status,
                snapshots(&library.dir) == before
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn merge_refuses_simultaneous_listing_and_removal_without_changing_the_rule() {
    let library = PersonalLibrary::new();
    let mut personal = library.data();
    personal.same_artist.push(SameArtist {
        owner: LOCAL_USER.into(),
        spelling: "alias".into(),
        filed_as: "artist".into(),
        created_at: 1,
    });
    library.save(&personal);
    let before = snapshots(&library.dir);
    let result = run(&library.dir, &["merge", "--list", "--forget", "alias"]);
    assert!(
        !result.status.success(),
        "conflicting operations succeeded: {result:?}"
    );
    assert_eq!(snapshots(&library.dir), before);
    assert!(
        run(&library.dir, &["merge", "--list", "alias"])
            .status
            .success()
    );
}

#[test]
fn missing_refuses_invalid_list_windows_and_removal_without_forget() {
    let library = PersonalLibrary::new();
    let mut personal = library.data();
    personal.set_aside.push(user::SetAside {
        owner: LOCAL_USER.into(),
        release_group: "11111111-1111-4111-8111-111111111111".into(),
        title: "An absent album".into(),
        created_at: 1,
    });
    library.save(&personal);
    let before = snapshots(&library.dir);
    let mut failures = Vec::new();
    for arguments in [
        vec!["missing", "--list", "--limit=invalid"],
        vec!["missing", "--list", "--offset=invalid"],
        vec!["missing", "--remove", "An absent album"],
    ] {
        let result = run(&library.dir, &arguments);
        if result.status.success() || result.stderr.is_empty() {
            failures.push(format!("{arguments:?}: {:?}", result.status));
        }
        assert_eq!(snapshots(&library.dir), before);
    }
    assert!(run(&library.dir, &["missing", "--list"]).status.success());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(unix)]
#[test]
fn recursive_import_reports_unreadable_folders_before_publishing_and_retries_readable_inputs() {
    use std::os::unix::fs::PermissionsExt;

    let library = PersonalLibrary::new();
    let prior = aede_core::analysis::FileAnalysis {
        path: library.dir.join("previous.flac").to_str().unwrap().into(),
        source: "flaccompagnon".into(),
        source_version: 1,
        imported_at: 1,
        result_at_ns: 1,
        real_bit_depth: Some(20),
        ..Default::default()
    };
    let catalog_path = store::catalog_path(&library.dir);
    let mut catalog = library.catalog.clone();
    catalog.analyses.push(prior.clone());
    store::save(&catalog, &catalog_path).unwrap();
    let before = snapshots(&library.dir);
    let personal_before = library.bytes();
    let reports = library.dir.join("reports");
    let blocked = reports.join("unreadable-reports");
    std::fs::create_dir_all(&blocked).unwrap();
    let good_path = library.dir.join("good.flac");
    let other_path = library.dir.join("other.flac");
    for (destination, analysed, depth) in [
        (reports.join("good.json"), &good_path, 16),
        (blocked.join("other.json"), &other_path, 24),
    ] {
        let path =
            aede_core::json::Json::Str(analysed.to_str().unwrap().into()).to_string_compact();
        let report = format!(
            "{{\"format\":\"flaccompagnon-report\",\"version\":1,\"report\":{{\"files\":[{{\"path\":{path},\"real_bit_depth\":{depth}}}]}}}}"
        );
        std::fs::write(&destination, report).unwrap();
        assert_eq!(
            aede_core::analysis::read_report(&destination)
                .unwrap()
                .files
                .len(),
            1,
            "the traversal fixture must hold a valid report"
        );
    }

    let permissions = std::fs::metadata(&blocked).unwrap().permissions();
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let permission_error = std::fs::read_dir(&blocked).err();
    let attempt = Command::new(env!("CARGO_BIN_EXE_aede"))
        .arg("import")
        .arg(&reports)
        .env("AEDE_HOME", &library.dir)
        .env("NO_COLOR", "1")
        .env_remove("AEDE_DELEGATED_CHILD")
        .env_remove("AEDE_DELEGATED_DATA_DIR")
        .stdin(Stdio::null())
        .output();
    std::fs::set_permissions(&blocked, permissions).unwrap();
    let result = attempt.unwrap();
    let output = String::from_utf8(result.stdout).unwrap();
    let error = String::from_utf8(result.stderr).unwrap();
    let mut failures = Vec::new();
    if let Some(permission_error) = permission_error {
        assert_eq!(
            permission_error.kind(),
            std::io::ErrorKind::PermissionDenied
        );
        eprintln!("PermissionDenied branch exercised: mode-000 report directory was unreadable");
        if result.status.success() {
            failures.push(format!("unreadable import succeeded: {output:?}"));
        }
        if !error.contains(blocked.to_str().unwrap()) {
            failures.push(format!("offending directory was not reported: {error:?}"));
        }
        if output.contains("Reports read") || output.contains("Analyses stored") {
            failures.push(format!(
                "an incomplete import printed its success summary: {output:?}"
            ));
        }
        if snapshots(&library.dir) != before {
            failures.push("an incomplete import changed persistent stores".into());
        }
    } else {
        eprintln!(
            "Privileged Unix branch exercised: mode-000 directory remained readable; refusal coverage was not exercised"
        );
        assert!(result.status.success(), "{output:?}, {error:?}");
        let imported = store::load(&catalog_path).unwrap().unwrap();
        for path in [&good_path, &other_path] {
            assert!(
                imported
                    .analyses
                    .iter()
                    .any(|record| Path::new(&record.path) == path),
                "the readable directory must import both reports"
            );
        }
    }

    let retry = run(&library.dir, &["import", reports.to_str().unwrap()]);
    assert!(retry.status.success(), "readable retry failed: {retry:?}");
    let imported = store::load(&catalog_path).unwrap().unwrap();
    assert_eq!(imported.analyses.len(), 3);
    assert!(imported.analyses.contains(&prior));
    for (path, depth) in [(&good_path, 16), (&other_path, 24)] {
        assert!(imported.analyses.iter().any(|record| {
            Path::new(&record.path) == path
                && record.source == "flaccompagnon"
                && record.real_bit_depth == Some(depth)
        }));
    }
    assert_eq!(library.bytes(), personal_before);
    assert_eq!(imported.files.len(), library.catalog.files.len());
    assert_eq!(imported.roots, library.catalog.roots);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(unix)]
#[test]
fn album_preserves_literal_folder_styles_without_color() {
    terminal_paths::assert_literal_folder("album", false);
}

#[cfg(unix)]
#[test]
fn credits_preserves_literal_folder_styles_without_color() {
    terminal_paths::assert_literal_folder("credits", false);
}

#[cfg(unix)]
#[test]
fn album_preserves_literal_folder_styles_on_a_real_terminal() {
    terminal_paths::assert_literal_folder("album", true);
}

#[cfg(unix)]
#[test]
fn credits_preserves_literal_folder_styles_on_a_real_terminal() {
    terminal_paths::assert_literal_folder("credits", true);
}

#[cfg(unix)]
#[test]
fn album_navigation_preserves_literal_path_without_color() {
    terminal_paths::assert_literal_navigation(false);
}

#[cfg(unix)]
#[test]
fn album_navigation_preserves_literal_path_on_a_real_terminal() {
    terminal_paths::assert_literal_navigation(true);
}

#[cfg(unix)]
#[test]
fn credits_waiting_hint_preserves_literal_path_without_color() {
    terminal_paths::assert_literal_waiting_hint(false);
}

#[cfg(unix)]
#[test]
fn credits_waiting_hint_preserves_literal_path_on_a_real_terminal() {
    terminal_paths::assert_literal_waiting_hint(true);
}

#[test]
fn explicit_spectrum_settings_reach_the_renderer_through_the_real_cli() {
    let library = PersonalLibrary::new();
    let audio = library.dir.join("styled.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let mut catalog = library.catalog.clone();
    catalog.files[0].path = audio.to_str().unwrap().into();
    store::save(&catalog, &store::catalog_path(&library.dir)).unwrap();
    let drawing = aede_core::spectrum::settings::Settings {
        width: 320,
        height: 160,
        palette: "blue".into(),
        ..Default::default()
    };
    let option = format!("--spectrum-settings={}", drawing.document());
    let result = run(&library.dir, &["spectrum", &option, "--threads=1"]);
    assert!(result.status.success(), "{result:?}");
    let picture = spectrum::picture_for(&audio);
    assert!(!spectrum::out_of_date_with_settings(
        &audio, &picture, &drawing
    ));
    let saved = std::fs::read(&picture).unwrap();
    let bad = run(&library.dir, &["spectrum", "--spectrum-settings={}"]);
    assert!(!bad.status.success());
    assert_eq!(std::fs::read(&picture).unwrap(), saved);
}

#[test]
fn artist_discovery_is_read_only_and_refuses_track_exports_and_other_questions() {
    let library = PersonalLibrary::new();
    let before = snapshots(&library.dir);
    let result = run(&library.dir, &["artist", "Artist", "--discover", "--json"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let out = String::from_utf8(result.stdout).unwrap();
    assert!(
        out.contains("\"linked\":[]") && out.contains("\"similar\":[]"),
        "{out}"
    );
    for extra in [
        "--members",
        "--limit=1",
        "--csv",
        "--m3u",
        "--role=producer",
    ] {
        assert!(
            !run(&library.dir, &["artist", "Artist", "--discover", extra])
                .status
                .success()
        );
    }
    assert_eq!(snapshots(&library.dir), before);
}
