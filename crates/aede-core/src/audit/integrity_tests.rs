use super::*;
use crate::audit::test_support::{AudioCopy, fixture};

#[test]
fn checksum_verification_rejects_a_same_size_source_with_a_changed_timestamp() {
    let bytes = fixture("track.flac");
    let file = AudioCopy::new("flac", &bytes);
    let writer = std::fs::File::options()
        .write(true)
        .open(file.path())
        .unwrap();
    let timestamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    writer
        .set_times(std::fs::FileTimes::new().set_modified(timestamp))
        .unwrap();
    assert_eq!(check(file.path()).unwrap().verdict, Verdict::Intact);

    let result = check_source(file.path(), MAX_BYTES, |_| {
        writer.set_times(
            std::fs::FileTimes::new().set_modified(timestamp + std::time::Duration::from_secs(2)),
        )?;
        Ok(())
    });
    assert!(
        matches!(result, Err(TagError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted)
    );
    assert_eq!(std::fs::read(file.path()).unwrap(), bytes);
}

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

#[test]
fn flac_checksum_verification_rejects_reordered_frames_with_unchanged_checksums() {
    let bytes = fixture("track.flac");
    let original = AudioCopy::new("flac", &bytes);
    let mut source = std::fs::File::open(original.path()).unwrap();
    let (info, audio_start) = crate::audit::flac::read_stream_info(&mut source).unwrap();
    let audio_start = audio_start as usize;
    let audio = &bytes[audio_start..];
    let mut reader = BitReader::new(audio);
    let first = crate::audit::flac::read_frame(&mut reader, &info).unwrap();
    let second = crate::audit::flac::read_frame(&mut reader, &info).unwrap();
    assert_eq!(check(original.path()).unwrap().verdict, Verdict::Intact);

    let reordered = [
        &bytes[..audio_start],
        &audio[first.span.end..second.span.end],
        &audio[..first.span.end],
        &audio[second.span.end..],
    ]
    .concat();
    let file = AudioCopy::new("flac", &reordered);
    let report = check(file.path()).unwrap();
    assert!(
        matches!(&report.verdict, Verdict::Damaged { detail } if detail.contains("unexpected frame number")),
        "{report:?}"
    );
    assert_eq!(std::fs::read(file.path()).unwrap(), reordered);
}

#[test]
fn variable_flac_blocks_use_the_coded_sample_position() {
    let mut metadata = b"fLaC\x80\0\0\x22".to_vec();
    metadata.extend_from_slice(&192u16.to_be_bytes());
    metadata.extend_from_slice(&192u16.to_be_bytes());
    metadata.extend_from_slice(&[0; 6]); // frame size bounds are unknown
    metadata.extend_from_slice(&((44_100u64 << 44) | (15 << 36) | 384).to_be_bytes());
    metadata.extend_from_slice(&[0; 16]); // no audio MD5

    let frame = |coded: &[u8]| {
        let mut bytes = vec![0xff, 0xf9, 0x10, 0x08]; // variable, 192 samples, mono PCM16
        bytes.extend_from_slice(coded);
        bytes.push(crc::crc8(&bytes));
        bytes.extend_from_slice(&[0, 0, 0]); // constant zero subframe
        bytes.extend_from_slice(&crc::crc16(&bytes).to_be_bytes());
        bytes
    };
    for (number, valid) in [([0xc3, 0x80], true), ([0xc3, 0x81], false)] {
        let bytes = [metadata.clone(), frame(&[0]), frame(&number)].concat();
        let file = AudioCopy::new("flac", &bytes);
        let report = check(file.path()).unwrap();
        if valid {
            assert_eq!(report.verdict, Verdict::Intact);
        } else {
            assert!(
                matches!(&report.verdict, Verdict::Damaged { detail } if detail.contains("unexpected sample position")),
                "{report:?}"
            );
        }
    }
}

#[test]
fn ogg_checks_packet_boundaries_even_when_each_page_crc_matches() {
    fn page(serial: u32, sequence: u32, flags: u8, segments: &[u8]) -> Vec<u8> {
        let mut page = vec![0; 27];
        page[..4].copy_from_slice(b"OggS");
        page[5] = flags;
        page[14..18].copy_from_slice(&serial.to_le_bytes());
        page[18..22].copy_from_slice(&sequence.to_le_bytes());
        page[26] = u8::try_from(segments.len()).unwrap();
        page.extend_from_slice(segments);
        let payload: usize = segments.iter().copied().map(usize::from).sum();
        page.resize(page.len() + payload, 0);
        let checksum = crc::crc32_ogg(&page);
        page[22..26].copy_from_slice(&checksum.to_le_bytes());
        page
    }

    let first = page(1, 0, 2, &[1]);
    let partial = page(1, 1, 0, &[255]);
    let complete = page(1, 2, 5, &[0]);
    let independent = page(2, 0, 6, &[1]);
    for (name, data, expected_error) in [
        (
            "complete packet",
            [&first[..], &partial, &complete].concat(),
            None,
        ),
        (
            "interleaved streams",
            [&first[..], &partial, &independent, &complete].concat(),
            None,
        ),
        (
            "missing continuation",
            [&first[..], &partial, &page(1, 2, 4, &[1])].concat(),
            Some("packet continuation"),
        ),
        (
            "unexpected continuation",
            [&first[..], &page(1, 1, 5, &[1])].concat(),
            Some("packet continuation"),
        ),
        (
            "final page leaves a partial packet",
            [&first[..], &page(1, 1, 4, &[255])].concat(),
            Some("unfinished packet"),
        ),
        (
            "empty final page cannot finish a packet",
            [&first[..], &partial, &page(1, 2, 4, &[])].concat(),
            Some("unfinished packet"),
        ),
        (
            "an empty final page may close a complete stream",
            [&first[..], &page(1, 1, 4, &[])].concat(),
            None,
        ),
        (
            "beginning page without a packet",
            page(1, 0, 6, &[]),
            Some("empty beginning"),
        ),
        (
            "beginning page with an empty packet",
            page(1, 0, 6, &[0]),
            Some("empty beginning"),
        ),
    ] {
        let file = AudioCopy::new("ogg", &data);
        let verdict = check(file.path()).unwrap().verdict;
        if let Some(reason) = expected_error {
            assert!(
                matches!(&verdict, Verdict::Damaged { detail } if detail.contains(reason)),
                "{name}: {verdict:?}"
            );
        } else {
            assert_eq!(verdict, Verdict::Intact, "{name}");
        }
        assert_eq!(std::fs::read(file.path()).unwrap(), data);
    }
}

#[test]
fn ogg_integrity_rejects_unsupported_page_headers_with_valid_checksums() {
    let original = fixture("track.ogg");
    let first_page_end = {
        let table_end = 27 + usize::from(original[26]);
        table_end
            + original[27..table_end]
                .iter()
                .copied()
                .map(usize::from)
                .sum::<usize>()
    };
    let control = AudioCopy::new("ogg", &original);
    assert_eq!(check(control.path()).unwrap().verdict, Verdict::Intact);

    for (field, invalid, reason) in [
        (4, 1, "unsupported Ogg page version"),
        (5, original[5] | 0x80, "reserved Ogg page flags"),
    ] {
        let mut bytes = original.clone();
        bytes[field] = invalid;
        bytes[22..26].fill(0);
        let checksum = crc::crc32_ogg(&bytes[..first_page_end]);
        bytes[22..26].copy_from_slice(&checksum.to_le_bytes());
        let file = AudioCopy::new("ogg", &bytes);
        let report = check(file.path()).unwrap();
        assert!(
            matches!(&report.verdict, Verdict::Damaged { detail } if detail.contains(reason)),
            "{reason}: {report:?}"
        );
        assert_eq!(report.units, 0);
        assert_eq!(std::fs::read(file.path()).unwrap(), bytes);
    }
}

#[test]
fn m0_audit_ogg_integrity_requires_complete_page_sequences_per_logical_stream() {
    fn pages(bytes: &[u8]) -> Vec<&[u8]> {
        let mut pages = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            assert_eq!(&bytes[at..at + 4], b"OggS");
            let table_end = at + 27 + usize::from(bytes[at + 26]);
            let end = table_end
                + bytes[at + 27..table_end]
                    .iter()
                    .map(|value| usize::from(*value))
                    .sum::<usize>();
            assert!(end <= bytes.len());
            pages.push(&bytes[at..end]);
            at = end;
        }
        pages
    }
    let opus = fixture("track.opus");
    let vorbis = fixture("track.ogg");
    let op = pages(&opus);
    let vo = pages(&vorbis);
    assert_eq!((op.len(), vo.len()), (4, 3));
    assert_eq!(op[0][5] & 2, 2);
    assert_eq!(op[2][5] & 4, 0, "real non-final audio page");
    assert_eq!(op[3][5] & 4, 4);
    assert_eq!(vo[2][5] & 4, 4);
    assert_ne!(
        &op[0][14..18],
        &vo[0][14..18],
        "distinct real logical stream serials"
    );
    for (number, page) in op.iter().enumerate() {
        assert_eq!(
            u32::from_le_bytes(page[18..22].try_into().unwrap()),
            number as u32
        );
    }
    let mut broken_checksum = opus.clone();
    *broken_checksum.last_mut().unwrap() ^= 1;
    let cases = [
        ("complete Opus", opus.clone(), false, true),
        ("complete Vorbis", vorbis.clone(), false, true),
        (
            "missing final whole Opus page",
            op[..3].concat(),
            true,
            true,
        ),
        (
            "missing internal Opus audio page",
            [op[0], op[1], op[3]].concat(),
            true,
            true,
        ),
        (
            "repeated complete Opus audio page",
            [op[0], op[1], op[2], op[2], op[3]].concat(),
            true,
            true,
        ),
        ("missing BOS page", op[1..].concat(), true, true),
        (
            "complete chained streams",
            [vorbis.as_slice(), opus.as_slice()].concat(),
            false,
            true,
        ),
        (
            "complete multiplexed streams",
            [vo[0], op[0], vo[1], op[1], op[2], vo[2], op[3]].concat(),
            false,
            true,
        ),
        // The last physical page has EOS, but only for the Vorbis stream.
        (
            "one multiplexed stream lacks EOS",
            [vo[0], op[0], vo[1], op[1], op[2], vo[2]].concat(),
            true,
            true,
        ),
        ("bad page CRC", broken_checksum, true, false),
    ];
    let mut failures = Vec::new();
    for (name, data, damaged, crc_valid) in cases {
        let slices = pages(&data);
        if crc_valid {
            for page in &slices {
                let expected = u32::from_le_bytes(page[22..26].try_into().unwrap());
                let mut checked = page.to_vec();
                checked[22..26].fill(0);
                assert_eq!(
                    crc::crc32_ogg(&checked),
                    expected,
                    "{name}: untouched page CRC"
                );
            }
        }
        let file = AudioCopy::new("ogg", &data);
        let before = std::fs::metadata(file.path()).unwrap().modified().unwrap();
        let report = check(file.path()).unwrap();
        assert_eq!(report.method, OGG_METHOD, "{name}");
        if matches!(report.verdict, Verdict::Damaged { .. }) != damaged {
            failures.push(format!(
                "{name}: {:?}, expected damaged={damaged}",
                report.verdict
            ));
        }
        if !damaged {
            assert_eq!(report.verdict, Verdict::Intact, "{name}");
            assert_eq!(report.units, slices.len(), "{name}: every page checked");
        }
        assert_eq!(std::fs::read(file.path()).unwrap(), data, "{name}");
        assert_eq!(
            std::fs::metadata(file.path()).unwrap().modified().unwrap(),
            before,
            "{name}: source timestamp"
        );
    }

    // The existing shared EOF contract excludes one complete ID3v1 trailer
    // from FLAC/Ogg audio. This is Aède compatibility, not another Ogg page.
    let mut tag = vec![0; 128];
    tag[..3].copy_from_slice(b"TAG");
    tag[3..17].copy_from_slice(b"Legacy trailer");
    tag[93..97].copy_from_slice(b"2000");
    tag[127] = 255;
    for (name, audio, trailer, damaged) in [
        (
            "complete Opus with ID3v1",
            opus.as_slice(),
            tag.clone(),
            false,
        ),
        (
            "complete Vorbis with ID3v1",
            vorbis.as_slice(),
            tag.clone(),
            false,
        ),
        (
            "unclosed Opus with ID3v1",
            &opus[..opus.len() - op[3].len()],
            tag.clone(),
            true,
        ),
        (
            "short ID3v1 trailer",
            opus.as_slice(),
            tag[..127].to_vec(),
            true,
        ),
        (
            "overlong ID3v1 trailer",
            opus.as_slice(),
            [tag.as_slice(), &[0]].concat(),
            true,
        ),
        (
            "other 128-byte trailer",
            opus.as_slice(),
            vec![0; 128],
            true,
        ),
    ] {
        let data = [audio, trailer.as_slice()].concat();
        let file = AudioCopy::new("ogg", &data);
        let before = std::fs::metadata(file.path()).unwrap().modified().unwrap();
        let report = check(file.path()).unwrap();
        assert_eq!(report.method, OGG_METHOD, "{name}");
        let matches = matches!(
            (&report.verdict, damaged),
            (Verdict::Intact, false) | (Verdict::Damaged { .. }, true)
        );
        if !matches {
            failures.push(format!(
                "{name}: {:?}, expected damaged={damaged}",
                report.verdict
            ));
        }
        if !damaged {
            assert_eq!(
                report.units,
                pages(audio).len(),
                "{name}: metadata is not an audio page"
            );
        }
        assert_eq!(std::fs::read(file.path()).unwrap(), data, "{name}");
        assert_eq!(
            std::fs::metadata(file.path()).unwrap().modified().unwrap(),
            before,
            "{name}: source timestamp"
        );
    }
    assert_eq!(fixture("track.opus"), opus);
    assert_eq!(fixture("track.ogg"), vorbis);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
