use super::*;
#[path = "rip_eac_test_support.rs"]
mod fixtures;

#[cfg(unix)]
#[test]
fn log_discovery_counts_distinct_journals_when_album_folders_are_aliased() {
    let (directory, mut source, _) = fixtures::reference_fixture("log-alias-count");
    let alias = directory.join("alternate-path");
    std::os::unix::fs::symlink(&directory, &alias).unwrap();
    source.folders.insert(alias);
    for index in 1..8 {
        fs::copy(
            directory.join("rip.log"),
            directory.join(format!("rip-{index}.log")),
        )
        .unwrap();
    }

    let report = source.inspect(&directory).unwrap();
    assert_eq!(report.logs.len(), 8);
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(unix)]
#[test]
fn a_rip_log_prefers_its_physical_disc_folder_when_the_track_uses_an_alias() {
    let (directory, mut source, wav) = fixtures::reference_fixture("log-alias-adjacency");
    let alias = directory.join("alternate-path");
    std::os::unix::fs::symlink(&directory, &alias).unwrap();
    source.files[0].1 = alias.join("track.wav");
    let second = directory.join("disc-2");
    fs::create_dir(&second).unwrap();
    let other = second.join("track.wav");
    fs::write(&other, wav).unwrap();
    source.folders.insert(second);
    source.files.push(("track:other-disc".into(), other, false));

    let report = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert_eq!(
        report.logs[0].checks[0].id.as_deref(),
        Some("track:fictional")
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn verification_preserves_the_previous_report_when_a_journal_is_added_during_the_run() {
    let (directory, source, _) = fixtures::reference_fixture("log-added");
    source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    let cache = source.cache(&directory);
    let original = fs::read(&cache).unwrap();
    let references = crate::integrity_store::path(&directory);
    let original_references = fs::read(&references).unwrap();
    let added = directory.join("new-rip.log");
    let check = source.verify(&directory, &|| false, &mut |_, _| {
        if !added.exists() {
            fs::copy(directory.join("rip.log"), &added).unwrap();
        }
    });

    let error = check.unwrap_err();
    assert!(error.contains("source changed"), "{error}");
    assert_eq!(fs::read(&cache).unwrap(), original);
    assert_eq!(fs::read(&references).unwrap(), original_references);
    let next = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(next.current);
    assert_eq!(next.logs.len(), 2);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn cached_inspection_retains_the_verified_disc_coverage() {
    let (directory, source, _) = fixtures::reference_fixture("cached-coverage");
    let checked = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(!checked.logs[0].coverage.is_empty());
    let cached = source.inspect(&directory).unwrap();
    assert!(cached.current);
    assert_eq!(
        serde_json::to_value(&cached.logs[0].coverage).unwrap(),
        serde_json::to_value(&checked.logs[0].coverage).unwrap()
    );
    fs::remove_dir_all(directory).unwrap();
}
#[test]
fn eac_checks_exclude_global_integrity_work_and_restoration_in_both_directions() {
    let (directory, source, _) = fixtures::reference_fixture("work-lock");
    let work =
        crate::store_lock::StoreLock::try_acquire(&directory.join(".integrity-work")).unwrap();
    assert!(
        source
            .verify(&directory, &|| false, &mut |_, _| {})
            .is_err()
    );
    assert!(!source.cache(&directory).exists());
    drop(work);
    let archive = crate::backup::capture(&directory);
    let mut observed = false;
    source
        .verify(&directory, &|| false, &mut |_, _| {
            observed = true;
            assert!(
                crate::integrity_run::check(
                    &Catalog::default(),
                    &directory,
                    crate::integrity_run::Mode::All,
                    false,
                    &|| false,
                    &mut |_, _| {}
                )
                .is_err()
            );
            assert!(crate::backup::restore_to(&archive, &directory).is_err());
        })
        .unwrap();
    assert!(observed);
    assert!(source.inspect(&directory).unwrap().current);
    fs::remove_dir_all(directory).unwrap();
}
#[test]
fn first_rip_hash_is_not_verified_and_reference_survives_cache_eviction() {
    let (directory, source, mut wav) = fixtures::reference_fixture("retained");
    let path = directory.join("track.wav");
    let first = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(matches!(
        first.logs[0].checks[0].baseline,
        eac::Status::Unknown
    ));
    let reference = first.logs[0].checks[0].reference_digest.clone().unwrap();
    fs::remove_dir_all(directory.join("eac")).unwrap();
    // Changing metadata/extra container bytes does not authorize a replacement baseline.
    wav.extend(b"metadata change");
    fs::write(&path, &wav).unwrap();
    let next = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(matches!(
        next.logs[0].checks[0].baseline,
        eac::Status::Mismatch
    ));
    assert_eq!(
        next.logs[0].checks[0].reference_digest.as_ref(),
        Some(&reference)
    );
    fs::remove_dir_all(directory).unwrap();
}
#[test]
fn current_evidence_expires_when_any_album_file_changes_and_exclusions_do_not_remove_files() {
    let dir = std::env::temp_dir().join(format!("aede-eac-{}", crate::clock::now_nanoseconds()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("track.wav");
    fs::write(&file, b"unrelated bytes").unwrap();
    let source = Source {
        reference: "release:fictional".into(),
        folders: [dir.clone()].into(),
        files: vec![("track:fictional".into(), file.clone(), false)],
        roots: vec![dir.to_str().unwrap().into()],
        excluded: vec![],
    };
    fs::write(dir.join("application.log"), vec![b'x'; 2 * 1024 * 1024]).unwrap();
    assert!(source.inspect(&dir).unwrap().logs.is_empty());
    fs::write(dir.join("rip.log"),"Exact Audio Copy V1.8\nTrack 1\n Filename missing.wav\n Copy CRC 12345678\n Copy OK\nNo errors occurred\nEnd of status report\n").unwrap();
    assert!(
        source
            .verify(&dir, &|| false, &mut |_, _| {})
            .unwrap()
            .current
    );
    assert!(source.inspect(&dir).unwrap().current);
    fs::write(file, b"changed").unwrap();
    assert!(!source.inspect(&dir).unwrap().current);
    assert!(source.verify(&dir, &|| true, &mut |_, _| {}).is_err());
    fs::write(dir.join("bad.log"), b"Exact Audio Copy V1.8\n\0binary").unwrap();
    let report = source.inspect(&dir).unwrap();
    assert!(report.logs.iter().any(|e| e.error.is_some()));
    assert!(source.verify(&dir, &|| false, &mut |_, _| {}).is_err());
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn whole_disc_coverage_requires_exact_contiguous_toc_and_every_original_track() {
    let text = "Exact Audio Copy V1.8\nNull samples used in CRC calculations : Yes\n 1 | 0:00.00 | 0:00.01 | 0 | 0\n 2 | 0:00.01 | 0:00.01 | 1 | 1\nTrack 1\n Filename one.wav\n Copy CRC 12345678\n Copy OK\nNo errors occurred\nEnd of status report\n";
    let mut log = eac::parse(text.as_bytes()).unwrap().unwrap();
    let check = |track| eac::FileCheck {
        session: 0,
        track,
        id: Some(format!("track:{track}")),
        audio_crc: eac::Status::Match,
        actual_crc: Some("12345678".into()),
        file_digest: None,
        baseline: eac::Status::Unknown,
        reference_digest: None,
        flac_md5: None,
        reason: None,
    };
    assert_eq!(coverage(&log, &[])[0].status, "unchecked");
    let partial = coverage(&log, &[check(1)]);
    assert_eq!(partial[0].status, "partial");
    assert_eq!(partial[0].missing, vec![2]);
    let mut track = log.sessions[0].tracks[0].clone();
    track.number = 2;
    log.sessions[0].tracks.push(track);
    assert_eq!(coverage(&log, &[check(1), check(2)])[0].status, "matched");
    log.sessions[0].toc[1].start_sector = 2;
    assert_eq!(
        coverage(&log, &[check(1), check(2)])[0].status,
        "unsupported"
    );
}

#[test]
fn restored_references_supersede_old_eac_cache_without_blocking_the_next_backup() {
    let (directory, source, _) = fixtures::reference_fixture("restore");
    source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    let mut archive = crate::backup::capture(&directory);
    let mut references =
        crate::integrity_store::from_json(archive.integrity.held().unwrap()).unwrap();
    let restored_hash = "b".repeat(64);
    references
        .rip_references
        .get_mut("release:fictional")
        .unwrap()
        .get_mut("track:fictional")
        .unwrap()
        .sha256 = restored_hash.clone();
    archive.integrity =
        crate::backup::Part::Held(crate::integrity_store::to_json(&references).unwrap());
    crate::backup::restore_to(&archive, &directory).unwrap();
    let report = source.inspect(&directory).unwrap();
    assert!(
        !report.current,
        "a cache checked against the replaced reference is not current"
    );
    assert!(report.logs[0].checks.is_empty());
    let saved = crate::backup::capture(&directory);
    let stored = crate::integrity_store::from_json(
        saved
            .integrity
            .held()
            .expect("obsolete derived cache must not block backup"),
    )
    .unwrap();
    assert_eq!(
        stored.rip_references["release:fictional"]["track:fictional"].sha256,
        restored_hash
    );
    let checked = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(matches!(
        checked.logs[0].checks[0].baseline,
        eac::Status::Mismatch
    ));
    assert_eq!(
        checked.logs[0].checks[0]
            .reference_digest
            .as_ref()
            .unwrap()
            .sha256,
        restored_hash
    );
    fs::remove_dir_all(directory).unwrap();
}
#[test]
fn album_verification_reuses_the_original_global_file_reference() {
    let (directory, source, mut wav) = fixtures::reference_fixture("global");
    let path = directory.join("track.wav");
    let catalog = Catalog {
        files: vec![crate::model::AudioFile {
            id: 0,
            path: path.to_string_lossy().into_owned(),
            ..Default::default()
        }],
        roots: vec![directory.to_string_lossy().into_owned()],
        ..Default::default()
    };
    crate::integrity_run::check(
        &catalog,
        &directory,
        crate::integrity_run::Mode::All,
        false,
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    let held = crate::integrity_store::load(&directory).unwrap().unwrap();
    let original = held.files[path.to_str().unwrap()]
        .reference
        .as_ref()
        .unwrap();
    wav[44] = 1;
    fs::write(&path, &wav).unwrap();
    let report = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(matches!(
        report.logs[0].checks[0].baseline,
        eac::Status::Mismatch
    ));
    assert_eq!(
        report.logs[0].checks[0].reference_digest.as_ref(),
        Some(original)
    );
    let after = crate::integrity_store::load(&directory).unwrap().unwrap();
    assert_eq!(
        after.files[path.to_str().unwrap()].reference.as_ref(),
        Some(original)
    );
    assert_eq!(
        &after.rip_references["release:fictional"]["track:fictional"],
        original
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn references_changed_during_verification_do_not_publish_a_conflicting_baseline() {
    let (directory, source, _) = fixtures::reference_fixture("concurrent");
    let mut installed = false;
    let result = source.verify(&directory, &|| false, &mut |_, _| {
        if installed {
            return;
        }
        installed = true;
        let mut references = crate::integrity_store::Store::default();
        references.files.insert(
            directory.join("track.wav").to_string_lossy().into_owned(),
            crate::integrity_store::FileState {
                reference: Some(eac_digest::FileDigest {
                    sha256: "b".repeat(64),
                    md5: "c".repeat(32),
                    crc32: "d".repeat(8),
                }),
                reference_at: Some(1),
                last: crate::integrity_store::Observation {
                    run: 1,
                    at: 1,
                    status: "unreadable".into(),
                    digest: None,
                    bytes: None,
                    stamp: None,
                    pcm: None,
                    pcm_status: "not_requested".into(),
                    reason: None,
                },
            },
        );
        // Even a direct metadata write bypassing the work lock cannot publish conflicting evidence.
        crate::integrity_store::save(&references, &directory).unwrap();
    });
    assert!(installed);
    assert!(
        result.is_err(),
        "a changed reference set requires a fresh check"
    );
    assert!(!source.cache(&directory).exists());
    let report = source
        .verify(&directory, &|| false, &mut |_, _| {})
        .unwrap();
    assert!(matches!(
        report.logs[0].checks[0].baseline,
        eac::Status::Mismatch
    ));
    assert_eq!(
        report.logs[0].checks[0]
            .reference_digest
            .as_ref()
            .unwrap()
            .sha256,
        "b".repeat(64)
    );
    fs::remove_dir_all(directory).unwrap();
}
