use super::*;

#[test]
fn a_photo_that_changes_while_opening_is_not_returned_as_a_backup_original() {
    let directory = crate::store_lock::test_support::Directory::new("changed_photo_read");
    let path = directory.path().join("cover.png");
    let bytes = include_bytes!("../tests/fixtures/images/rgba.png");
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        read_original(&path, |path| std::fs::File::open(path)).unwrap(),
        bytes.as_slice()
    );

    let result = read_original(&path, |path| {
        let changed = std::fs::OpenOptions::new().write(true).open(path)?;
        changed
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))?;
        std::fs::File::open(path)
    });
    assert!(matches!(
        result,
        Err(StoreError::Invalid("physical photo changed while reading"))
    ));
    assert_eq!(std::fs::read(path).unwrap(), bytes.as_slice());
}
