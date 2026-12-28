use super::*;

#[path = "export_test_support.rs"]
mod test_support;
use test_support::Outputs;

#[test]
fn missing_store_case_aliases_are_reserved_before_any_export_or_backup_write() {
    let mut failures = Vec::new();
    for relative in [
        "USER.JSON",
        "ACCOUNTS.JSON",
        ".AEDE.LOCK",
        ".INTEGRITY-WORK/.AEDE.LOCK",
    ] {
        for future in [false, true] {
            let fixture = Outputs::new();
            let data = if future {
                fixture.directory.join("future-data")
            } else {
                fixture.directory.clone()
            };
            let output = if future {
                fixture.directory.join("FUTURE-DATA").join(relative)
            } else {
                fixture.directory.join(relative)
            };
            let args = Args::parse([
                "export".into(),
                format!("--data={}", data.display()),
                format!("--output={}", output.display()),
            ]);
            for role in ["export", "backup"] {
                if preflight_path(&args, &output, role).is_ok() {
                    failures.push(format!(
                        "future={future} {relative}: {role} preflight accepted"
                    ));
                }
            }
            if emit(&args, "[]").is_ok() {
                failures.push(format!(
                    "future={future} {relative}: published into reserved state"
                ));
            }
            if std::fs::read_dir(&fixture.directory)
                .unwrap()
                .next()
                .is_some()
            {
                failures.push(format!(
                    "future={future} {relative}: preflight created output"
                ));
            }
        }
    }
    // Ordinary report names stay usable inside the data directory.
    let fixture = Outputs::new();
    let report = fixture.directory.join("report.json");
    emit(&fixture.args(&report), "[]").unwrap();
    assert_eq!(std::fs::read(&report).unwrap(), b"[]");

    // Existing names that the filesystem proves distinct are not guessed to
    // be aliases. This branch runs on native case-sensitive filesystems.
    #[cfg(not(windows))]
    {
        let store = fixture.directory.join("user.json");
        std::fs::write(&store, "retained personal data").unwrap();
        let uppercase = fixture.directory.join("USER.JSON");
        if !uppercase.exists() {
            std::fs::write(&uppercase, "an independent report").unwrap();
            emit(&fixture.args(&uppercase), "[]").unwrap();
            assert_eq!(std::fs::read(&uppercase).unwrap(), b"[]");
            assert_eq!(std::fs::read(&store).unwrap(), b"retained personal data");
        }
    }
    assert!(
        failures.is_empty(),
        "reserved state aliases must refuse before writing: {failures:#?}"
    );
}

#[test]
fn an_export_cannot_replace_active_stores_or_writer_locks() {
    let fixture = Outputs::new();
    std::fs::create_dir(fixture.directory.join(".integrity-work")).unwrap();
    for name in [
        "catalog.json",
        "catalog.sqlite3",
        "catalog.sqlite3-wal",
        "catalog.sqlite3-shm",
        "catalog.sqlite3-journal",
        "user.json",
        "sources.json",
        "conclusions.json",
        "integrity.json",
        ".integrity-work/.aede.lock",
        ".aede.lock",
        ".aede-server.lock",
    ] {
        let path = fixture.directory.join(name);
        std::fs::write(&path, "preserve this local data").unwrap();
        assert!(
            emit(&fixture.args(&path), "partial export").is_err(),
            "replaced {name}"
        );
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "preserve this local data"
        );
    }
    let case_alias = fixture.directory.join("USER.JSON");
    if case_alias.exists() {
        assert!(emit(&fixture.args(&case_alias), "partial export").is_err());
    }
    let missing_store = fixture.directory.join("not-created/../user.json");
    assert!(emit(&fixture.args(&missing_store), "partial export").is_err());
    assert!(
        !fixture.directory.join("not-created").exists(),
        "preflight creates no parents"
    );
    let future = fixture.directory.join("future-data");
    let args = Args::parse([
        "notes".into(),
        format!("--data={}", future.display()),
        format!("--output={}", future.join("user.json").display()),
    ]);
    assert!(emit(&args, "partial export").is_err());
    assert!(
        !future.exists(),
        "absent stores are reserved without creating the data folder"
    );
}

#[test]
fn exports_and_backups_cannot_write_into_managed_photographs() {
    let fixture = Outputs::new();
    let owner = "a".repeat(32);
    let item = "b".repeat(64);
    let name = format!("{}.jpg", "c".repeat(64));
    let path = fixture
        .directory
        .join("physical-photos")
        .join(&owner)
        .join(&item)
        .join(&name);
    let alias = fixture
        .directory
        .join("PHYSICAL-PHOTOS")
        .join(&owner)
        .join(&item)
        .join(&name);
    for missing in [&path, &alias] {
        let args = fixture.args(missing);
        assert!(preflight_path(&args, missing, "backup").is_err());
        assert!(emit(&args, "[]").is_err());
    }
    assert!(
        std::fs::read_dir(&fixture.directory)
            .unwrap()
            .next()
            .is_none()
    );

    let original = include_bytes!("../../../aede-core/tests/fixtures/images/baseline.jpg");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, original).unwrap();
    let args = fixture.args(&path);
    assert!(preflight_path(&args, &path, "backup").is_err());
    assert!(emit(&args, "[]").is_err());
    assert_eq!(std::fs::read(&path).unwrap().as_slice(), original);
}

