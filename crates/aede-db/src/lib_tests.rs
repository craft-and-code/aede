use super::*;
use std::fs;

#[test]
fn only_canonical_names_belong_to_the_source_version() {
    let names = Snapshots::new("catalog", 1);
    assert_eq!(names.name(0), "catalog-v1-0.sqlite3.bak");
    assert!(names.contains(&names.name(999)));
    for name in [
        "catalog-v1-1000.sqlite3.bak",
        "catalog-v1-00.sqlite3.bak",
        "catalog-v2-0.sqlite3.bak",
        "catalogue-v1-0.sqlite3.bak",
    ] {
        assert!(!names.contains(name));
    }
    assert!(
        Snapshots::new("../catalog", 1)
            .next_path(Path::new("."))
            .is_err()
    );
}

#[test]
fn selection_skips_occupied_slots_and_orphaned_logs() {
    let dir = tempfile::tempdir().unwrap();
    let names = Snapshots::new("catalogue", 16);
    fs::create_dir(dir.path().join(names.name(0))).unwrap();
    for (n, suffix) in ["-wal", "-shm", "-journal"].iter().enumerate() {
        fs::write(
            dir.path()
                .join(format!("{}{suffix}", names.name(n as u16 + 1))),
            b"log",
        )
        .unwrap();
    }
    assert_eq!(
        names.next_path(dir.path()).unwrap(),
        Some(dir.path().join(names.name(4)))
    );
}

#[test]
fn failed_or_concurrent_publication_preserves_existing_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite3");
    let empty = Image::create(&path).unwrap();
    assert!(empty.publish().is_err());
    let first = Image::create(&path).unwrap();
    let second = Image::create(&path).unwrap();
    fs::write(first.path(), b"first").unwrap();
    fs::write(second.path(), b"second").unwrap();
    first.publish().unwrap();
    assert!(second.publish().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"first");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_new_recovery_log_prevents_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot");
    let image = Image::create(&path).unwrap();
    fs::write(image.path(), b"contents").unwrap();
    fs::write(dir.path().join("snapshot-wal"), b"log").unwrap();
    assert!(image.publish().is_err());
    assert!(!path.exists());
}

#[test]
fn replacing_a_staged_image_cannot_publish_unrelated_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite3");
    let image = Image::create(&path).unwrap();
    fs::write(image.path(), b"private").unwrap();
    fs::rename(image.path(), dir.path().join("original")).unwrap();
    fs::write(image.path(), b"replaced").unwrap();
    assert!(image.publish().is_err());
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn a_new_alias_of_the_staged_image_prevents_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite3");
    let image = Image::create(&path).unwrap();
    fs::write(image.path(), b"private").unwrap();
    let alias = dir.path().join("alias");
    fs::hard_link(image.path(), &alias).unwrap();
    assert!(image.publish().is_err());
    assert!(!path.exists());
    assert_eq!(fs::read(alias).unwrap(), b"private");
}

#[test]
fn the_main_header_must_identify_the_application_before_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalogue.sqlite3");
    let mut header = [0u8; 100];
    header[..16].copy_from_slice(b"SQLite format 3\0");
    header[60..64].copy_from_slice(&16i32.to_be_bytes());
    header[68..72].copy_from_slice(&42u32.to_be_bytes());
    fs::write(&path, header).unwrap();
    assert_eq!(schema_from_header(&path, 42).unwrap(), 16);
    assert!(schema_from_header(&path, 43).is_err());
    fs::write(&path, &header[..71]).unwrap();
    assert!(schema_from_header(&path, 42).is_err());
    header[0] = 0;
    fs::write(&path, header).unwrap();
    assert!(schema_from_header(&path, 42).is_err());
}
