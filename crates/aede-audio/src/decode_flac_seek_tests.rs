use crate::{decode::PcmStreamDecoder, integrity::Verdict};

fn fixture() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/integer32/pcm32-2ch.flac")
}

#[test]
fn pcm_seek_decodes_only_the_target_packet_and_leaves_full_file_evidence_partial() {
    let mut decoder = PcmStreamDecoder::open_for_playback(&fixture()).unwrap();

    assert_eq!(decoder.seek_playback_prefix(4200, || Ok(())).unwrap(), 104);
    assert_eq!(decoder.next_chunk_f64().unwrap().unwrap().len(), 137 * 2);
    assert!(decoder.next_chunk_f64().unwrap().is_none());
    let report = decoder.integrity();
    assert_eq!(report.decoded_frames, 137);
    assert!(!report.completed);
    assert_eq!(report.structure, Verdict::Partial);
    assert_eq!(report.container_checksum, Verdict::Partial);
    assert_eq!(report.decoded_digest.verdict, Verdict::Partial);
}