#[cfg(unix)]
#[test]
fn explicit_file_exports_keep_existing_permissions_and_are_private_by_default() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Outputs::new();
    let report = fixture.directory.join("report.json");
    let mode = || std::fs::metadata(&report).unwrap().permissions().mode() & 0o777;
    emit(&fixture.args(&report), "[]").unwrap();
    assert_eq!(mode() & 0o077, 0);

    for expected in [0o600, 0o640] {
        std::fs::set_permissions(&report, std::fs::Permissions::from_mode(expected)).unwrap();
        emit(&fixture.args(&report), "[1]").unwrap();
        assert_eq!(mode(), expected);
        assert_eq!(std::fs::read(&report).unwrap(), b"[1]");
    }
}

#[test]
fn an_export_cannot_replace_existing_audio_even_with_a_different_extension() {
    let fixture = Outputs::new();
    for name in ["music.flac", "renamed.json"] {
        let path = fixture.flac(name);
        let before = std::fs::read(&path).unwrap();
        assert!(
            emit(&fixture.args(&path), "export").is_err(),
            "replaced {name}"
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

#[test]
fn export_refuses_a_directory_spelling_without_creating_a_file_or_parent() {
    let fixture = Outputs::new();
    let path = fixture.directory.join("new").join("report.json");
    let mut directory_spelling = path.as_os_str().to_owned();
    directory_spelling.push(std::path::MAIN_SEPARATOR_STR);
    let args = fixture.args(Path::new(&directory_spelling));

    let error = emit(&args, "[]").unwrap_err().to_string();
    assert!(error.contains("must name a file"), "{error}");
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn the_export_refusal_suggests_commands_that_keep_a_literal_name_as_one_argument() {
    for words in [
        &["export", "--", "-L'été \"Live\" $édition"][..],
        &["export", "--", "-L'été", "\"Live\"", "$édition"][..],
    ] {
        let args = Args::parse(words.iter().map(|word| (*word).to_owned()));
        let error = export(&args).unwrap_err().to_string();
        for command in ["album", "artist"] {
            assert!(
                error.contains(&format!(
                    "aede {command} --csv -- '-L'\\''été \"Live\" $édition'"
                )),
                "{error}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn export_refuses_live_and_dangling_symbolic_links() {
    use std::os::unix::fs::symlink;
    let fixture = Outputs::new();
    let target = fixture.directory.join("original.txt");
    std::fs::write(&target, "preserve").unwrap();
    let link = fixture.directory.join("result.json");
    symlink(&target, &link).unwrap();
    assert!(emit(&fixture.args(&link), "export").is_err());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "preserve");
    std::fs::remove_file(&target).unwrap();
    assert!(emit(&fixture.args(&link), "export").is_err());
    assert!(!target.exists());
}

#[cfg(unix)]
#[test]
fn an_active_store_reached_through_a_folder_alias_is_protected() {
    use std::os::unix::fs::symlink;
    let fixture = Outputs::new();
    let data = fixture.directory.join("data");
    let alias = fixture.directory.join("alias");
    std::fs::create_dir(&data).unwrap();
    symlink(&data, &alias).unwrap();
    let store = data.join("user.json");
    std::fs::write(&store, "preserve").unwrap();
    let args = Args::parse([
        "notes".into(),
        format!("--data={}", data.display()),
        format!("--output={}", alias.join("user.json").display()),
    ]);
    assert!(emit(&args, "partial export").is_err());
    assert_eq!(std::fs::read_to_string(store).unwrap(), "preserve");
}

#[cfg(unix)]
#[test]
fn a_store_linked_to_a_directory_does_not_block_independent_reports_there() {
    let fixture = Outputs::new();
    let outside = fixture.directory.join("reports");
    std::fs::create_dir(&outside).unwrap();
    let store = fixture.directory.join("user.json");
    std::os::unix::fs::symlink(&outside, &store).unwrap();
    let report = outside.join("report.json");
    emit(&fixture.args(&report), "[]").unwrap();
    assert_eq!(std::fs::read(&report).unwrap(), b"[]");
    assert!(emit(&fixture.args(&store), "[]").is_err());
    assert!(store.symlink_metadata().unwrap().file_type().is_symlink());
}

#[test]
fn replacing_an_export_preserves_a_hard_linked_store_and_allows_music_sidecars() {
    let fixture = Outputs::new();
    let store = fixture.directory.join("user.json");
    let output = fixture.directory.join("copy.json");
    std::fs::write(&store, "preserve").unwrap();
    std::fs::hard_link(&store, &output).unwrap();
    emit(&fixture.args(&output), "export").unwrap();
    assert_eq!(std::fs::read_to_string(&store).unwrap(), "preserve");
    assert_eq!(std::fs::read_to_string(output).unwrap(), "export");
    let music = fixture.directory.join("music");
    std::fs::create_dir(&music).unwrap();
    let sidecar = music.join("tracks.m3u");
    std::fs::write(&sidecar, "#EXTM3U\nprevious.flac\n").unwrap();
    emit(&fixture.args(&sidecar), "#EXTM3U\nnext.flac\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(sidecar).unwrap(),
        "#EXTM3U\nnext.flac\n"
    );
    let nested = music.join("new/report.json");
    emit(&fixture.args(&nested), "export").unwrap();
    assert_eq!(std::fs::read_to_string(nested).unwrap(), "export");
}

#[test]
fn an_m3u_export_refuses_a_path_that_would_inject_an_entry() {
    let catalog = aede_core::model::build(
        vec![aede_core::model::ScannedFile {
            path: "/music/track.flac\nhttps://unwanted.invalid/track".into(),
            size: 1,
            mtime: 0,
            tags: aede_core::tags::RawTags::default(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    );
    assert!(m3u(&catalog, &[0]).is_err());
}

#[test]
fn a_field_is_quoted_only_when_it_has_to_be() {
    assert_eq!(escape("So What", ','), "So What");
    assert_eq!(escape("Freedom, Pt. 2", ','), "\"Freedom, Pt. 2\"");
    // The separator decides: the same title needs nothing under `;`.
    assert_eq!(escape("Freedom, Pt. 2", ';'), "Freedom, Pt. 2");
    // Quotes are doubled, not escaped with a backslash.
    assert_eq!(escape("Say \"Hello\"", ','), "\"Say \"\"Hello\"\"\"");
    assert_eq!(escape("Two\nlines", ','), "\"Two\nlines\"");
}

#[test]
fn album_export_totals_saturate_extreme_measures_and_preserve_ordinary_values() {
    use aede_core::model::{AudioFile, Release, Track};

    let catalog = Catalog {
        files: [1u64 << 63, 1u64 << 63, 11, 13]
            .into_iter()
            .enumerate()
            .map(|(id, size)| AudioFile {
                id: id as Id,
                size,
                ..Default::default()
            })
            .collect(),
        tracks: [1u64 << 63, 1u64 << 63, 500, 700]
            .into_iter()
            .enumerate()
            .map(|(id, duration)| Track {
                id: id as Id,
                file_id: id as Id,
                release_id: Some((id / 2) as Id),
                duration_ms: Some(duration),
                ..Default::default()
            })
            .collect(),
        releases: (0..2)
            .map(|id| Release {
                id,
                track_ids: vec![id * 2, id * 2 + 1],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let (header, rows) = album_rows(&catalog, &[0, 1]);
    let duration = header
        .iter()
        .position(|name| *name == "duration_ms")
        .unwrap();
    let size = header
        .iter()
        .position(|name| *name == "size_bytes")
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][duration], u64::MAX.to_string());
    assert_eq!(rows[0][size], u64::MAX.to_string());
    assert_eq!(rows[1][duration], "1200");
    assert_eq!(rows[1][size], "24");
}

#[test]
fn album_integrity_requires_evidence_for_every_track() {
    use aede_core::audit::integrity::Verdict::{Damaged, Intact, NothingToCheck};
    use aede_core::model::{AudioFile, IntegrityRecord};

    let damaged = Damaged {
        detail: "checksum mismatch".into(),
    };
    for (verdicts, expected) in [
        (vec![], ""),
        (vec![Some(NothingToCheck)], "nothing_to_check"),
        (
            vec![Some(NothingToCheck), Some(NothingToCheck)],
            "nothing_to_check",
        ),
        (vec![Some(Intact)], "intact"),
        (vec![Some(Intact), Some(Intact)], "intact"),
        (vec![Some(Intact), Some(NothingToCheck)], "not_verified"),
        (vec![Some(NothingToCheck), Some(Intact)], "not_verified"),
        (vec![None], "not_verified"),
        (vec![None, Some(NothingToCheck)], "not_verified"),
        (vec![Some(Intact), None], "not_verified"),
        (vec![Some(damaged.clone()), Some(NothingToCheck)], "damaged"),
        (vec![Some(NothingToCheck), Some(damaged.clone())], "damaged"),
        (vec![None, Some(damaged.clone())], "damaged"),
        (vec![Some(Intact), Some(damaged)], "damaged"),
    ] {
        let files: Vec<AudioFile> = verdicts
            .iter()
            .cloned()
            .map(|verdict| AudioFile {
                integrity: verdict.map(|verdict| IntegrityRecord {
                    verdict,
                    method: "test".into(),
                    checked_at: 1,
                }),
                ..Default::default()
            })
            .collect();
        let references: Vec<&AudioFile> = files.iter().collect();
        assert_eq!(integrity_of(&references), expected, "{verdicts:?}");
    }
}

#[test]
fn m0_audit_cli_query_and_table_exports_keep_the_selected_image_formats() {
    use aede_core::{
        data_image, model,
        tags::{AudioProperties, RawTags},
    };
    let fixture = Outputs::new();
    let image_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-core/tests/data-images/bridge.iso");
    let mut metadata = data_image::inspect(&image_path).unwrap();
    assert!(metadata.entries.len() >= 2);
    metadata.entries.truncate(2);
    for (index, entry) in metadata.entries.iter_mut().enumerate() {
        let codec = if index == 0 { "flac" } else { "mp3" };
        entry.path = format!("Album/0{}.{codec}", index + 1);
        entry.tags = RawTags {
            properties: AudioProperties {
                codec: codec.into(),
                container: codec.into(),
                sample_rate: Some(if index == 0 { 96000 } else { 44100 }),
                bit_depth: (index == 0).then_some(24),
                channels: Some(2),
                duration_ms: Some(1000),
                bitrate_kbps: (index == 1).then_some(320),
                lossless: index == 0,
            },
            ..Default::default()
        };
        for (key, value) in [
            ("artist", "Ensemble"),
            ("album", "Image album"),
            ("title", if index == 0 { "First" } else { "Second" }),
        ] {
            entry.tags.insert(key, value);
        }
    }
    let physical = model::ScannedFile {
        path: "/music/disc.iso".into(),
        size: 9999,
        mtime: 1,
        tags: RawTags {
            data_image: Some(metadata),
            properties: AudioProperties {
                codec: "data-image".into(),
                container: "iso".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let catalog = model::build(vec![physical], vec!["/music".into()], 100, &[]);
    let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
    let catalog_path = fixture.directory.join(store::CATALOG_FILE);
    store::save_catalog_only(&catalog, &catalog_path).unwrap();
    let before = std::fs::read(&catalog_path).unwrap();
    let mut failures = Vec::new();
    for codec in ["flac", "mp3"] {
        let output = fixture.directory.join(format!("{codec}.json"));
        let args = Args::parse(vec![
            "query".into(),
            format!("codec:{codec}"),
            "--json".into(),
            format!("--data={}", fixture.directory.display()),
            format!("--output={}", output.display()),
        ]);
        super::super::annotate::query(&args).unwrap();
        let rows = aede_core::json::parse(&std::fs::read_to_string(output).unwrap()).unwrap();
        let rows = rows.as_arr().unwrap();
        assert_eq!(rows.len(), 1);
        if rows[0].field_str("codec").as_deref() != Some(codec)
            || rows[0].field_str("container").as_deref() != Some(codec)
            || rows[0].field_str("path").as_deref() != Some("/music/disc.iso")
            || rows[0].field_u64("size_bytes") != Some(9999)
        {
            failures.push(format!(
                "query codec:{codec} contradicted its selected programme: {:?}",
                rows[0]
            ));
        }
    }
    for tracks in [false, true] {
        let output = fixture
            .directory
            .join(if tracks { "tracks.csv" } else { "albums.csv" });
        let mut words = vec![
            "export".into(),
            "--csv".into(),
            format!("--data={}", fixture.directory.display()),
            format!("--output={}", output.display()),
        ];
        if tracks {
            words.push("--tracks".into());
        }
        export(&Args::parse(words)).unwrap();
        let text = std::fs::read_to_string(output).unwrap();
        let mut lines = text.lines();
        let header: Vec<_> = lines.next().unwrap().split(',').collect();
        let rows: Vec<Vec<_>> = lines.map(|line| line.split(',').collect()).collect();
        let field = if tracks { "codec" } else { "formats" };
        let column = header.iter().position(|name| *name == field).unwrap();
        let actual: Vec<_> = rows.iter().map(|row| row[column]).collect();
        let expected = if tracks {
            vec!["flac", "mp3"]
        } else {
            vec!["flac / mp3"]
        };
        if actual != expected {
            failures.push(format!(
                "export --csv tracks={tracks}: {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert_eq!(std::fs::read(catalog_path).unwrap(), before);
    assert!(!fixture.directory.join("user.json").exists());
    assert!(!fixture.directory.join("sources.json").exists());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
