use super::catalogue_weight;
use std::fs;
use std::path::PathBuf;

struct DataDirectory(PathBuf);

impl Drop for DataDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn storage_weight_includes_recovery_files_only_for_the_selected_sqlite_catalogue() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = DataDirectory(
        std::env::temp_dir().join(format!("aede-stats-weight-{}-{nonce}", std::process::id())),
    );
    let dir = directory.0.as_path();
    fs::create_dir(dir).unwrap();
    let database = aede_core::store::sqlite::FILE;
    for (name, bytes) in [
        (aede_core::store::CATALOG_FILE, 101),
        (aede_core::conclusions::CONCLUSIONS_FILE, 2),
        (aede_core::sources::SOURCES_FILE, 3),
    ] {
        fs::write(dir.join(name), vec![0; bytes]).unwrap();
    }
    assert_eq!(catalogue_weight(dir), 106);
    fs::write(aede_core::integrity_store::path(dir), [0; 19]).unwrap();
    assert_eq!(catalogue_weight(dir), 125);
    for (suffix, bytes) in [("-wal", 7), ("-shm", 11), ("-journal", 13)] {
        fs::write(dir.join(format!("{database}{suffix}")), vec![0; bytes]).unwrap();
    }
    assert_eq!(catalogue_weight(dir), 55);

    fs::write(dir.join(database), [0; 17]).unwrap();
    assert_eq!(catalogue_weight(dir), 72);
}
