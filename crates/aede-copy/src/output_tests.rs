use super::*;

#[test]
fn colon_in_copy_destination_components_is_only_admitted_on_unix_like_paths() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    assert!(validate_destination(base, Path::new("Album/disc/take.wav")).is_ok());
    for relative in ["Album/disc:one/take.wav", "Album/take:mix.wav"] {
        let result = validate_destination(base, Path::new(relative));
        if cfg!(windows) {
            let error = result.unwrap_err();
            assert!(
                error.contains("Windows copy names cannot contain a colon"),
                "{error}"
            );
        } else {
            assert!(result.is_ok(), "{result:?}");
        }
    }
}

#[test]
fn planned_staging_never_recreates_a_removed_copy_base() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("player");
    let relative = Path::new("Artist/Album/track.flac");
    std::fs::create_dir(&base).unwrap();
    validate_destination(&base, relative).unwrap();
    std::fs::remove_dir(&base).unwrap();

    assert!(TemporaryOutput::new_below(&base, relative).is_err());
    assert!(!base.exists());

    std::fs::create_dir(&base).unwrap();
    let output = TemporaryOutput::new_below(&base, relative).unwrap();
    std::fs::write(output.path(), b"complete copy").unwrap();
    output.publish().unwrap();
    assert_eq!(
        std::fs::read(base.join(relative)).unwrap(),
        b"complete copy"
    );
}

#[test]
fn copy_comparison_cannot_accept_matching_prefixes_after_a_short_read() {
    struct ShortSource<'a> {
        destination: &'a Path,
        read_prefix: bool,
    }
    impl std::io::Read for ShortSource<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.read_prefix {
                return Ok(0);
            }
            self.read_prefix = true;
            std::fs::OpenOptions::new()
                .write(true)
                .open(self.destination)?
                .set_len(1)?;
            buffer[0] = b'a';
            Ok(1)
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("destination.flac");
    std::fs::write(&destination, b"abc").unwrap();
    let source = ShortSource {
        destination: &destination,
        read_prefix: false,
    };
    assert!(!file_matches_reader(source, 3, &destination).unwrap());
}

#[test]
fn a_destination_rewritten_after_its_bytes_were_compared_is_not_verified() {
    struct ChangingSource<'a> {
        target: &'a Path,
        initial: Option<[u8; 3]>,
    }
    impl std::io::Read for ChangingSource<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if let Some(bytes) = self.initial.take() {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                return Ok(bytes.len());
            }
            use std::io::Write;
            let mut target = std::fs::OpenOptions::new().write(true).open(self.target)?;
            target.write_all(b"xyz")?;
            target.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(60))?;
            Ok(0)
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("output.flac");
    std::fs::write(&target, b"abc").unwrap();
    let source = ChangingSource {
        target: &target,
        initial: Some(*b"abc"),
    };
    let error = file_matches_reader(source, 3, &target).unwrap_err();
    assert!(error.contains("changed during comparison"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), b"xyz");
}

#[test]
fn copy_comparison_retries_interrupted_reads_before_data_and_eof() {
    struct InterruptibleSource<'a> {
        data: &'a [u8],
        interrupt: bool,
    }
    impl std::io::Read for InterruptibleSource<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            std::io::Read::read(&mut self.data, buffer)
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("output.flac");
    std::fs::write(&path, b"abc").unwrap();
    for (data, expected) in [(b"abc".as_slice(), true), (b"abd".as_slice(), false)] {
        let source = InterruptibleSource {
            data,
            interrupt: false,
        };
        assert_eq!(file_matches_reader(source, 3, &path).unwrap(), expected);
    }
    assert_eq!(std::fs::read(path).unwrap(), b"abc");
}

