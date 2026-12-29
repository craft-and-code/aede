use super::test_support::Sandbox;
use super::*;

#[test]
fn retained_exclusions_do_not_borrow_a_root_through_an_unknown_parent() {
    let sandbox = Sandbox::new();
    let track = sandbox.track("excluded/01.flac");
    std::fs::create_dir(sandbox.0.join("existing")).unwrap();
    sandbox.track("included/01.flac");
    let base = sandbox.0.canonicalize().unwrap();
    let folder = track.parent().unwrap().canonicalize().unwrap();
    let folders = [folder];
    let mut held = retained_exclusions::Exclusions::new(&folders);

    for (ancestor, final_folder, excluded) in [
        ("missing", "excluded", false),
        ("existing", "excluded", true),
        ("excluded", "included", false),
    ] {
        let mut raw = base.as_os_str().to_owned();
        for component in [ancestor, "..", final_folder, "01.flac"] {
            raw.push(std::path::MAIN_SEPARATOR_STR);
            raw.push(component);
        }
        let path = PathBuf::from(raw);
        assert!(
            path.components()
                .any(|part| part == std::path::Component::ParentDir)
        );
        assert_eq!(
            held.contains_file(path.to_str().unwrap()),
            excluded,
            "{path:?}"
        );
    }
}

#[test]
fn rescanning_symbolic_albums_keeps_the_legacy_reference_with_its_original_title() {
    use crate::{
        json::Json,
        model::EntityKind,
        store, tag_edit,
        user::{self, EntityRef, LOCAL_USER, UserData},
    };

    let sandbox = Sandbox::new();
    let music = sandbox.0.join("music");
    let roots = std::slice::from_ref(&music);
    let make_track = |name: &str, album: &str| {
        let path = sandbox
            .track(&format!("music/{name}.flac"))
            .canonicalize()
            .unwrap();
        let current = tag_edit::read(&path).unwrap();
        let fields = tag_edit::Fields::from([
            ("artist".into(), vec!["Fixture Artist".into()]),
            ("album_artist".into(), vec!["Fixture Artist".into()]),
            ("album".into(), vec![album.into()]),
            ("title".into(), vec![name.into()]),
        ]);
        tag_edit::Prepared::new(&path, &current.revision, &fields)
            .unwrap()
            .publish(&sandbox.0.join("backups"), || Ok(()))
            .unwrap();
        path
    };
    let original = make_track("90", "???");
    let (built, _) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    let mut document = store::to_json(&built);
    let Json::Obj(ref mut header) = document else {
        panic!("expected a catalogue document");
    };
    header.remove("legacy_symbolic_releases");
    let previous = store::from_json(&document).unwrap();
    let legacy = EntityRef::of(&previous, EntityKind::Release, 0).unwrap();
    assert_eq!(
        legacy.key,
        format!("fixture artist||{}", previous.releases[0].folder)
    );

    let mut personal = UserData::default();
    let annotation = personal.entry(LOCAL_USER, &legacy, 1);
    annotation.loved = true;
    annotation.note = Some("My original pressing".into());
    make_track("01", "!|!");

    let rescan = |old| {
        scan(roots, Some(old), &ScanOptions::default(), |_| {})
            .unwrap()
            .0
    };
    let next = rescan(&previous);
    assert_eq!(next.releases.len(), 2);
    let other = EntityRef::of(
        &next,
        EntityKind::Release,
        next.find_releases("!|!").0[0].id,
    )
    .unwrap();
    assert_ne!(other, legacy);
    let restricted = crate::parental::filtered_catalog(&next, &[], &[legacy.to_token()]).unwrap();
    assert_eq!(legacy.resolve(&restricted), None);
    assert_eq!(other.resolve(&restricted), Some(0));
    let db = sandbox.0.join(store::sqlite::FILE);
    store::save_catalog_only(&next, &db).unwrap();
    let reader = store::sqlite::browse::Reader::open(&db).unwrap().unwrap();
    let loaded = store::load_catalog_only(&db).unwrap().unwrap();
    for (reference, title) in [(&legacy, "???"), (&other, "!|!")] {
        let (projection, id) = reader
            .release_tracks(&reference.key, None)
            .unwrap()
            .unwrap();
        assert_eq!(projection.release(id).unwrap().title, title);
        assert_eq!(projection.tracks.len(), 1);
        assert_eq!(
            EntityRef::of(&projection, EntityKind::Release, id).as_ref(),
            Some(reference)
        );
        assert_eq!(
            loaded
                .release(reference.resolve(&loaded).unwrap())
                .unwrap()
                .title,
            title
        );
    }
    assert_eq!(user::reconcile(&mut personal, &loaded).attached, 1);
    assert_eq!(personal.annotations[0].target, legacy);
    assert!(personal.annotations[0].loved);
    assert_eq!(
        personal.annotations[0].note.as_deref(),
        Some("My original pressing")
    );

    let hidden = sandbox.0.join("held.flac");
    std::fs::rename(&original, &hidden).unwrap();
    let missing = rescan(&loaded);
    assert_eq!(legacy.resolve(&missing), None);
    assert_eq!(other.resolve(&missing), Some(0));
    assert_eq!(user::reconcile(&mut personal, &missing).waiting, 1);
    let missing = store::from_json(&store::to_json(&missing)).unwrap();
    std::fs::rename(hidden, original).unwrap();
    let restored = rescan(&missing);
    assert_eq!(
        restored
            .release(legacy.resolve(&restored).unwrap())
            .unwrap()
            .title,
        "???"
    );
    assert_eq!(user::reconcile(&mut personal, &restored).attached, 1);
    assert_eq!(personal.annotations[0].target, legacy);
}

#[test]
fn a_damaged_analysis_report_is_reported_without_hiding_audio_or_unrelated_json() {
    let sandbox = Sandbox::new();
    let audio = sandbox.0.join("song.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac"),
        &audio,
    )
    .unwrap();
    let broken = sandbox.0.join("damaged.json");
    let document = r#"{"format":"flaccompagnon-report","version":1,"files":["#;
    std::fs::write(&broken, document).unwrap();
    std::fs::write(
        sandbox.0.join("unrelated.json"),
        r#"{"format":"another-tool","comment":"flaccompagnon-report"}"#,
    )
    .unwrap();

    let (catalog, report) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(catalog.files.len(), 1);
    assert_eq!(report.reports, 0);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].0, broken.to_str().unwrap());
    assert!(report.failures[0].1.contains("not valid JSON"));
    assert_eq!(std::fs::read_to_string(broken).unwrap(), document);
}

#[test]
fn scan_and_explicit_import_admit_analysis_reports_with_a_utf8_bom() {
    let sandbox = Sandbox::new();
    let audio = sandbox.track("song.flac");
    let metadata = std::fs::metadata(&audio).unwrap();
    let path = sandbox.0.join("analysis.json");
    let document = serde_json::json!({
        "format": "flaccompagnon-report",
        "version": 1,
        "report": { "files": [{
            "path": audio.to_str().unwrap(),
            "size_bytes": metadata.len(),
            "modified_unix": mtime_seconds(&metadata)
        }] }
    });
    std::fs::write(&path, format!("\u{feff}{document}")).unwrap();
    std::fs::write(
        sandbox.0.join("unrelated.json"),
        "\u{feff}{\"format\":\"another-tool\"}",
    )
    .unwrap();

    let imported = analysis::read_report(&path).unwrap();
    assert_eq!(imported.files.len(), 1);
    let (catalog, report) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.reports, 1);
    assert!(report.failures.is_empty());
    assert_eq!(catalog.analyses.len(), 1);
    assert_eq!(catalog.analyses[0].path, audio.to_str().unwrap());
}

