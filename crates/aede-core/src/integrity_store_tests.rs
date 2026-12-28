use super::*;
fn entry() -> FileState {
    let digest = FileDigest {
        md5: "a".repeat(32),
        sha256: "b".repeat(64),
        crc32: "c".repeat(8),
    };
    FileState {
        reference: Some(digest.clone()),
        reference_at: Some(10),
        last: Observation {
            run: 1,
            at: 10,
            status: "reference".into(),
            digest: Some(digest),
            bytes: Some(100),
            stamp: Some("stamp".into()),
            pcm: None,
            pcm_status: "not_requested".into(),
            reason: None,
        },
    }
}
#[test]
fn portable_evidence_refuses_false_success_unknown_modes_and_partial_pcm() {
    let mut store = Store::default();
    store.files.insert("/music/file.flac".into(), entry());
    assert!(from_json(&to_json(&store).unwrap()).is_ok());
    let row = store.files.values_mut().next().unwrap();
    row.last.status = "unchanged".into();
    row.last.digest = None;
    assert!(store.validate().is_err());
    *store.files.values_mut().next().unwrap() = entry();
    store.files.values_mut().next().unwrap().last.pcm_status = "measured".into();
    assert!(store.validate().is_err());
    *store.files.values_mut().next().unwrap() = entry();
    store
        .files
        .values_mut()
        .next()
        .unwrap()
        .reference
        .as_mut()
        .unwrap()
        .sha256 = "B".repeat(64);
    assert!(store.validate().is_err());
}

#[test]
fn legacy_integrity_documents_require_migration_when_the_marker_is_absent() {
    let old =
        crate::json::parse(r#"{"format_version":1,"files":{},"rip_references":{},"runs":[]}"#)
            .unwrap();
    assert!(!from_json(&old).unwrap().legacy_captured);
}

#[test]
fn a_first_observation_must_match_the_reference_it_established() {
    let mut store = Store::default();
    let mut row = entry();
    let other = FileDigest {
        sha256: "d".repeat(64),
        md5: "e".repeat(32),
        crc32: "f".repeat(8),
    };
    row.last.digest = Some(other);
    store.files.insert("/music/file.flac".into(), row);
    assert!(to_json(&store).is_err());

    store.files.values_mut().next().unwrap().last.status = "changed".into();
    assert!(from_json(&to_json(&store).unwrap()).is_ok());
}

#[test]
fn loading_integrity_evidence_refuses_repeated_object_keys() {
    let directory = crate::store_lock::test_support::Directory::new("repeated_integrity_fields");
    let bytes =
        br#"{"format_version":2,"format_vers\u0069on":1,"files":{},"rip_references":{},"runs":[]}"#;
    std::fs::write(path(directory.path()), bytes).unwrap();
    assert!(matches!(load(directory.path()), Err(StoreError::Parse(_))));
    assert_eq!(std::fs::read(path(directory.path())).unwrap(), bytes);
}
