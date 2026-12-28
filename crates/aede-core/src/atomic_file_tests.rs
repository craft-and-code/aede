use super::*;

#[test]
fn a_failed_flush_leaves_the_previous_store_intact() {
    let directory = crate::store_lock::test_support::Directory::new("atomic_flush_failure");
    let path = directory.path().join("user.json");
    std::fs::write(&path, b"original bytes").unwrap();

    let error = stage_with_sync(
        &path,
        b"replacement bytes",
        true,
        TemporaryOutput::new,
        |_| {
            assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
            Err(io::Error::other("deferred write failed"))
        },
    )
    .err()
    .unwrap();
    assert_eq!(error.to_string(), "deferred write failed");
    assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);

    write(&path, b"replacement bytes").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"replacement bytes");
}

#[test]
fn writing_in_an_existing_parent_cannot_recreate_a_removed_directory() {
    let directory = crate::store_lock::test_support::Directory::new("atomic_missing_parent");
    let parent = directory.path().join("backup-volume");
    let path = parent.join("catalogue.aede");
    std::fs::create_dir(&parent).unwrap();
    write_in_existing_parent(&path, b"complete backup", true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"complete backup");

    std::fs::remove_dir_all(&parent).unwrap();
    assert!(write_in_existing_parent(&path, b"new backup", true).is_err());
    assert!(!parent.exists());
}

#[cfg(unix)]
#[test]
fn store_replacement_preserves_permissions_and_new_stores_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aede_store_mode_{}_{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("user.json");
    std::fs::write(&path, b"old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    write(&path, b"new").unwrap();
    let old_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    let new_path = dir.join("conclusions.json");
    write(&new_path, b"new").unwrap();
    let new_mode = std::fs::metadata(&new_path).unwrap().permissions().mode() & 0o777;
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        old_mode, 0o600,
        "saving must not reopen a private store to other users"
    );
    assert_eq!(new_mode, 0o600, "new stores default to owner-only access");
}
