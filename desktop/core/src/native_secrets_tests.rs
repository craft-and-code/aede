//! Master-key lifecycle fixtures never access a real platform credential service.
use super::*;
use std::cell::{Cell, RefCell};
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "aede-console-master-key-{}-{}",
            std::process::id(),
            secret_storage::namespace(secret_storage::generate_key().unwrap())
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn a_previously_initialized_vault_cannot_be_replaced_when_it_is_locked_or_missing() {
    let root = Folder::new();
    let stored = RefCell::new(None);
    let writes = Cell::new(0);
    let cached = Mutex::new(None);
    let key = retained_key(
        &root.0,
        &cached,
        true,
        || Ok(*stored.borrow()),
        |key| {
            stored.replace(Some(*key));
            writes.set(writes.get() + 1);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(*stored.borrow(), Some(key));
    assert!(root.0.join("secret-key.initialized").is_file());
    assert!(!root.0.join("secret-key.pending").exists());
    assert_eq!(
        std::fs::read(root.0.join("secret-key.initialized")).unwrap(),
        b""
    );
    stored.replace(None);
    let fresh_process = Mutex::new(None);
    assert!(
        retained_key(
            &root.0,
            &fresh_process,
            true,
            || Ok(None),
            |_| {
                writes.set(writes.get() + 1);
                Ok(())
            }
        )
        .is_err()
    );
    assert_eq!(writes.get(), 1);
    assert!(!root.0.join("secret-key.pending").exists());
}
#[test]
fn ambiguous_vault_publication_keeps_its_creation_gate_and_recovers_only_the_same_key() {
    let root = Folder::new();
    let stored = RefCell::new(None);
    let cached = Mutex::new(None);
    assert!(
        retained_key(
            &root.0,
            &cached,
            true,
            || Ok(*stored.borrow()),
            |key| {
                stored.replace(Some(*key));
                Err("fixture ambiguous publication".into())
            }
        )
        .is_err()
    );
    assert!(root.0.join("secret-key.pending").is_file());
    let expected = stored.borrow().unwrap();
    let key = retained_key(
        &root.0,
        &cached,
        true,
        || Ok(*stored.borrow()),
        |_| panic!("must not replace a published key"),
    )
    .unwrap();
    assert_eq!(key, expected);
    let opening = Mutex::new(None);
    assert!(
        retained_key(
            &root.0,
            &opening,
            false,
            || Ok(None),
            |_| panic!("opening must never create a key")
        )
        .is_err()
    );
}

#[test]
fn unavailable_secret_service_is_not_mistaken_for_an_absent_first_key() {
    assert!(missing_lookup(false, b"", false));
    assert!(!missing_lookup(false, b"", true));
    assert!(!missing_lookup(true, b"", false));
    assert!(!missing_lookup(false, b"fictional key bytes", false));
}

#[cfg(unix)]
#[test]
fn distinct_non_utf8_profile_paths_do_not_share_a_vault_selector() {
    use std::os::unix::ffi::OsStringExt;
    let first = NativeKeys::new(PathBuf::from(std::ffi::OsString::from_vec(vec![
        b'/', b'p', 0xfe,
    ])));
    let second = NativeKeys::new(PathBuf::from(std::ffi::OsString::from_vec(vec![
        b'/', b'p', 0xff,
    ])));
    assert_ne!(first.namespace, second.namespace);
}
