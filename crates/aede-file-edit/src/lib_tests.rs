use super::*;

#[cfg(unix)]
#[test]
fn existing_backups_must_remain_independent_and_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let source = root.join("original");
    let store = root.join("copies");
    fs::write(&source, b"private").unwrap();
    let sha = digest(&source).unwrap();
    let saved = backup(&source, &sha, &store).unwrap();
    let alias = root.join("other");
    fs::hard_link(&saved, &alias).unwrap();
    assert!(backup(&source, &sha, &store).is_err());
    fs::remove_file(alias).unwrap();
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(backup(&source, &sha, &store).is_err());
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(backup(&source, &sha, &store).unwrap(), saved);
    fs::set_permissions(&store, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(backup(&source, &sha, &store).is_err());
}

#[cfg(unix)]
#[test]
fn permission_changes_during_admission_stop_replacement() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("original");
    let staged = root.join("stage");
    let store = root.join("copies");
    fs::write(&path, "one").unwrap();
    fs::write(&staged, "two").unwrap();
    let before = digest(&path).unwrap();
    let after = digest(&staged).unwrap();
    for changed in [&path, &staged] {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let result = publish(&path, &before, &staged, &after, &store, |_| {
            fs::set_permissions(changed, fs::Permissions::from_mode(0o600)).unwrap();
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"one");
    }
}

#[test]
fn cancelled_and_stale_edits_keep_the_original_and_never_clobber_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("book");
    let staged = root.join("stage");
    let backups = root.join("originals");
    fs::write(&path, "first").unwrap();
    fs::write(&staged, "second").unwrap();
    let before = digest(&path).unwrap();
    let after = digest(&staged).unwrap();
    let backup = backups.join(&before);
    assert!(
        publish(&path, &before, &staged, &after, &backups, |_| Err(
            "cancelled".into()
        ))
        .is_err()
    );
    assert_eq!(fs::read(&backup).unwrap(), b"first");
    assert_eq!(fs::read(&path).unwrap(), b"first");
    assert!(
        publish(&path, &before, &staged, &after, &backups, |_| {
            fs::write(&path, "concurrent").unwrap();
            Ok(())
        })
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"concurrent");
    fs::write(&path, "first").unwrap();
    fs::write(&backup, "corrupt").unwrap();
    assert!(publish(&path, &before, &staged, &after, &backups, |_| Ok(())).is_err());
    assert_eq!(fs::read(&backup).unwrap(), b"corrupt");
    assert_eq!(fs::read(&path).unwrap(), b"first");
}

#[test]
fn publication_rechecks_staging_and_keeps_permissions_and_original_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("book");
    let staged = root.join("stage");
    let backups = root.join("originals");
    fs::write(&path, "one").unwrap();
    fs::write(&staged, "two").unwrap();
    let before = digest(&path).unwrap();
    let after = digest(&staged).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions();
    assert!(
        publish(&path, &before, &staged, &after, &backups, |_| {
            fs::write(&staged, "tampered").unwrap();
            Ok(())
        })
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"one");
    fs::write(&staged, "two").unwrap();
    publish(&path, &before, &staged, &after, &backups, |_| Ok(())).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions(), mode);
    assert_eq!(fs::read(&path).unwrap(), b"two");
    assert_eq!(fs::read(backups.join(before)).unwrap(), b"one");
}
