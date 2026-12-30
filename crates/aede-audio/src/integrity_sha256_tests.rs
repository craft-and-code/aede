use super::*;
use crate::integrity::{Verdict, audit_file};
#[test]
fn exact_bytes_coverage_and_epoch_are_verified_without_chunk_size_dependencies() {
    let mut all = TransportDigest::new(3, 1).unwrap();
    let mut split = TransportDigest::new(3, 1).unwrap();
    all.push(3, b"abc").unwrap();
    split.push(3, b"a").unwrap();
    split.push(3, b"bc").unwrap();
    let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(all.digest(), expected);
    assert_eq!(all.digest(), split.digest());
    assert!(all.compare(3, 3, expected).is_ok());
    assert!(all.compare(4, 3, expected).is_err());
    assert!(all.compare(3, 2, expected).is_err());
    assert!(all.compare(3, 3, &"0".repeat(64)).is_err());
    assert!(all.push(4, b"a").is_err());
    let mut aligned = TransportDigest::new(1, 8).unwrap();
    assert!(aligned.push(1, b"1234").is_err());
    assert_eq!(aligned.frames(), 0);
}
#[test]
fn a_new_digest_is_observation_only_and_cancellation_never_certifies_a_file() {
    let path = std::env::temp_dir().join(format!(
        "aede-integrity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&path, b"abc").unwrap();
    let observed = audit_file(&path, None, || Ok(())).unwrap();
    assert_eq!(observed.verdict, Verdict::MissingReference);
    assert_eq!(
        audit_file(&path, Some(&observed.sha256), || Ok(()))
            .unwrap()
            .verdict,
        Verdict::Verified
    );
    assert_eq!(
        audit_file(&path, Some(&"0".repeat(64)), || Ok(()))
            .unwrap()
            .verdict,
        Verdict::Failed
    );
    assert!(audit_file(&path, None, || Err("cancelled".into())).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_source_changed_during_an_explicit_audit_cannot_be_certified() {
    let path = std::env::temp_dir().join(format!("aede-audit-change-{}", std::process::id()));
    std::fs::write(&path, vec![1u8; 65537]).unwrap();
    // Keep the writes in distinct timestamps even on filesystems with coarse clocks.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
        .unwrap();
    let mut calls = 0;
    let result = audit_file(&path, None, || {
        calls += 1;
        if calls == 3 {
            std::fs::write(&path, vec![2u8; 65537]).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    assert!(result.is_err());
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "profiles-json")]
#[test]
fn malformed_peer_references_keep_failed_evidence_renderable() {
    let digest = TransportDigest::new(1, 8).unwrap();
    let report = crate::integrity::transport_json(&digest, Verdict::Failed, Some("not a SHA-256"));
    assert_eq!(report["status"], "failed");
    assert!(report["expected"].is_null());
}

#[cfg(feature = "profiles-json")]
#[test]
fn transport_presentation_cannot_certify_a_missing_or_mismatching_reference() {
    let digest = TransportDigest::new(1, 8).unwrap();
    for reference in [
        None,
        Some("malformed"),
        Some("0000000000000000000000000000000000000000000000000000000000000000"),
    ] {
        assert_eq!(
            crate::integrity::transport_json(&digest, Verdict::Verified, reference)["status"],
            "failed"
        );
    }
    let reference = digest.digest();
    assert_eq!(
        crate::integrity::transport_json(&digest, Verdict::Verified, Some(&reference))["status"],
        "verified"
    );
}
