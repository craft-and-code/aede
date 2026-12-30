use super::*;

#[test]
fn catalogue_refusal_precedes_resume_replacement_and_parent_creation() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let base = dir.path().join("device");
    std::fs::create_dir(&base).unwrap();
    std::fs::write(&source, b"new").unwrap();
    std::fs::write(base.join("existing"), b"old").unwrap();
    for (name, replace) in [
        ("existing", false),
        ("existing", true),
        ("nested/item", false),
    ] {
        let outcome = copy_guarded_below(
            &source,
            &base,
            Path::new(name),
            3,
            Options {
                replace,
                ..Default::default()
            },
            |meta| {
                assert_eq!(meta.len(), 3);
                Err("stale library".into())
            },
        );
        assert_eq!(outcome.unwrap_err(), "stale library");
        assert_eq!(std::fs::read(base.join("existing")).unwrap(), b"old");
        assert!(!base.join("nested").exists());
    }
}

#[test]
fn a_change_during_admission_cannot_publish_or_resume_another_version() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    let target = dir.path().join("copy");
    std::fs::write(&target, b"keep").unwrap();
    for replace in [false, true] {
        std::fs::write(&source, b"book").unwrap();
        let result = copy_guarded_below(
            &source,
            dir.path(),
            Path::new("copy"),
            4,
            Options {
                replace,
                ..Default::default()
            },
            |_| {
                let mut file = std::fs::File::create(&source).unwrap();
                std::io::Write::write_all(&mut file, b"edit").unwrap();
                file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(60))
                    .unwrap();
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("changed during transfer"));
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    }
}

#[cfg(unix)]
#[test]
fn an_existing_hard_link_to_the_source_is_not_an_independent_copy() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let target = dir.path().join("copy");
    std::fs::write(&source, b"book").unwrap();
    std::fs::hard_link(&source, &target).unwrap();
    for verify_existing in [false, true] {
        assert!(copy_one_checked(&source, &target, 4, false, false, verify_existing).is_err());
    }
    assert_eq!(std::fs::read(&source).unwrap(), b"book");
}

#[cfg(unix)]
#[test]
fn resume_rechecks_the_destination_tree_after_source_admission() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("reader");
    let other = dir.path().join("unrelated");
    let source = dir.path().join("source");
    std::fs::create_dir(&base).unwrap();
    std::fs::create_dir(&other).unwrap();
    std::fs::write(&source, b"book").unwrap();
    std::fs::write(other.join("copy"), b"book").unwrap();
    let result = copy_guarded_below(
        &source,
        &base,
        Path::new("sub/copy"),
        4,
        Options {
            verify_existing: true,
            ..Default::default()
        },
        |_| {
            std::os::unix::fs::symlink(&other, base.join("sub")).unwrap();
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read(other.join("copy")).unwrap(), b"book");
}
