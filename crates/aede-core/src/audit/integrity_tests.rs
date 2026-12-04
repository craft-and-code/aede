use super::*;
use crate::audit::test_support::{AudioCopy, fixture};

#[test]
fn a_complete_ogg_page_before_the_read_limit_does_not_verify_the_rest_of_the_file() {
    let mut page = vec![0; 27];
    page[..4].copy_from_slice(b"OggS");
    let checksum = crc::crc32_ogg(&page);
    page[22..26].copy_from_slice(&checksum.to_le_bytes());
    let prefix_size = page.len();
    page.extend_from_slice(b"unverified trailing bytes");
    let file = AudioCopy::new("ogg", &page);
    assert!(check_with_limit(file.path(), prefix_size).is_err());
}

#[test]
fn a_complete_flac_frame_before_the_read_limit_does_not_verify_later_frames() {
    let bytes = fixture("track.flac");
    let file = AudioCopy::new("flac", &bytes);
    let mut open = std::fs::File::open(file.path()).unwrap();
    let (info, audio_start) = crate::audit::flac::read_stream_info(&mut open).unwrap();
    let audio = &bytes[audio_start as usize..];
    let first = crate::audit::flac::read_frame(&mut BitReader::new(audio), &info).unwrap();
    assert!(
        first.span.end < audio.len(),
        "fixture must have later audio"
    );
    assert!(check_with_limit(file.path(), first.span.end).is_err());
}

#[test]
fn m0_audit_flac_crc_checks_reject_missing_whole_frames_when_the_sample_total_is_known() {
    let bytes = fixture("track.flac");
    let original = AudioCopy::new("flac", &bytes);
    let mut open = std::fs::File::open(original.path()).unwrap();
    let start = crate::tags::id3::skip_id3v2(&mut open).unwrap() as usize;
    assert_eq!(bytes[start + 4] & 0x7f, 0, "first block is STREAMINFO");
    let packed_at = start + 8 + 10;
    let packed = u64::from_be_bytes(bytes[packed_at..packed_at + 8].try_into().unwrap());
    let mask = (1u64 << 36) - 1;
    let samples = packed & mask;
    assert!(samples > 1 && samples < mask);
    let (info, audio_start) = crate::audit::flac::read_stream_info(&mut open).unwrap();
    let audio = &bytes[audio_start as usize..];
    let first = crate::audit::flac::read_frame(&mut BitReader::new(audio), &info).unwrap();
    assert!(
        first.span.end < audio.len(),
        "real fixture has later frames"
    );
    assert_eq!(
        crc::crc8(&audio[..first.span.header_end]),
        first.span.stored_crc8
    );
    assert_eq!(
        crc::crc16(&audio[..first.span.end - 2]),
        first.span.stored_crc16
    );
    let prefix = bytes[..audio_start as usize + first.span.end].to_vec();
    let with_total = |mut data: Vec<u8>, total: u64| {
        data[packed_at..packed_at + 8].copy_from_slice(&((packed & !mask) | total).to_be_bytes());
        data
    };
    let mut failures = Vec::new();
    for (name, data, damaged) in [
        ("complete", bytes.clone(), false),
        ("missing complete later frames", prefix.clone(), true),
        (
            "declared total too large",
            with_total(bytes.clone(), samples + 1),
            true,
        ),
        (
            "declared total too small",
            with_total(bytes.clone(), 1),
            true,
        ),
        ("unknown total", with_total(bytes.clone(), 0), false),
        (
            "unknown prefix remains CRC-only",
            with_total(prefix, 0),
            false,
        ),
    ] {
        let file = AudioCopy::new("flac", &data);
        let report = check(file.path()).unwrap();
        assert_eq!(report.method, FLAC_METHOD);
        assert!(report.units > 0);
        if matches!(report.verdict, Verdict::Damaged { .. }) != damaged {
            failures.push(format!(
                "{name}: {:?}, expected damaged={damaged}",
                report.verdict
            ));
        }
        assert_eq!(std::fs::read(file.path()).unwrap(), data);
    }
    assert_eq!(std::fs::read(original.path()).unwrap(), bytes);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