#[cfg(unix)]
#[test]
fn aliases_of_one_analysis_report_are_imported_once_when_the_scan_follows_them() {
    let library = Sandbox::new();
    let reports = Sandbox::new();
    let audio = library.track("song.flac");
    let metadata = std::fs::metadata(&audio).unwrap();
    let target = reports.0.join("external.json");
    let document = serde_json::json!({
        "format": "flaccompagnon-report",
        "version": 1,
        "report": { "files": [{
            "path": audio.to_str().unwrap(),
            "size_bytes": metadata.len(),
            "modified_unix": mtime_seconds(&metadata)
        }] }
    });
    std::fs::write(&target, document.to_string()).unwrap();
    let link = library.0.join("analysis.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    std::os::unix::fs::symlink(&target, library.0.join("second-link.json")).unwrap();

    for follow_symlinks in [false, true] {
        let options = ScanOptions {
            follow_symlinks,
            ..Default::default()
        };
        let (catalog, report) =
            scan(std::slice::from_ref(&library.0), None, &options, |_| {}).unwrap();
        assert_eq!(report.reports, usize::from(follow_symlinks));
        assert_eq!(catalog.analyses.len(), usize::from(follow_symlinks));
        assert!(report.failures.is_empty(), "{:?}", report.failures);
    }

    std::fs::write(target, r#"{"format":"flaccompagnon-report","report":{"#).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (_, report) = scan(std::slice::from_ref(&library.0), None, &options, |_| {}).unwrap();
    assert_eq!(report.failures.len(), 1);
    assert_eq!(Path::new(&report.failures[0].0), link);
}

#[test]
fn incremental_scan_rechecks_old_pcm_guesses_for_a_wav_missing_its_format() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("no-format.wav");
    let bytes = b"RIFF\x0e\0\0\0WAVEdata\x02\0\0\0\0\0";
    std::fs::write(&path, bytes).unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    let spelling = path.to_str().unwrap().to_owned();
    let mut previous = model::build(
        vec![ScannedFile {
            path: spelling.clone(),
            size: metadata.len(),
            mtime: mtime_seconds(&metadata),
            tags: RawTags {
                properties: tags::AudioProperties {
                    codec: "pcm".into(),
                    container: "wav".into(),
                    lossless: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![sandbox.0.to_str().unwrap().to_owned()],
        0,
        &[],
    );
    previous.file_metadata_revisions.insert(spelling.clone(), 3);
    previous.file_mtime_subseconds.insert(
        spelling.clone(),
        cache_modification_fraction(&metadata).unwrap(),
    );

    let (fresh, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&previous),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert!(fresh.files.is_empty());
    assert_eq!((report.read, report.reused, report.removed), (1, 0, 1));
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].0, spelling);
    assert!(report.failures[0].1.contains("missing WAV format chunk"));
    assert_eq!(std::fs::read(path).unwrap(), bytes.as_slice());
}

#[cfg(unix)]
#[test]
fn special_files_with_audio_extensions_are_not_opened_as_tracks() {
    let sandbox = Sandbox::new();
    std::os::unix::fs::symlink("/dev/null", sandbox.0.join("not-a-track.flac")).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (catalog, report) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
    assert_eq!(report.found, 0, "only regular files can be audio tracks");
    assert!(catalog.files.is_empty());
    assert!(report.failures.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_audio_paths_are_reported_without_lossy_catalog_identities() {
    use std::os::unix::ffi::OsStringExt;
    let sandbox = Sandbox::new();
    for byte in [0xfe, 0xff] {
        let path = sandbox.0.join(std::ffi::OsString::from_vec(
            [b"track".as_slice(), &[byte], b".flac"].concat(),
        ));
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac"),
            path,
        )
        .unwrap();
    }
    let (catalog, report) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert!(catalog.files.is_empty(), "paths must round-trip exactly");
    assert_eq!(report.found, 0);
    assert_eq!(report.failures.len(), 2);
    assert_ne!(report.failures[0].0, report.failures[1].0);
    assert!(
        report
            .failures
            .iter()
            .all(|(_, reason)| reason.contains("UTF-8"))
    );
}

#[cfg(unix)]
#[test]
fn a_non_utf8_root_is_refused_without_persisting_a_lossy_path() {
    use std::os::unix::ffi::OsStringExt;
    let sandbox = Sandbox::new();
    let root = sandbox
        .0
        .join(std::ffi::OsString::from_vec(vec![b'a', 0xff]));
    let error = scan(&[root], None, &Default::default(), |_| {}).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("UTF-8"));
}

#[test]
fn malformed_root_and_exclusion_paths_are_refused_before_traversal() {
    let sandbox = Sandbox::new();
    sandbox.track("track.flac");
    for path in [PathBuf::new(), PathBuf::from("invalid\0folder")] {
        for exclusion in [false, true] {
            let (roots, options) = if exclusion {
                (
                    vec![sandbox.0.clone()],
                    ScanOptions {
                        excluded: vec![path.clone()],
                        ..Default::default()
                    },
                )
            } else {
                (vec![path.clone()], ScanOptions::default())
            };
            let mut observed = false;
            let result = scan(&roots, None, &options, |_| observed = true);
            assert!(!observed, "traversed with invalid path {path:?}");
            assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        }
    }
}

#[test]
fn a_file_changed_during_tag_read_is_reported_instead_of_cached() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let outcome = read_fresh(&path, false, |path| {
        let tags = tags::read(path)?;
        let mut bytes = std::fs::read(path)?;
        bytes.push(0);
        std::fs::write(path, bytes)?;
        Ok(tags)
    });
    let Err(tags::TagError::Io(error)) = outcome else {
        panic!("a changing file must not acquire a reusable metadata snapshot");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
}

#[test]
fn a_concurrent_rewrite_is_not_misreported_as_permanent_audio_corruption() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let outcome = read_fresh(&path, false, |path| {
        let mut bytes = std::fs::read(path)?;
        bytes.push(0);
        std::fs::write(path, bytes)?;
        Err(tags::TagError::Malformed("rewrite in progress"))
    });
    assert!(
        matches!(outcome, Err(tags::TagError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted)
    );
}

#[test]
fn a_file_that_disappears_during_tag_read_is_temporarily_unavailable() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let outcome = read_fresh(&path, false, |path| {
        let tags = tags::read(path)?;
        std::fs::rename(path, path.with_extension("pending"))?;
        Ok(tags)
    });
    assert!(
        matches!(outcome, Err(tags::TagError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted)
    );

    // A later scan can confirm the removal when the path is already absent.
    let outcome = read_fresh(&path, false, tags::read);
    assert!(
        matches!(outcome, Err(tags::TagError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound)
    );
}

#[cfg(unix)]
#[test]
fn a_file_replaced_during_tag_read_is_detected_even_with_equal_size_and_time() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let replacement = sandbox.track("replacement.flac");
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let outcome = read_fresh(&path, false, |path| {
        let tags = tags::read(path)?;
        std::fs::rename(&replacement, path)?;
        Ok(tags)
    });
    assert!(
        matches!(outcome, Err(tags::TagError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted)
    );
}

#[cfg(unix)]
#[test]
fn an_in_place_rewrite_during_tag_read_is_detected_after_restoring_mtime() {
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, Instant};

    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let before = std::fs::metadata(&path).unwrap();
    let modified = before.modified().unwrap();
    let outcome = read_fresh(&path, false, |path| {
        let tags = tags::read(path)?;
        let mut bytes = std::fs::read(path)?;
        bytes[0] ^= 1;
        std::fs::write(path, bytes)?;
        let held = std::fs::File::options().write(true).open(path)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            held.set_times(std::fs::FileTimes::new().set_modified(modified))?;
            let after = held.metadata()?;
            if (after.ctime(), after.ctime_nsec()) != (before.ctime(), before.ctime_nsec()) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "filesystem change time did not advance"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(tags)
    });
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );
    assert!(
        matches!(outcome, Err(tags::TagError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted)
    );
}

#[cfg(unix)]
#[test]
fn a_replaced_excluded_folder_stays_excluded_when_following_symlinks() {
    let sandbox = Sandbox::new();
    let excluded_track = sandbox.track("music/retired/01.flac");
    let included_track = sandbox.track("music/retired-live/02.flac");
    let root = sandbox.0.join("music");
    let roots = std::slice::from_ref(&root);
    let excluded = excluded_track.parent().unwrap();
    let (previous, _) = scan(roots, None, &Default::default(), |_| {}).unwrap();
    assert_eq!(previous.files.len(), 2);

    let moved = sandbox.0.join("external");
    std::fs::rename(excluded, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, excluded).unwrap();
    let original = std::fs::read(moved.join("01.flac")).unwrap();
    let options = ScanOptions {
        excluded: vec![excluded.to_path_buf()],
        follow_symlinks: true,
        ..Default::default()
    };
    let (catalog, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_eq!(catalog.files.len(), 1);
    assert_eq!(Path::new(&catalog.files[0].path), included_track);
    assert_eq!(report.removed_paths, [excluded_track.to_str().unwrap()]);
    assert_eq!(std::fs::read(moved.join("01.flac")).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn followed_directory_aliases_choose_a_stable_catalog_path() {
    let sandbox = Sandbox::new();
    let target = sandbox.track("z-album/01.flac");
    std::os::unix::fs::symlink(target.parent().unwrap(), sandbox.0.join("a-alias")).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (catalog, _) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
    assert_eq!(catalog.files.len(), 1);
    assert_eq!(
        Path::new(&catalog.files[0].path),
        sandbox.0.join("a-alias").join("01.flac")
    );
}

#[cfg(unix)]
#[test]
fn root_order_does_not_change_followed_aliases_or_the_persisted_catalog() {
    let sandbox = Sandbox::new();
    let target = sandbox
        .track("z-album/01.flac")
        .parent()
        .unwrap()
        .to_path_buf();
    let alias = sandbox.0.join("a-alias");
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (first, _) = scan(&[target.clone(), alias.clone()], None, &options, |_| {}).unwrap();
    let (mut second, _) = scan(&[alias, target], None, &options, |_| {}).unwrap();
    second.scanned_at = first.scanned_at;
    // Independent scans can cross a clock second; compare root ordering,
    // preserving every file/path assertion while excluding wall-clock facts.
    for (path, added_at) in &mut second.file_added_at {
        if let Some(previous) = first.file_added_at.get(path) {
            *added_at = *previous;
        }
    }
    assert_eq!(
        crate::store::to_json(&first),
        crate::store::to_json(&second)
    );
}

#[cfg(unix)]
#[test]
fn unavailable_alias_preserves_tracks_walked_through_its_real_path() {
    let sandbox = Sandbox::new();
    let root = sandbox.0.canonicalize().unwrap();
    let track = sandbox.track("a-real/01.flac").canonicalize().unwrap();
    let alias = root.join("z-alias");
    std::os::unix::fs::symlink(track.parent().unwrap(), &alias).unwrap();
    let roots = std::slice::from_ref(&root);
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(roots, None, &options, |_| {}).unwrap();
    assert_eq!(previous.files.len(), 1);
    assert_eq!(Path::new(&previous.files[0].path), track);

    let offline = ScanOptions {
        unavailable_roots: vec![alias],
        ..options
    };
    let (refreshed, report) = scan(roots, Some(&previous), &offline, |_| {}).unwrap();
    assert_eq!(report.preserved, 1);
    assert!(report.removed_paths.is_empty());
    assert_eq!(refreshed.files.len(), 1);
    assert_eq!(Path::new(&refreshed.files[0].path), track);
}

#[test]
fn inaccessible_root_keeps_cached_tracks_and_reports_the_error() {
    let sandbox = Sandbox::new();
    let track = sandbox.track("Album/01.flac");
    let root = track.parent().unwrap().to_path_buf();
    let (first, _) = scan(
        std::slice::from_ref(&root),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::write(&root, b"this is no longer a readable directory").unwrap();
    let (second, report) = scan(
        std::slice::from_ref(&root),
        Some(&first),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(second.files.len(), 1, "inaccessible is not deleted");
    assert_eq!(second.files[0].path, first.files[0].path);
    assert_eq!(report.removed, 0);
    assert!(
        report
            .failures
            .iter()
            .any(|(path, _)| Path::new(path) == root)
    );
}

#[test]
fn same_second_same_size_changes_are_read_again() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let second = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let set_time = |fraction| {
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(second + std::time::Duration::from_nanos(fraction)),
            )
            .unwrap();
    };
    set_time(100_000_000);
    let (first, _) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    set_time(800_000_000);
    let (second, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&first),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        report.read, 1,
        "fractional timestamps are part of file identity"
    );
    assert_eq!(report.reused, 0);
    assert_eq!(second.files[0].mtime, first.files[0].mtime);
}

#[test]
fn distinct_pre_epoch_modification_times_are_not_reused_as_one_identity() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("01.flac");
    let set_time = |seconds| {
        let modified = std::time::UNIX_EPOCH - std::time::Duration::from_secs(seconds);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            modified
        );
    };
    set_time(100);
    let (first, _) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert!(first.file_mtime_subseconds.is_empty());
    set_time(200);
    let (_, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&first),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.read, 1);
    assert_eq!(report.reused, 0);
}

#[test]
fn cover_art_rank() {
    assert_eq!(cover_rank("cover.jpg"), Some(0));
    assert_eq!(cover_rank("folder.png"), Some(1));
    assert_eq!(cover_rank("cover-back.jpg"), Some(COVER_NAMES.len()));
    assert_eq!(cover_rank("scan-back.jpg"), Some(2 * COVER_NAMES.len()));
    assert_eq!(cover_rank("notes.txt"), None);
    assert_eq!(cover_rank("no_extension"), None);
}

#[test]
fn scan_reports_cover_attachment_changes_for_cached_audio() {
    let sandbox = Sandbox::new();
    let audio = sandbox.track("01.flac");
    let root = std::slice::from_ref(&sandbox.0);
    let (mut previous, _) = scan(root, None, &ScanOptions::default(), |_| {}).unwrap();
    assert!(previous.releases[0].cover_path.is_none());

    let cover = sandbox.0.join("cover.png");
    let image = include_bytes!("../tests/fixtures/images/rgba.png");
    for present in [true, false] {
        if present {
            std::fs::write(&cover, image).unwrap();
        } else {
            std::fs::remove_file(&cover).unwrap();
        }
        let (catalog, report) =
            scan(root, Some(&previous), &ScanOptions::default(), |_| {}).unwrap();
        assert_eq!(report.reused, 1);
        assert_eq!(
            catalog.releases[0].cover_path.as_deref().map(Path::new),
            present.then_some(cover.as_path())
        );
        assert_eq!(report.changed_paths, [audio.to_str().unwrap()]);

        let (_, unchanged) = scan(root, Some(&catalog), &ScanOptions::default(), |_| {}).unwrap();
        assert!(unchanged.changed_paths.is_empty());
        previous = catalog;
    }
}

#[cfg(unix)]
#[test]
fn a_temporarily_unreadable_cover_survives_while_its_audio_is_available() {
    let sandbox = Sandbox::new();
    let audio = sandbox.track("album/01.flac");
    let folder = audio.parent().unwrap().to_path_buf();
    let roots = std::slice::from_ref(&folder);
    let original = sandbox.0.join("original.png");
    let cover = folder.join("cover.png");
    std::fs::write(
        &original,
        include_bytes!("../tests/fixtures/images/rgba.png"),
    )
    .unwrap();
    std::os::unix::fs::symlink(&original, &cover).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(roots, None, &options, |_| {}).unwrap();
    assert_eq!(
        previous.releases[0].cover_path.as_deref().map(Path::new),
        Some(cover.as_path())
    );

    std::fs::remove_file(original).unwrap();
    let (partial, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_eq!(report.reused, 1);
    assert_eq!(report.preserved, 0);
    assert!(
        report
            .failures
            .iter()
            .any(|(path, _)| Path::new(path) == cover.as_path())
    );
    assert_eq!(
        partial.releases[0].cover_path.as_deref().map(Path::new),
        Some(cover.as_path())
    );
    assert!(report.changed_paths.is_empty());

    std::fs::remove_file(&cover).unwrap();
    let (removed, report) = scan(roots, Some(&partial), &options, |_| {}).unwrap();
    assert!(removed.releases[0].cover_path.is_none());
    assert_eq!(
        report
            .changed_paths
            .iter()
            .map(Path::new)
            .collect::<Vec<_>>(),
        [audio.as_path()]
    );
}

#[test]
fn lyrics_sidecar_suffixes_keep_their_walked_spelling_on_fresh_and_cached_reads() {
    for suffix in ["LRC", "LrC", "lrc"] {
        let sandbox = Sandbox::new();
        let audio = sandbox.track("01.flac");
        let roots = std::slice::from_ref(&sandbox.0);
        let (previous, _) = scan(roots, None, &Default::default(), |_| {}).unwrap();
        assert!(previous.files[0].lyrics_path.is_none());

        let sidecar = audio.with_extension(suffix);
        std::fs::write(&sidecar, "[00:01]words").unwrap();
        for old in [None, Some(&previous)] {
            let (catalog, report) = scan(roots, old, &Default::default(), |_| {}).unwrap();
            assert_eq!(report.reused, usize::from(old.is_some()));
            assert_eq!(
                catalog.files[0].lyrics_path.as_deref().map(Path::new),
                Some(sidecar.as_path()),
                "{suffix} must be found without changing its native spelling"
            );
            let lyrics = catalog.lyrics_of_track(catalog.tracks[0].id).unwrap();
            assert_eq!(lyrics.text(), "words");

            std::fs::remove_file(&sidecar).unwrap();
            let (without, report) =
                scan(roots, Some(&catalog), &Default::default(), |_| {}).unwrap();
            assert_eq!(report.reused, 1);
            assert!(without.files[0].lyrics_path.is_none());
            std::fs::write(&sidecar, "[00:01]words").unwrap();
        }
    }
}

#[test]
fn scan_of_a_real_folder() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let (catalog, report) = scan(&[root], None, &ScanOptions::default(), |_| {}).expect("scan");

    assert!(report.found >= 8, "files found: {}", report.found);
    assert_eq!(report.read, report.found);
    assert_eq!(report.reused, 0);
    assert!(
        report.failures.is_empty(),
        "failures: {:?}",
        report.failures
    );
    assert_eq!(catalog.files.len(), report.found);
    assert!(catalog.find_artist("Miles Davis").is_some());
}

#[test]
fn second_scan_reuses_everything() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let (first, _) = scan(
        std::slice::from_ref(&root),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    let (mut second, report) =
        scan(&[root], Some(&first), &ScanOptions::default(), |_| {}).unwrap();

    assert_eq!(report.read, 0, "no file should have been read again");
    assert_eq!(report.reused, report.found);
    // And the rebuilt catalog must be identical.
    second.scanned_at = first.scanned_at;
    assert_eq!(
        crate::store::to_json(&first),
        crate::store::to_json(&second)
    );
    assert_eq!(
        crate::conclusions::to_json(&crate::conclusions::Conclusions::from_catalog(&first)),
        crate::conclusions::to_json(&crate::conclusions::Conclusions::from_catalog(&second))
    );
}

#[test]
fn a_file_that_disappears_after_discovery_is_kept_until_the_next_listing() {
    let sandbox = Sandbox::new();
    let track = sandbox.track("Album/01.flac");
    let roots = std::slice::from_ref(&sandbox.0);
    let options = ScanOptions::default();
    let (previous, _) = scan(roots, None, &options, |_| {}).unwrap();

    let (retained, report) = scan(roots, Some(&previous), &options, |progress| {
        if matches!(progress, Progress::Discovered(1)) {
            std::fs::remove_file(&track).unwrap();
        }
    })
    .unwrap();
    assert_eq!((report.found, report.read, report.preserved), (1, 1, 1));
    assert!(report.removed_paths.is_empty());
    assert_eq!(report.failures.len(), 1);
    assert_eq!(Path::new(&report.failures[0].0), track.as_path());
    assert_eq!(retained.files.len(), 1);
    assert_eq!(Path::new(&retained.files[0].path), track.as_path());

    let (current, report) = scan(roots, Some(&retained), &options, |_| {}).unwrap();
    assert!(current.files.is_empty());
    assert_eq!(
        report
            .removed_paths
            .iter()
            .map(Path::new)
            .collect::<Vec<_>>(),
        [track.as_path()]
    );
    assert!(report.failures.is_empty());
}

#[test]
fn missing_files_in_accessible_folders_are_removed() {
    let sandbox = Sandbox::new();
    let track = sandbox.track("Album/01.flac");
    let (first, _) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_file(&track).unwrap();
    let (second, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&first),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert!(second.files.is_empty());
    assert_eq!(report.removed, 1);
    assert_eq!(
        report
            .removed_paths
            .iter()
            .map(Path::new)
            .collect::<Vec<_>>(),
        [track.as_path()]
    );
    assert!(report.failures.is_empty());
}

#[test]
fn legacy_second_precision_is_refreshed_once_then_reused_after_reload() {
    let sandbox = Sandbox::new();
    sandbox.track("01.flac");
    let (mut legacy, _) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    legacy.file_mtime_subseconds.clear();
    let legacy = crate::store::from_json(&crate::store::to_json(&legacy)).unwrap();
    let (fresh, first_report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&legacy),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(first_report.read, 1);
    let stored = crate::store::from_json(&crate::store::to_json(&fresh)).unwrap();
    let (_, second_report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&stored),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(second_report.read, 0);
    assert_eq!(second_report.reused, 1);
}

#[test]
fn full_read_still_preserves_inaccessible_paths() {
    let sandbox = Sandbox::new();
    let track = sandbox.track("Album/01.flac");
    let root = track.parent().unwrap().to_path_buf();
    let (first, _) = scan(
        std::slice::from_ref(&root),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::write(&root, b"not a directory").unwrap();
    let options = ScanOptions {
        force_read: true,
        ..Default::default()
    };
    let (second, report) = scan(&[root], Some(&first), &options, |_| {}).unwrap();
    assert_eq!(second.files.len(), 1);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
}

#[test]
fn explicit_exclusions_still_remove_entries_below_an_inaccessible_root() {
    let sandbox = Sandbox::new();
    let track = sandbox.track("Album/01.flac");
    let root = track.parent().unwrap().to_path_buf();
    let (first, _) = scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::write(&root, b"not a directory").unwrap();
    let options = ScanOptions {
        excluded: vec![root.clone()],
        ..Default::default()
    };
    let (second, report) = scan(&[root], Some(&first), &options, |_| {}).unwrap();
    assert!(second.files.is_empty());
    assert_eq!(report.preserved, 0);
    assert_eq!(report.removed, 1);
}

#[test]
fn the_rebuilt_catalog_holds_the_exclusions_the_scan_actually_applied() {
    let sandbox = Sandbox::new();
    let wanted = sandbox.track("library/wanted.flac");
    let earlier = sandbox.track("library/earlier/track.flac");
    let later = sandbox.track("library/later/track.flac");
    let roots = [wanted.parent().unwrap().to_path_buf()];
    let mut previous = None;
    for (excluded, paths) in [
        (
            vec![earlier.parent().unwrap().to_path_buf()],
            vec![&later, &wanted],
        ),
        (
            vec![later.parent().unwrap().to_path_buf()],
            vec![&earlier, &wanted],
        ),
        (Vec::new(), vec![&earlier, &later, &wanted]),
    ] {
        let options = ScanOptions {
            excluded: excluded.clone(),
            ..Default::default()
        };
        let (current, _) = scan(&roots, previous.as_ref(), &options, |_| {}).unwrap();
        let stored: Vec<_> = current.excluded.iter().map(PathBuf::from).collect();
        assert_eq!(stored, excluded);
        let actual: Vec<_> = current
            .files
            .iter()
            .map(|file| PathBuf::from(&file.path))
            .collect();
        assert_eq!(actual.iter().collect::<Vec<_>>(), paths);
        previous = Some(current);
    }
}

#[test]
fn cover_choice_is_deterministic_when_preference_ranks_tie() {
    let sandbox = Sandbox::new();
    sandbox.track("01.flac");
    std::fs::write(sandbox.0.join("cover-z.png"), b"later path").unwrap();
    std::fs::write(sandbox.0.join("cover-a.jpg"), b"earlier path").unwrap();
    let expected = sandbox.0.join("cover-a.jpg");
    assert_eq!(cover_in(&sandbox.0), Some(expected.clone()));
    let (catalog, _) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    let actual = catalog.releases[0].cover_path.as_deref().map(Path::new);
    assert_eq!(actual, Some(expected.as_path()));
}

#[cfg(unix)]
#[test]
fn live_cover_lookup_and_default_scan_ignore_linked_candidates() {
    let sandbox = Sandbox::new();
    sandbox.track("01.flac");
    let original = sandbox.0.join("source-art.bin");
    std::fs::write(&original, b"linked artwork").unwrap();
    let link = sandbox.0.join("cover.jpg");
    std::os::unix::fs::symlink(&original, &link).unwrap();
    assert_eq!(cover_in(&sandbox.0), None);

    let regular = sandbox.0.join("folder.jpg");
    std::fs::write(&regular, b"ordinary artwork").unwrap();
    let roots = std::slice::from_ref(&sandbox.0);
    for (follow_symlinks, expected) in [(false, &regular), (true, &link)] {
        let options = ScanOptions {
            follow_symlinks,
            ..Default::default()
        };
        let (catalog, _) = scan(roots, None, &options, |_| {}).unwrap();
        let cover = catalog.releases[0].cover_path.as_deref().map(Path::new);
        assert_eq!(cover, Some(expected.as_path()));
    }
    assert_eq!(cover_in(&sandbox.0), Some(regular));
    assert_eq!(std::fs::read_link(link).unwrap(), original);
}

#[test]
fn hidden_artwork_does_not_block_a_visible_cover_for_an_ordinary_scan() {
    let sandbox = Sandbox::new();
    sandbox.track("01.flac");
    let hidden = sandbox.0.join("._cover.jpg");
    let companion = b"hidden filesystem companion";
    std::fs::write(&hidden, companion).unwrap();
    let roots = std::slice::from_ref(&sandbox.0);
    let (catalog, _) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    assert!(catalog.releases[0].cover_path.is_none());
    assert_eq!(cover_in(&sandbox.0), None);

    let image = include_bytes!("../tests/fixtures/images/baseline.jpg");
    let written = crate::coverart::write_beside(&sandbox.0, image).unwrap();
    assert_eq!(std::fs::read(&written).unwrap(), image.as_slice());
    assert_eq!(std::fs::read(hidden).unwrap(), companion.as_slice());

    let (catalog, report) = scan(roots, Some(&catalog), &ScanOptions::default(), |_| {}).unwrap();
    assert_eq!(report.reused, 1);
    assert_eq!(
        catalog.releases[0].cover_path.as_deref().map(Path::new),
        Some(written.as_path())
    );
}

#[test]
fn exact_cover_names_take_priority_over_prefixed_images_on_cached_scans() {
    let sandbox = Sandbox::new();
    let audio = sandbox.track("01.flac");
    let back = sandbox.0.join("cover-back.jpg");
    std::fs::write(
        &back,
        include_bytes!("../tests/fixtures/images/progressive.jpg"),
    )
    .unwrap();
    let root = std::slice::from_ref(&sandbox.0);
    let (previous, _) = scan(root, None, &Default::default(), |_| {}).unwrap();
    assert_eq!(
        previous.releases[0].cover_path.as_deref().map(Path::new),
        Some(back.as_path())
    );

    let exact = sandbox.0.join("cover.jpg");
    std::fs::write(
        &exact,
        include_bytes!("../tests/fixtures/images/baseline.jpg"),
    )
    .unwrap();
    assert_eq!(cover_in(&sandbox.0), Some(exact.clone()));
    let (catalog, report) = scan(root, Some(&previous), &Default::default(), |_| {}).unwrap();
    assert_eq!(report.reused, 1);
    assert_eq!(report.changed_paths, [audio.to_str().unwrap()]);
    assert_eq!(
        catalog.releases[0].cover_path.as_deref().map(Path::new),
        Some(exact.as_path())
    );
}

#[test]
fn first_catalog_dates_survive_rescans_and_never_backfill_legacy_files() {
    let directory = Sandbox::new();
    directory.track("one.flac");
    let (first, _) = scan(
        std::slice::from_ref(&directory.0),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    let path = first.files[0].path.clone();
    assert_eq!(first.file_added_at[&path], first.scanned_at);
    let mut dated = first.clone();
    dated.file_added_at.insert(path.clone(), 123);
    let (again, _) = scan(
        std::slice::from_ref(&directory.0),
        Some(&dated),
        &ScanOptions {
            force_read: true,
            ..Default::default()
        },
        |_| {},
    )
    .unwrap();
    assert_eq!(again.file_added_at[&path], 123);
    let mut legacy = first;
    legacy.file_added_at.clear();
    directory.track("two.flac");
    let (changed, _) = scan(
        std::slice::from_ref(&directory.0),
        Some(&legacy),
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    assert!(!changed.file_added_at.contains_key(&path));
    assert_eq!(changed.file_added_at.len(), 1);
    let decoded = crate::store::from_json(&crate::store::to_json(&changed)).unwrap();
    assert_eq!(decoded.file_added_at, changed.file_added_at);
}

#[test]
fn unmounted_empty_directory_keeps_tracks_until_volume_returns() {
    let sandbox = Sandbox::new();
    let path = sandbox.track("mounted/01.flac");
    let root = path.parent().unwrap().to_path_buf();
    let (first, _) = scan(
        std::slice::from_ref(&root),
        None,
        &ScanOptions::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_file(&path).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![root.clone()],
        ..Default::default()
    };
    let (retained, report) =
        scan(std::slice::from_ref(&root), Some(&first), &options, |_| {}).unwrap();
    assert_eq!(retained.files.len(), 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.preserved, 1);
    let (mounted_empty, _) =
        scan(&[root], Some(&retained), &ScanOptions::default(), |_| {}).unwrap();
    assert!(
        mounted_empty.files.is_empty(),
        "an available empty volume is actually empty"
    );
}

#[test]
fn unavailable_mountpoints_are_not_read_as_audio_placeholders() {
    let sandbox = Sandbox::new();
    let cached = sandbox.track("volume.flac/cached.flac");
    let mounted = cached.parent().unwrap().to_path_buf();
    let neighbour = sandbox.track("neighbour.flac");
    let roots = std::slice::from_ref(&sandbox.0);
    let (previous, _) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    std::fs::rename(&mounted, sandbox.0.join(".detached")).unwrap();
    std::fs::copy(&neighbour, &mounted).unwrap();

    let options = ScanOptions {
        force_read: true,
        unavailable_roots: vec![mounted.clone()],
        ..Default::default()
    };
    let (refreshed, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_eq!((report.found, report.read, report.preserved), (1, 1, 1));
    assert!(report.added_paths.is_empty());
    assert!(report.removed_paths.is_empty());
    let paths: BTreeSet<_> = refreshed
        .files
        .iter()
        .map(|file| PathBuf::from(&file.path))
        .collect();
    assert_eq!(paths, BTreeSet::from([cached, neighbour]));
    assert!(mounted.is_file());
}

#[test]
fn an_offline_disc_cannot_preserve_a_cover_removed_from_another_disc() {
    let sandbox = Sandbox::new();
    let first = sandbox.track("Album/Disc 1/01.flac");
    let second = sandbox.track("Album/Disc 2/01.flac");
    let first_folder = first.parent().unwrap();
    let second_folder = second.parent().unwrap();
    let cover = second_folder.join("cover.jpg");
    std::fs::write(
        &cover,
        include_bytes!("../tests/fixtures/images/baseline.jpg"),
    )
    .unwrap();
    let roots = std::slice::from_ref(&sandbox.0);
    let (previous, _) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    assert_eq!(previous.releases.len(), 1);
    assert_eq!(
        previous.releases[0].cover_path.as_deref().map(Path::new),
        Some(cover.as_path())
    );

    std::fs::remove_file(&cover).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![first_folder.to_path_buf()],
        ..Default::default()
    };
    let (without, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(
        report
            .changed_paths
            .iter()
            .map(Path::new)
            .collect::<Vec<_>>(),
        [first.as_path(), second.as_path()]
    );
    assert!(without.releases[0].cover_path.is_none());

    let replacement = second_folder.join("front.jpg");
    std::fs::write(
        &replacement,
        include_bytes!("../tests/fixtures/images/baseline.jpg"),
    )
    .unwrap();
    let (with_replacement, _) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_eq!(
        with_replacement.releases[0]
            .cover_path
            .as_deref()
            .map(Path::new),
        Some(replacement.as_path())
    );

    // When the cover belongs to the unavailable disc, preserve that evidence.
    std::fs::remove_file(&replacement).unwrap();
    let offline_cover = first_folder.join("cover.jpg");
    std::fs::write(
        &offline_cover,
        include_bytes!("../tests/fixtures/images/baseline.jpg"),
    )
    .unwrap();
    let (mounted, _) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    std::fs::remove_file(&offline_cover).unwrap();
    let (offline, report) = scan(roots, Some(&mounted), &options, |_| {}).unwrap();
    assert!(report.changed_paths.is_empty());
    assert_eq!(
        offline.releases[0].cover_path.as_deref().map(Path::new),
        Some(offline_cover.as_path())
    );
}

#[test]
fn new_native_audio_sources_scan_and_reuse_without_extracting_or_modifying_audio() {
    let sandbox = Sandbox::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures");
    for (source, target) in [
        ("ogg-flac/stereo32.oga", "correlated.oga"),
        ("dst/stereo256.dff", "compressed.dff"),
        ("sacd/dst-stereo.iso", "album.iso"),
    ] {
        std::fs::copy(root.join(source), sandbox.0.join(target)).unwrap();
    }
    let (catalog, report) = scan(
        std::slice::from_ref(&sandbox.0),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.found, 3);
    assert!(report.failures.is_empty());
    assert_eq!(catalog.files.len(), 3);
    for file in &catalog.files {
        let path = std::path::Path::new(&file.path);
        let before = std::fs::read(path).unwrap();
        let mut decoder = crate::playback::decoder::FileDecoder::open_native(path).unwrap();
        let channels = file.properties.channels.unwrap() as usize;
        let mut buffer = vec![0.0; 1024 * channels];
        let mut frames = 0;
        loop {
            let count = decoder.read_frames(&mut buffer).unwrap();
            if count == 0 {
                break;
            }
            frames += count;
        }
        assert!(frames > 0);
        assert_eq!(std::fs::read(path).unwrap(), before);
        if file.properties.container == "sacd" {
            assert_eq!(frames, 7056);
            assert_eq!(file.properties.duration_ms, Some(80));
        }
    }
    let (next, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&catalog),
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(report.reused, 3);
    assert_eq!(next.files.len(), 3);
    assert_eq!(
        std::fs::read_dir(&sandbox.0).unwrap().count(),
        3,
        "reading never extracts music"
    );
}

use crate::vorbis_test_fixtures as vorbis_chain_fixtures;
#[test]
fn legacy_vorbis_metadata_is_refreshed_once_even_when_image_bytes_are_unchanged() {
    let sandbox = Sandbox::new();
    let first = vorbis_chain_fixtures::original();
    let second = vorbis_chain_fixtures::serial(&first, 0x76543210);
    let path = sandbox.0.join("chain.ogg");
    let original = [first, second].concat();
    std::fs::write(&path, &original).unwrap();
    let options = ScanOptions::default();
    let (mut old, _) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
    assert_eq!(old.files[0].properties.duration_ms, Some(2000));
    old.files[0].properties.duration_ms = Some(1000);
    old.file_metadata_revisions.clear();
    old.files[0].integrity = Some(model::IntegrityRecord {
        verdict: crate::audit::integrity::Verdict::Intact,
        method: "ogg-page-crc".into(),
        checked_at: 1,
    });
    old.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "legacy-short-programme".into(),
        seconds: 1,
    });
    let (fresh, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&old),
        &options,
        |_| {},
    )
    .unwrap();
    assert_eq!(fresh.files[0].properties.duration_ms, Some(2000));
    assert_eq!(report.read, 1);
    assert_eq!(fresh.files[0].integrity, old.files[0].integrity);
    assert!(
        fresh.files[0].fingerprint.is_none(),
        "a newly extended programme cannot retain a prefix fingerprint"
    );
    let (cached, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&fresh),
        &options,
        |_| {},
    )
    .unwrap();
    assert_eq!(report.reused, 1);
    let mut cached = crate::store::from_json(&crate::store::to_json(&cached)).unwrap();
    cached.file_metadata_revisions.clear();
    cached.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "complete-programme".into(),
        seconds: 2,
    });
    let (refreshed, _) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&cached),
        &options,
        |_| {},
    )
    .unwrap();
    assert_eq!(refreshed.files[0].fingerprint, cached.files[0].fingerprint);
    let forced = ScanOptions {
        force_read: true,
        ..Default::default()
    };
    let (forced, _) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&refreshed),
        &forced,
        |_| {},
    )
    .unwrap();
    assert!(forced.files[0].fingerprint.is_none());
    assert!(forced.files[0].integrity.is_none());
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn m0_audit_incremental_scan_refreshes_legacy_mpeg_metadata_without_discarding_unchanged_evidence()
{
    let mut failures = Vec::new();
    for changed_duration in [false, true] {
        let sandbox = Sandbox::new();
        let path = sandbox.0.join("track.mp3");
        let bytes = include_bytes!("../tests/fixtures/track.mp3");
        std::fs::write(&path, bytes).unwrap();
        let options = ScanOptions::default();
        let (mut old, _) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
        assert_eq!(old.files.len(), 1);
        assert_eq!(old.files[0].properties.container, "mp3");
        let expected_duration = old.files[0].properties.duration_ms;
        assert!(expected_duration.is_some_and(|ms| ms > 0));
        let expected_tags = old.files[0].tags.clone();
        if changed_duration {
            old.files[0].properties.duration_ms = expected_duration.map(|ms| ms + 5_000);
        }
        old.files[0]
            .tags
            .insert("encoder_delay".into(), vec!["4095".into()]);
        old.files[0]
            .tags
            .insert("encoder_padding".into(), vec!["4094".into()]);
        old.file_metadata_revisions
            .insert(old.files[0].path.clone(), 1);
        old.files[0].integrity = Some(model::IntegrityRecord {
            verdict: crate::audit::integrity::Verdict::Intact,
            method: "mpeg-frame-crc".into(),
            checked_at: 1,
        });
        old.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
            data: "unchanged-source-fingerprint".into(),
            seconds: 1,
        });
        let conclusions = crate::conclusions::Conclusions::from_catalog(&old);
        let mut old = crate::store::from_json(&crate::store::to_json(&old)).unwrap();
        conclusions.attach(&mut old);
        assert!(old.files[0].integrity.is_some());
        assert!(old.files[0].fingerprint.is_some());
        let (fresh, report) = scan(
            std::slice::from_ref(&sandbox.0),
            Some(&old),
            &options,
            |_| {},
        )
        .unwrap();
        assert!(report.failures.is_empty());
        assert_eq!(fresh.files.len(), 1);
        if report.read != 1 || report.reused != 0 {
            failures.push(format!(
                "duration_changed={changed_duration}: read={} reused={}",
                report.read, report.reused
            ));
        }
        if fresh.files[0].properties.duration_ms != expected_duration
            || fresh.files[0].tags != expected_tags
        {
            failures.push(format!(
                "duration_changed={changed_duration}: legacy duration or gapless fields survived"
            ));
        }
        if fresh.files[0].integrity != old.files[0].integrity {
            failures.push(format!(
                "duration_changed={changed_duration}: unchanged physical integrity was discarded"
            ));
        }
        let expected_fingerprint = old.files[0]
            .fingerprint
            .as_ref()
            .filter(|_| !changed_duration);
        if fresh.files[0].fingerprint.as_ref() != expected_fingerprint {
            failures.push(format!(
                "duration_changed={changed_duration}: fingerprint did not follow programme duration"
            ));
        }
        let (cached, report) = scan(
            std::slice::from_ref(&sandbox.0),
            Some(&fresh),
            &options,
            |_| {},
        )
        .unwrap();
        assert!(report.failures.is_empty());
        if report.read != 0 || report.reused != 1 {
            failures.push(format!(
                "duration_changed={changed_duration}: corrected metadata was not reused"
            ));
        }
        assert_eq!(cached.files[0].tags, fresh.files[0].tags);
        assert_eq!(cached.files[0].properties, fresh.files[0].properties);
        assert_eq!(cached.files[0].integrity, fresh.files[0].integrity);
        assert_eq!(cached.files[0].fingerprint, fresh.files[0].fingerprint);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    // Vorbis revision 1 is already current: a MPEG-only upgrade must not force
    // another chain inspection or discard unrelated unchanged-byte evidence.
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("track.ogg");
    let bytes = vorbis_chain_fixtures::original();
    std::fs::write(&path, &bytes).unwrap();
    let options = ScanOptions::default();
    let (mut old, _) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
    old.file_metadata_revisions
        .insert(old.files[0].path.clone(), 1);
    let (fresh, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&old),
        &options,
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty());
    if report.read != 0 || report.reused != 1 {
        failures.push("current Vorbis revision 1 was unnecessarily reread".into());
    }
    assert_eq!(fresh.files[0].properties, old.files[0].properties);
    assert_eq!(fresh.files[0].tags, old.files[0].tags);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn incremental_scan_imports_the_standard_id3_mood_frame_from_existing_mp3s() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("tagged.mp3");
    let programme = include_bytes!("../tests/fixtures/track.mp3");
    let previous_tag_len = programme[6..10]
        .iter()
        .fold(0_usize, |size, &byte| (size << 7) | usize::from(byte));
    let mood = b"\x03Calme\0Triste";
    let mut bytes = vec![b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, (mood.len() + 10) as u8];
    bytes.extend(b"TMOO");
    bytes.extend((mood.len() as u32).to_be_bytes());
    bytes.extend([0, 0]);
    bytes.extend(mood);
    bytes.extend(&programme[10 + previous_tag_len..]);
    std::fs::write(&path, &bytes).unwrap();

    let options = ScanOptions::default();
    let roots = std::slice::from_ref(&sandbox.0);
    let (mut old, _) = scan(roots, None, &options, |_| {}).unwrap();
    old.files[0].tags.remove("mood");
    old.file_metadata_revisions
        .insert(old.files[0].path.clone(), 5);

    let (fresh, report) = scan(roots, Some(&old), &options, |_| {}).unwrap();
    assert_eq!((report.read, report.reused), (1, 0));
    assert_eq!(fresh.files[0].tags["mood"], ["Calme", "Triste"]);
    assert_eq!(fresh.files[0].properties, old.files[0].properties);
    let (_, second) = scan(roots, Some(&fresh), &options, |_| {}).unwrap();
    assert_eq!((second.read, second.reused), (0, 1));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn incremental_scan_refreshes_an_old_aac_guess_without_rewriting_the_file() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("no-audio-description.mp4");
    let bytes = b"\0\0\0\x10ftypM4A \0\0\0\0\0\0\0\x08moov";
    std::fs::write(&path, bytes).unwrap();
    let roots = std::slice::from_ref(&sandbox.0);
    let options = ScanOptions::default();
    let (mut old, _) = scan(roots, None, &options, |_| {}).unwrap();
    let file = &mut old.files[0];
    assert_eq!(file.properties.container, "mp4");
    file.properties.codec = "aac".into();
    old.file_metadata_revisions.insert(file.path.clone(), 6);

    let (current, report) = scan(roots, Some(&old), &options, |_| {}).unwrap();
    assert!(report.failures.is_empty());
    assert_eq!((report.read, report.reused), (1, 0));
    assert_eq!(report.changed_paths, [path.to_str().unwrap()]);
    assert!(current.files[0].properties.codec.is_empty());
    assert_eq!(current.files[0].properties.known_losslessness(), None);

    let (_, cached) = scan(roots, Some(&current), &options, |_| {}).unwrap();
    assert_eq!((cached.read, cached.reused), (0, 1));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn incremental_scan_recovers_integer_pcm_properties_from_aifc_twos() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("integer.aifc");
    let mut body = b"AIFCFVER\0\0\0\x04\xa2\x80\x51\x40COMM\0\0\0\x17".to_vec();
    body.extend(1u16.to_be_bytes());
    body.extend(441u32.to_be_bytes());
    body.extend(16u16.to_be_bytes());
    body.extend([0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]); // 44.1 kHz
    body.extend(b"twos\0\0"); // codec, empty Pascal description and odd chunk padding
    body.extend(b"SSND");
    body.extend((8 + 441 * 2u32).to_be_bytes());
    body.extend([0; 8 + 441 * 2]);
    let mut bytes = b"FORM".to_vec();
    bytes.extend((body.len() as u32).to_be_bytes());
    bytes.extend(body);
    std::fs::write(&path, &bytes).unwrap();

    let roots = std::slice::from_ref(&sandbox.0);
    let options = ScanOptions::default();
    let (mut previous, _) = scan(roots, None, &options, |_| {}).unwrap();
    let file = &mut previous.files[0];
    file.properties.codec = "twos".into();
    file.properties.lossless = false;
    file.properties.bit_depth = None;
    file.properties.duration_ms = None;
    file.properties.bitrate_kbps = None;
    previous
        .file_metadata_revisions
        .insert(file.path.clone(), 9);

    let (current, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert!(report.failures.is_empty());
    assert_eq!((report.read, report.reused), (1, 0));
    assert_eq!(report.changed_paths, [current.files[0].path.clone()]);
    let properties = &current.files[0].properties;
    assert_eq!(properties.codec, "pcm");
    assert_eq!(properties.known_losslessness(), Some(true));
    assert_eq!(properties.sample_rate, Some(44_100));
    assert_eq!(properties.bit_depth, Some(16));
    assert_eq!(properties.duration_ms, Some(10));
    assert_eq!(properties.bitrate_kbps, Some(705));
    let (_, cached) = scan(roots, Some(&current), &options, |_| {}).unwrap();
    assert_eq!((cached.read, cached.reused), (0, 1));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn incremental_scan_removes_binary_matroska_values_from_text_tags() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("track.mka");
    let mut bytes =
        include_bytes!("../../aede-audio/tests/fixtures/format-parity/stereo-flac.mka").to_vec();
    let artist = b"ARTIST\x44\x87\x8cAede fixture";
    let at = bytes
        .windows(artist.len())
        .position(|w| w == artist)
        .unwrap();
    // Replace TagString with the same-size TagBinary and void the old checksum.
    bytes[at + b"ARTIST\x44".len()] = 0x85;
    let tags = b"\x12\x54\xc3\x67\x40\x99\xbf\x84";
    let at = bytes.windows(tags.len()).position(|w| w == tags).unwrap();
    bytes[at + 6] = 0xec;
    std::fs::write(&path, &bytes).unwrap();

    let roots = std::slice::from_ref(&sandbox.0);
    let options = ScanOptions::default();
    let (mut old, _) = scan(roots, None, &options, |_| {}).unwrap();
    let file = &mut old.files[0];
    file.tags.insert(
        "artist".into(),
        vec![r"\0x41\0x65\0x64\0x65\0x20\0x66\0x69\0x78\0x74\0x75\0x72\0x65".into()],
    );
    old.file_metadata_revisions.insert(file.path.clone(), 7);

    let (current, report) = scan(roots, Some(&old), &options, |_| {}).unwrap();
    assert!(report.failures.is_empty());
    assert_eq!((report.read, report.reused), (1, 0));
    assert!(!current.files[0].tags.contains_key("artist"));
    assert_eq!(current.files[0].tags["title"], ["Format reference"]);
    assert_eq!(current.files[0].properties, old.files[0].properties);

    let (_, cached) = scan(roots, Some(&current), &options, |_| {}).unwrap();
    assert_eq!((cached.read, cached.reused), (0, 1));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn incremental_scan_prefers_the_matroska_title_tag_to_the_segment_title() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("track.mka");
    let mut bytes =
        include_bytes!("../../aede-audio/tests/fixtures/format-parity/stereo-flac.mka").to_vec();
    let old_tag = b"\x45\xa3\x86ARTIST\x44\x87\x8cAede fixture";
    let new_tag = b"\x45\xa3\x85TITLE\x44\x87\x8dTrack example";
    let at = bytes
        .windows(old_tag.len())
        .position(|w| w == old_tag)
        .unwrap();
    bytes[at..at + old_tag.len()].copy_from_slice(new_tag);
    let tags = b"\x12\x54\xc3\x67\x40\x99\xbf\x84";
    let at = bytes.windows(tags.len()).position(|w| w == tags).unwrap();
    bytes[at + 6] = 0xec; // Void the checksum of the modified Tags element.
    std::fs::write(&path, &bytes).unwrap();

    assert_eq!(
        crate::tag_edit::read(&path.canonicalize().unwrap())
            .unwrap()
            .fields["title"],
        ["Track example"]
    );
    let roots = std::slice::from_ref(&sandbox.0);
    let options = ScanOptions::default();
    let (mut previous, _) = scan(roots, None, &options, |_| {}).unwrap();
    let old_file = &mut previous.files[0];
    old_file.tags.insert(
        "title".into(),
        vec!["Format reference".into(), "Track example".into()],
    );
    previous.tracks[0].title = "Format reference".into();
    let path_key = old_file.path.clone();
    previous.file_metadata_revisions.insert(path_key.clone(), 8);

    let (catalog, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert!(report.failures.is_empty());
    assert_eq!((report.read, report.reused), (1, 0));
    assert_eq!(catalog.tracks[0].title, "Track example");
    assert_eq!(catalog.files[0].tags["title"], ["Track example"]);
    assert_eq!(report.changed_paths, [path_key]);
    let (_, cached) = scan(roots, Some(&catalog), &options, |_| {}).unwrap();
    assert_eq!((cached.read, cached.reused), (0, 1));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn incremental_scan_ignores_blank_retained_titles_without_losing_valid_alternatives() {
    let sandbox = Sandbox::new();
    let untitled = sandbox.track("01 - Intro.flac");
    let tagged = sandbox.track("02 - Outro.flac");
    let roots = std::slice::from_ref(&sandbox.0);
    let options = ScanOptions::default();
    let (mut previous, _) = scan(roots, None, &options, |_| {}).unwrap();
    for (file, title, album) in [
        (&untitled, vec![" \0\t".into()], vec![" ".into()]),
        (
            &tagged,
            vec![" \t".into(), "!!!".into()],
            vec!["".into(), "Actual album".into()],
        ),
    ] {
        let cached = previous
            .files
            .iter_mut()
            .find(|f| Path::new(&f.path) == file.as_path())
            .unwrap();
        cached.tags.insert("title".into(), title);
        cached.tags.insert("album".into(), album);
    }
    let (catalog, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert!(report.failures.is_empty());
    assert_eq!(report.reused, 2);
    let [first, second] = catalog.tracks.as_slice() else {
        panic!("expected two tracks")
    };
    assert_eq!(first.title, "Intro");
    assert_eq!(first.release_id, None);
    assert_eq!(second.title, "!!!");
    assert_eq!(catalog.releases.len(), 1);
    assert_eq!(catalog.releases[0].title, "Actual album");
    assert_eq!(catalog.files[0].tags, previous.files[0].tags);
    assert_eq!(catalog.files[1].tags, previous.files[1].tags);
    let issues = crate::doctor::diagnose(&catalog, &Default::default());
    let missing: Vec<_> = issues
        .iter()
        .filter(|issue| issue.kind == crate::doctor::IssueKind::MissingTitle)
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].files, [untitled.to_str().unwrap()]);
}

#[test]
fn m0_audit_incremental_scan_refreshes_legacy_mp4_metadata_without_discarding_unchanged_evidence() {
    let mut failures = Vec::new();
    for changed_duration in [false, true] {
        let sandbox = Sandbox::new();
        let path = sandbox.0.join("track.m4a");
        let bytes = include_bytes!("../tests/fixtures/track.m4a");
        std::fs::write(&path, bytes).unwrap();
        let options = ScanOptions::default();
        let (mut old, _) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
        assert_eq!(old.files.len(), 1);
        assert_eq!(old.files[0].properties.container, "mp4");
        let expected_properties = old.files[0].properties.clone();
        let expected_duration = expected_properties.duration_ms;
        assert!(expected_duration.is_some_and(|ms| ms > 0));
        let expected_tags = old.files[0].tags.clone();
        if changed_duration {
            old.files[0].properties.duration_ms = expected_duration.map(|ms| ms + 5_000);
        }
        old.files[0].properties.sample_rate = Some(1);
        old.files[0].properties.channels = Some(3);
        old.files[0].properties.bit_depth = Some(16);
        old.file_metadata_revisions
            .insert(old.files[0].path.clone(), 4);
        old.files[0].integrity = Some(model::IntegrityRecord {
            verdict: crate::audit::integrity::Verdict::Intact,
            method: "original-file-check".into(),
            checked_at: 1,
        });
        old.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
            data: "unchanged-source-fingerprint".into(),
            seconds: 1,
        });
        let conclusions = crate::conclusions::Conclusions::from_catalog(&old);
        let mut old = crate::store::from_json(&crate::store::to_json(&old)).unwrap();
        conclusions.attach(&mut old);
        assert!(old.files[0].integrity.is_some());
        assert!(old.files[0].fingerprint.is_some());
        let (fresh, report) = scan(
            std::slice::from_ref(&sandbox.0),
            Some(&old),
            &options,
            |_| {},
        )
        .unwrap();
        assert!(report.failures.is_empty());
        assert_eq!(fresh.files.len(), 1);
        assert_eq!(report.changed_paths, vec![old.files[0].path.clone()]);
        if report.read != 1 || report.reused != 0 {
            failures.push(format!(
                "duration_changed={changed_duration}: read={} reused={}",
                report.read, report.reused
            ));
        }
        if fresh.files[0].properties != expected_properties || fresh.files[0].tags != expected_tags
        {
            failures.push(format!(
                "duration_changed={changed_duration}: legacy duration or sound-description properties survived"
            ));
        }
        if fresh.files[0].integrity != old.files[0].integrity {
            failures.push(format!(
                "duration_changed={changed_duration}: unchanged physical integrity was discarded"
            ));
        }
        let expected_fingerprint = old.files[0]
            .fingerprint
            .as_ref()
            .filter(|_| !changed_duration);
        if fresh.files[0].fingerprint.as_ref() != expected_fingerprint {
            failures.push(format!(
                "duration_changed={changed_duration}: fingerprint did not follow programme duration"
            ));
        }
        let (cached, report) = scan(
            std::slice::from_ref(&sandbox.0),
            Some(&fresh),
            &options,
            |_| {},
        )
        .unwrap();
        assert!(report.failures.is_empty());
        assert!(report.changed_paths.is_empty());
        if report.read != 0 || report.reused != 1 {
            failures.push(format!(
                "duration_changed={changed_duration}: corrected metadata was not reused"
            ));
        }
        assert_eq!(cached.files[0].tags, fresh.files[0].tags);
        assert_eq!(cached.files[0].properties, fresh.files[0].properties);
        assert_eq!(cached.files[0].integrity, fresh.files[0].integrity);
        assert_eq!(cached.files[0].fingerprint, fresh.files[0].fingerprint);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    // MPEG revision 6 and Vorbis revision 1 already satisfy their own reader
    // thresholds. A MP4-only refresh must not reread either format.
    let sandbox = Sandbox::new();
    let mp3 = include_bytes!("../tests/fixtures/track.mp3").to_vec();
    let ogg = vorbis_chain_fixtures::original();
    for (name, bytes) in [("current.mp3", &mp3), ("current.ogg", &ogg)] {
        std::fs::write(sandbox.0.join(name), bytes).unwrap();
    }
    let options = ScanOptions::default();
    let (mut old, _) = scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
    assert_eq!(old.files.len(), 2);
    for file in &old.files {
        let revision = match file.properties.codec.as_str() {
            "mp3" => 6,
            "vorbis" => 1,
            codec => panic!("unexpected control codec {codec}"),
        };
        old.file_metadata_revisions
            .insert(file.path.clone(), revision);
    }
    let (fresh, report) = scan(
        std::slice::from_ref(&sandbox.0),
        Some(&old),
        &options,
        |_| {},
    )
    .unwrap();
    assert!(report.failures.is_empty());
    if report.read != 0 || report.reused != 2 {
        failures.push("current MPEG/Vorbis metadata was unnecessarily reread".into());
    }
    for (fresh, old) in fresh.files.iter().zip(&old.files) {
        assert_eq!(fresh.properties, old.properties);
        assert_eq!(fresh.tags, old.tags);
    }
    assert_eq!(fresh.file_metadata_revisions, old.file_metadata_revisions);
    for (name, bytes) in [("current.mp3", &mp3), ("current.ogg", &ogg)] {
        assert_eq!(std::fs::read(sandbox.0.join(name)).unwrap(), *bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_incremental_scan_refreshes_reader_revisions_inside_images_without_borrowing_physical_duration()
 {
    fn directory_record(image: &[u8], block: usize, name: &[u8]) -> usize {
        let mut at = block * 2048;
        let end = at + 2048;
        while at < end && image[at] != 0 {
            let length = usize::from(image[at]);
            assert!(at + length <= end);
            let count = usize::from(image[at + 32]);
            if &image[at + 33..at + 33 + count] == name {
                return at;
            }
            at += length;
        }
        panic!("fixture directory member is missing");
    }
    fn image_with_member(payload: &[u8]) -> Vec<u8> {
        // Reuse the independently generated ISO corpus and the directory-record
        // mutation used by its generator. The existing volume ends in zeroes.
        let mut image = include_bytes!("../tests/data-images/iso9660.iso").to_vec();
        let root = u32::from_le_bytes(image[16 * 2048 + 158..16 * 2048 + 162].try_into().unwrap());
        let album = directory_record(&image, root as usize, b"ALBUM");
        let block = u32::from_le_bytes(image[album + 2..album + 6].try_into().unwrap());
        let member = directory_record(&image, block as usize, b"01 FIRST.FLAC");
        let destination = image.len() - payload.len().div_ceil(2048) * 2048;
        assert!(image[destination..].iter().all(|byte| *byte == 0));
        image[destination..destination + payload.len()].copy_from_slice(payload);
        let block = (destination / 2048) as u32;
        let length = payload.len() as u32;
        image[member + 2..member + 6].copy_from_slice(&block.to_le_bytes());
        image[member + 6..member + 10].copy_from_slice(&block.to_be_bytes());
        image[member + 10..member + 14].copy_from_slice(&length.to_le_bytes());
        image[member + 14..member + 18].copy_from_slice(&length.to_be_bytes());
        // A misleading suffix is deliberate: native metadata dispatch follows
        // the actual encoded signature, including inside the image.
        image
    }
    type MemberFacts = (
        String,
        u64,
        tags::AudioProperties,
        BTreeMap<String, Vec<String>>,
    );
    fn member_facts(file: &model::AudioFile) -> Vec<MemberFacts> {
        file.data_image
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .map(|member| {
                (
                    member.path.clone(),
                    member.size,
                    member.tags.properties.clone(),
                    member.tags.fields.clone(),
                )
            })
            .collect()
    }
    let mut failures = Vec::new();
    for (container, codec, historical_revision, payload) in [
        (
            "mp4",
            "aac",
            2,
            include_bytes!("../tests/fixtures/aac96.m4a.bin").as_slice(),
        ),
        (
            "mp3",
            "mp3",
            1,
            include_bytes!("../tests/fixtures/track.mp3").as_slice(),
        ),
    ] {
        for changed_duration in [false, true] {
            let sandbox = Sandbox::new();
            let path = sandbox.0.join("album.iso");
            let bytes = image_with_member(payload);
            std::fs::write(&path, &bytes).unwrap();
            let options = ScanOptions::default();
            let (mut old, _) =
                scan(std::slice::from_ref(&sandbox.0), None, &options, |_| {}).unwrap();
            assert_eq!(old.files.len(), 1);
            assert_eq!(old.tracks.len(), 2);
            assert_eq!(old.files[0].properties.container, "iso");
            assert_eq!(old.files[0].properties.duration_ms, None);
            let expected = member_facts(&old.files[0]);
            let member = old.files[0]
                .data_image
                .as_mut()
                .unwrap()
                .entries
                .iter_mut()
                .find(|member| member.tags.properties.container == container)
                .unwrap();
            assert_eq!(member.tags.properties.codec, codec);
            assert!(member.tags.properties.duration_ms.is_some_and(|ms| ms > 0));
            member.tags.properties.sample_rate = Some(1);
            member.tags.properties.channels = Some(3);
            if changed_duration {
                member.tags.properties.duration_ms =
                    member.tags.properties.duration_ms.map(|ms| ms + 5_000);
            }
            if codec == "mp3" {
                member
                    .tags
                    .fields
                    .insert("encoder_delay".into(), vec!["4095".into()]);
                member
                    .tags
                    .fields
                    .insert("encoder_padding".into(), vec!["4094".into()]);
            }
            // A legacy cache must remain internally consistent before loading:
            // each placement carries the same old duration as its member.
            let member_path = member.path.clone();
            let member_duration = member.tags.properties.duration_ms;
            for track in &mut old.tracks {
                if track.image_member.as_deref() == Some(member_path.as_str()) {
                    track.duration_ms = member_duration;
                }
            }
            old.file_metadata_revisions
                .insert(old.files[0].path.clone(), historical_revision);
            old.files[0].integrity = Some(model::IntegrityRecord {
                verdict: crate::audit::integrity::Verdict::Intact,
                method: "original-image-check".into(),
                checked_at: 1,
            });
            old.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
                data: "retained-physical-image-fingerprint".into(),
                seconds: 1,
            });
            let conclusions = crate::conclusions::Conclusions::from_catalog(&old);
            let mut old = crate::store::from_json(&crate::store::to_json(&old)).unwrap();
            conclusions.attach(&mut old);
            assert!(old.files[0].integrity.is_some());
            assert!(old.files[0].fingerprint.is_some());
            let (fresh, report) = scan(
                std::slice::from_ref(&sandbox.0),
                Some(&old),
                &options,
                |_| {},
            )
            .unwrap();
            assert!(report.failures.is_empty(), "{:?}", report.failures);
            assert_eq!(fresh.files.len(), 1);
            assert_eq!(fresh.tracks.len(), 2);
            if report.read != 1 || report.reused != 0 || member_facts(&fresh.files[0]) != expected {
                failures.push(format!("{container} duration_changed={changed_duration}: read={} reused={} or stale member facts", report.read, report.reused));
            }
            assert_eq!(fresh.files[0].properties.duration_ms, None);
            if fresh.files[0].integrity != old.files[0].integrity {
                failures.push(format!(
                    "{container}: unchanged image integrity was discarded"
                ));
            }
            let expected_fingerprint = old.files[0]
                .fingerprint
                .as_ref()
                .filter(|_| !changed_duration);
            if fresh.files[0].fingerprint.as_ref() != expected_fingerprint {
                failures.push(format!("{container} duration_changed={changed_duration}: fingerprint followed physical None rather than member programme"));
            }
            let (cached, report) = scan(
                std::slice::from_ref(&sandbox.0),
                Some(&fresh),
                &options,
                |_| {},
            )
            .unwrap();
            assert!(report.failures.is_empty());
            if report.read != 0 || report.reused != 1 {
                failures.push(format!(
                    "{container}: current member metadata was not reused"
                ));
            }
            assert_eq!(
                member_facts(&cached.files[0]),
                member_facts(&fresh.files[0])
            );
            assert_eq!(cached.files[0].integrity, fresh.files[0].integrity);
            assert_eq!(cached.files[0].fingerprint, fresh.files[0].fingerprint);
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