#[test]
fn planned_byte_comparison_checks_boundaries_lengths_and_errors_without_writing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("playlist.m3u8");
    assert!(file_matches_bytes(&path, b"").is_err());
    assert!(file_matches_bytes(directory.path(), b"").is_err());
    for length in [0, 1, 8191, 8192, 8193, 32_769] {
        let expected = vec![b'a'; length];
        std::fs::write(&path, &expected).unwrap();
        assert!(file_matches_bytes(&path, &expected).unwrap(), "{length}");
        let mut longer = expected.clone();
        longer.push(b'b');
        assert!(!file_matches_bytes(&path, &longer).unwrap());
        if !expected.is_empty() {
            assert!(!file_matches_bytes(&path, &expected[..length - 1]).unwrap());
            for position in std::collections::BTreeSet::from([0, length / 2, length - 1]) {
                let mut changed = expected.clone();
                changed[position] = b'b';
                assert!(!file_matches_bytes(&path, &changed).unwrap());
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), expected);
    }
}

#[test]
fn new_publication_preflight_leaves_existing_files_and_no_probe_behind() {
    let directory = std::env::temp_dir().join(format!(
        "aede_copy_publication_probe_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("user-file"), b"keep me").unwrap();
    validate_new_publication(&directory).unwrap();
    assert_eq!(
        std::fs::read(directory.join("user-file")).unwrap(),
        b"keep me"
    );
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn bare_relative_destinations_publish_in_the_current_folder() {
    let target = PathBuf::from(format!(
        "aede-bare-relative-{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let temporary = TemporaryOutput::new(&target).unwrap();
    std::fs::write(temporary.path(), b"complete").unwrap();
    temporary.publish().unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"complete");
    std::fs::remove_file(target).unwrap();
}

#[test]
fn an_existing_different_size_destination_requires_explicit_replacement() {
    let dir = std::env::temp_dir().join(format!("aede_copy_size_mismatch_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("source.flac");
    let target = dir.join("target.flac");
    std::fs::write(&source, b"source").unwrap();
    for bytes in [b"unrelated existing output".as_slice(), b""] {
        std::fs::write(&target, bytes).unwrap();
        let result = super::super::copy_one(&source, &target, 6, false, false);
        assert!(
            result.is_err(),
            "existing output must be retained: {result:?}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), bytes);
    }
    assert_eq!(
        super::super::copy_one(&source, &target, 6, true, true).unwrap(),
        super::super::Wrote::Copied
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn publishing_a_new_output_preserves_a_target_that_appeared_during_the_copy() {
    let dir = std::env::temp_dir().join(format!("aede_copy_publish_race_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let target = dir.join("output.flac");
    let temporary = TemporaryOutput::new(&target).unwrap();
    std::fs::write(temporary.path(), b"new copy").unwrap();
    // Reproduce the old check/rename window without process scheduling.
    std::fs::write(&target, b"another writer's complete output").unwrap();
    assert!(temporary.publish_new().is_err());
    assert_eq!(
        std::fs::read(&target).unwrap(),
        b"another writer's complete output"
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_linked_subfolder_cannot_redirect_an_output() {
    let dir = std::env::temp_dir().join(format!("aede_copy_parent_link_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let base = dir.join("out");
    let music = dir.join("music");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&music).unwrap();
    std::os::unix::fs::symlink(&music, base.join("Album")).unwrap();
    assert!(validate_destination(&base, Path::new("Album/01.flac")).is_err());
    assert!(validate_destination(&base, Path::new("../music/01.flac")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn failed_or_abandoned_output_is_removed_without_touching_the_target() {
    let dir = std::env::temp_dir().join(format!("aede_copy_abandoned_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("output.mp3");
    std::fs::write(&target, b"original").unwrap();
    let first = TemporaryOutput::new(&target).unwrap();
    let second = TemporaryOutput::new(&target).unwrap();
    assert_ne!(first.path(), second.path());
    assert_eq!(first.path().extension().unwrap(), "mp3");
    std::fs::write(first.path(), b"partial").unwrap();
    let path = first.path().to_path_buf();
    drop(first);
    drop(second);
    assert!(!path.exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn existing_content_verification_does_not_accept_same_size_different_bytes() {
    let dir = std::env::temp_dir().join(format!("aede_copy_existing_check_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.flac");
    let target = dir.join("target.flac");
    std::fs::write(&source, b"source").unwrap();
    std::fs::write(&target, b"wrong!").unwrap();
    assert!(super::super::copy_one_checked(&source, &target, 6, false, false, true).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"wrong!");
    assert_eq!(
        super::super::copy_one_checked(&source, &target, 6, true, true, true).unwrap(),
        super::super::Wrote::Copied
    );
    assert_eq!(
        super::super::copy_one_checked(&source, &target, 6, false, false, true).unwrap(),
        super::super::Wrote::Skipped
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn streaming_comparison_checks_bytes_beyond_the_first_buffer() {
    let dir = std::env::temp_dir().join(format!("aede_copy_streaming_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let left = dir.join("left");
    let right = dir.join("right");
    let mut bytes = vec![42; (1 << 20) + 3];
    std::fs::write(&left, &bytes).unwrap();
    std::fs::write(&right, &bytes).unwrap();
    assert!(files_match(&left, &right).unwrap());
    *bytes.last_mut().unwrap() = 43;
    std::fs::write(&right, &bytes).unwrap();
    assert!(!files_match(&left, &right).unwrap());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn file_comparisons_reject_directories_on_either_side_before_comparing_sizes() {
    let directory = tempfile::tempdir().unwrap();
    let left = directory.path().join("source");
    let right = directory.path().join("destination");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&left, b"copy bytes").unwrap();
    std::fs::write(&right, b"copy bytes").unwrap();
    assert!(files_match(&left, &right).unwrap());
    // Ensure the old implementation would take its length-mismatch shortcut.
    let different_length = u64::from(std::fs::metadata(&folder).unwrap().len() == 0);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&right)
        .unwrap()
        .set_len(different_length)
        .unwrap();
    assert!(!files_match(&left, &right).unwrap());
    assert!(files_match(&folder, &right).is_err());
    assert!(files_match(&right, &folder).is_err());
    assert!(file_matches_bytes(&folder, b"").is_err());
    assert_eq!(std::fs::read(left).unwrap(), b"copy bytes");
}

#[test]
fn duplicate_planned_paths_are_refused_without_touching_existing_outputs() {
    let dir = std::env::temp_dir().join(format!("aede_copy_plan_alias_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("same.flac"), b"keep me").unwrap();
    let path = Path::new("same.flac");
    assert!(validate_filesystem_names(&dir, [path, path]).is_err());
    assert_eq!(std::fs::read(dir.join("same.flac")).unwrap(), b"keep me");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn filesystem_preflight_refuses_unicode_aliases_outside_the_portable_vocabulary() {
    let dir =
        std::env::temp_dir().join(format!("aede_copy_unknown_unicode_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let composed = "Άλμπουμ";
    let decomposed = "Α\u{301}λμπουμ";
    std::fs::create_dir(dir.join(composed)).unwrap();
    let aliases = dir.join(decomposed).exists();
    std::fs::remove_dir(dir.join(composed)).unwrap();
    let files = [composed, decomposed].map(|folder| Path::new(folder).join("01.flac"));
    let outcome = validate_filesystem_names(&dir, files.iter().map(PathBuf::as_path));
    if aliases {
        assert!(
            outcome.is_err(),
            "an actual filesystem alias must be refused"
        );
    } else {
        assert!(outcome.is_ok());
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires AEDE_TEST_COPY_MOUNT and explicit disposable writes on that mount"]
fn explicit_replacement_works_on_a_requested_mount_without_changing_other_files() {
    let base =
        PathBuf::from(std::env::var_os("AEDE_TEST_COPY_MOUNT").expect("explicit test mount"));
    let probe = TemporaryOutput::new(&base.join(".aede-publication-probe")).unwrap();
    let untouched = probe.directory.join("unrelated");
    let destination = probe.directory.join("output.flac");
    std::fs::write(&untouched, b"preserved unrelated data").unwrap();
    std::fs::write(&destination, b"old disposable output").unwrap();
    let temporary = TemporaryOutput::new(&destination).unwrap();
    std::fs::write(temporary.path(), b"new complete output").unwrap();
    assert!(temporary.publish_new().is_err());
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"old disposable output"
    );
    let temporary = TemporaryOutput::new(&destination).unwrap();
    std::fs::write(temporary.path(), b"new complete output").unwrap();
    temporary.publish().unwrap();
    assert_eq!(std::fs::read(&destination).unwrap(), b"new complete output");
    assert_eq!(
        std::fs::read(&untouched).unwrap(),
        b"preserved unrelated data"
    );
    let directory = probe.directory.clone();
    drop(probe);
    assert!(!directory.exists());
}

#[test]
fn destination_validation_and_probes_never_recreate_a_missing_base() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("player");

    assert!(validate_destination(&base, Path::new("Album/01.flac")).is_err());
    assert!(validate_new_publication(&base).is_err());
    assert!(validate_filesystem_names(&base, std::iter::empty()).is_err());
    assert!(!base.exists());
}

#[cfg(unix)]
#[test]
fn a_redirected_staging_directory_is_neither_published_nor_deleted() {
    for replace in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("reader");
        let target = base.join("book");
        let other = dir.path().join("other");
        std::fs::create_dir(&base).unwrap();
        std::fs::create_dir(&other).unwrap();
        let temp = TemporaryOutput::new_below(&base, Path::new("book")).unwrap();
        std::fs::write(temp.path(), b"real").unwrap();
        let impostor = other.join(temp.directory.file_name().unwrap());
        std::fs::create_dir(&impostor).unwrap();
        std::fs::write(impostor.join("output"), b"foreign").unwrap();
        std::fs::rename(&base, dir.path().join("detached")).unwrap();
        std::os::unix::fs::symlink(&other, &base).unwrap();
        let result = if replace {
            temp.publish()
        } else {
            temp.publish_new()
        };
        assert!(result.is_err());
        assert!(!target.exists());
        assert_eq!(std::fs::read(impostor.join("output")).unwrap(), b"foreign");
    }
}

#[test]
fn creating_the_output_keeps_the_stage_valid_for_publication_and_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("edition.epub");
    let temp = TemporaryOutput::new(&target).unwrap();
    let stage = temp.directory.clone();
    std::fs::write(temp.path(), b"complete").unwrap();
    temp.check_staged().unwrap();
    temp.publish_new().unwrap();
    assert_eq!(std::fs::read(target).unwrap(), b"complete");
    assert!(!stage.exists());
}

#[cfg(any(unix, windows))]
#[test]
fn dropping_a_detached_stage_preserves_the_directory_now_using_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let temp = TemporaryOutput::new(&dir.path().join("book")).unwrap();
    let stage = temp.directory.clone();
    std::fs::rename(&stage, dir.path().join("moved")).unwrap();
    std::fs::create_dir(&stage).unwrap();
    let file = stage.join("unrelated");
    std::fs::write(&file, b"keep").unwrap();
    drop(temp);
    assert_eq!(std::fs::read(file).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn publication_refuses_a_symbolic_staged_file() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("unrelated");
    std::fs::write(&other, b"other").unwrap();
    for replace in [false, true] {
        let target = dir.path().join("book");
        if replace {
            std::fs::write(&target, b"previous").unwrap();
        }
        let temp = TemporaryOutput::new(&target).unwrap();
        std::os::unix::fs::symlink(&other, temp.path()).unwrap();
        let result = if replace {
            temp.publish()
        } else {
            temp.publish_new()
        };
        assert!(result.is_err());
        if replace {
            assert_eq!(std::fs::read(&target).unwrap(), b"previous");
        } else {
            assert!(!target.exists());
        }
    }
}
