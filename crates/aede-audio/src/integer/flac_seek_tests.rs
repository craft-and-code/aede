use super::*;
fn fixture() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/integer32/pcm32-2ch.flac")
}
#[test]
fn direct_packet_seek_preserves_integer_suffix_without_certifying_the_skipped_prefix() {
    let mut whole = FlacDecoder::<i32>::open(&fixture()).unwrap().unwrap();
    let mut expected = Vec::new();
    while let Some(chunk) = whole.next_chunk().unwrap() {
        expected.extend(chunk);
    }
    assert_eq!(whole.md5_status(), FlacMd5Status::Verified);
    let mut suffix = FlacDecoder::<i32>::open(&fixture()).unwrap().unwrap();
    let origin = suffix.seek_frame(4200).unwrap().unwrap();
    assert_eq!(origin, 4096);
    let mut actual = Vec::new();
    while let Some(chunk) = suffix.next_chunk().unwrap() {
        actual.extend(chunk);
    }
    assert_eq!(actual, expected[origin as usize * 2..]);
    let report = suffix.integrity();
    assert_eq!(report.decoded_frames, 4233 - origin);
    assert!(!report.completed);
    assert_eq!(report.structure, crate::integrity::Verdict::Partial);
    assert_eq!(
        report.container_checksum,
        crate::integrity::Verdict::Partial
    );
    assert_eq!(
        report.decoded_digest.verdict,
        crate::integrity::Verdict::Partial
    );
    assert!(suffix.seek_frame(0).is_err());
}
#[test]
fn zero_eof_and_out_of_range_requests_keep_full_progressive_validation() {
    for target in [0, 4233, 4234] {
        let mut reader = FlacDecoder::<i32>::open(&fixture()).unwrap().unwrap();
        assert_eq!(reader.seek_frame(target).unwrap(), None);
        while reader.next_chunk().unwrap().is_some() {}
        assert_eq!(reader.md5_status(), FlacMd5Status::Verified);
    }
}

#[test]
fn a_damaged_target_packet_cannot_be_reported_as_clean_suffix_eof() {
    let mut bytes = std::fs::read(fixture()).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    // Reuse the owned regular-file fixture; FLAC admission probes bytes, not extensions.
    let file = crate::test_support::Wave::new(&[0.], 1);
    std::fs::write(&file.0, bytes).unwrap();
    let mut reader = FlacDecoder::<i32>::open(&file.0).unwrap().unwrap();
    if reader.seek_frame(4200).is_err() {
        return;
    }
    loop {
        match reader.next_chunk() {
            Err(_) => break,
            Ok(Some(_)) => {}
            Ok(None) => panic!("damaged target packet was accepted"),
        }
    }
}

#[test]
fn complete_md5_failure_does_not_relabel_valid_frame_structure_as_a_suffix() {
    let mut bytes = std::fs::read(fixture()).unwrap();
    bytes[26] ^= 1;
    let file = crate::test_support::Wave::new(&[0.], 1);
    std::fs::write(&file.0, bytes).unwrap();
    let mut reader = FlacDecoder::<i32>::open(&file.0).unwrap().unwrap();
    while let Ok(Some(_)) = reader.next_chunk() {}
    assert_eq!(reader.md5_status(), FlacMd5Status::Mismatch);
    let report = reader.integrity();
    assert!(report.completed);
    assert_eq!(report.structure, crate::integrity::Verdict::Verified);
    assert_eq!(
        report.container_checksum,
        crate::integrity::Verdict::Verified
    );
    assert_eq!(
        report.decoded_digest.verdict,
        crate::integrity::Verdict::Failed
    );
}
