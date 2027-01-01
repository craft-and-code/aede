use super::*;
use std::io::Write;

#[test]
fn detects_changes_before_open_or_after_reading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("archive");
    std::fs::write(&path, "original").unwrap();
    assert!(
        Source::open_with(&path, |path| {
            std::fs::write(path, "different")?;
            File::open(path)
        })
        .is_err()
    );
    let mut source = Source::open(&path).unwrap();
    assert_eq!(
        read_document(&mut source.file, source.opened.len()).unwrap(),
        "different"
    );
    std::fs::write(&path, "changed again").unwrap();
    assert!(source.verify().is_err());
    assert!(Source::open(dir.path()).is_err());
}

#[test]
fn declining_replacement_protects_a_competing_output() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("backup");
    let staged = stage_with_sync(
        &target,
        false,
        TemporaryOutput::new_in_existing_parent,
        |f| f.write_all(b"archive"),
        File::sync_all,
    )
    .unwrap();
    std::fs::write(&target, "other").unwrap();
    assert_eq!(
        publish(staged, &target, false).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"other");
}

#[test]
fn a_write_error_keeps_the_old_backup_and_removes_the_stage() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("backup");
    std::fs::write(&target, "previous").unwrap();
    let result = stage_with_sync(
        &target,
        true,
        TemporaryOutput::new_in_existing_parent,
        |f| {
            f.write_all(b"partial")?;
            Err(io::Error::other("write failed"))
        },
        File::sync_all,
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"previous");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
