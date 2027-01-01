use super::*;

#[cfg(unix)]
#[test]
fn a_locked_record_must_still_match_its_name_and_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("originals");
    let record = PreparedRecord::create(&store, |_| Ok(b"evidence".to_vec())).unwrap();
    let path = &record.path;
    fs::write(path, b"tampered").unwrap();
    assert!(record.verify().is_err());
    fs::write(path, record.payload()).unwrap();
    record.verify().unwrap();
    fs::rename(path, store.join("moved")).unwrap();
    assert!(record.verify().is_err());
    let replacement = tempfile::NamedTempFile::new_in(&store).unwrap();
    fs::write(replacement.path(), record.payload()).unwrap();
    replacement.persist(path).unwrap();
    assert!(record.verify().is_err());
}

#[test]
fn an_active_publisher_owns_its_record_and_retries_do_not_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("originals");
    let mut ids = Vec::new();
    for _ in 0..2 {
        let record = PreparedRecord::create(&store, |id| {
            ids.push(id.to_owned());
            Ok(b"evidence".to_vec())
        })
        .unwrap();
        let id = ids.last().unwrap();
        assert!(
            PreparedRecord::claim(&store, id, b"evidence")
                .unwrap()
                .is_none()
        );
        drop(record);
        assert!(
            PreparedRecord::claim(&store, id, b"evidence")
                .unwrap()
                .is_some()
        );
        assert!(PreparedRecord::claim(&store, id, b"tampered").is_err());
    }
    assert_ne!(ids[0], ids[1]);
    assert!(PreparedRecord::claim(&store, "../original", b"").is_err());
    assert_eq!(fs::read_dir(store).unwrap().count(), 2);
}

#[test]
fn observation_never_replaces_unexpected_bytes_or_trusts_a_broken_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("media");
    let store = dir.path().join("originals");
    fs::write(&path, "proposed").unwrap();
    let after = digest(&path).unwrap();
    fs::write(&path, "original").unwrap();
    let before = digest(&path).unwrap();
    let check = || observe(&path, &store, &before, &after);
    assert!(check().is_err());
    let saved = crate::backup(&path, &before, &store).unwrap();
    assert_eq!(check().unwrap(), Observed::Original);
    fs::write(&path, "proposed").unwrap();
    assert_eq!(check().unwrap(), Observed::Proposed);
    fs::write(&path, "external").unwrap();
    assert!(check().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"external");
    fs::write(&path, "proposed").unwrap();
    fs::write(saved, "damaged").unwrap();
    assert!(check().is_err());
}
