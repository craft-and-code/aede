use super::*;

#[test]
fn real_ogg_flac_catalogue_retains_precision_tags_artwork_and_source_duration() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/ogg-flac");
    for (name, channels, rate, bits, frames, picture) in [
        ("mono16.oga", 1, 44100, 16, 44100_u64, true),
        ("surround24.oga", 6, 48000, 24, 10001, false),
        ("stereo32.oga", 2, 96000, 32, 1031, false),
    ] {
        let path = root.join(name);
        let original = std::fs::read(&path).unwrap();
        let mut file = File::open(&path).unwrap();
        for tags in [
            super::super::read(&path).unwrap(),
            super::super::read_from_file(&mut file).unwrap(),
        ] {
            assert_eq!(tags.properties.codec, "flac");
            assert_eq!(tags.properties.container, "ogg");
            assert!(tags.properties.lossless);
            assert_eq!(tags.properties.sample_rate, Some(rate), "{name}");
            assert_eq!(tags.properties.channels, Some(channels));
            assert_eq!(tags.properties.bit_depth, Some(bits));
            assert_eq!(
                tags.properties.duration_ms,
                Some(frames * 1000 / u64::from(rate))
            );
            assert_eq!(tags.first("title"), Some("Ogg catalogue reference"));
            assert_eq!(tags.first("artist"), Some("Generated fixture"));
            assert_eq!(tags.has_embedded_art, picture, "{name}");
        }
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
}

fn page(serial: u32, granule: u64, continued: bool, segments: &[&[u8]]) -> Vec<u8> {
    let mut out = b"OggS".to_vec();
    out.push(0); // version
    out.push(if continued { 0x01 } else { 0x00 });
    out.extend_from_slice(&granule.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // page number
    out.extend_from_slice(&0u32.to_le_bytes()); // CRC field is zero during calculation
    out.push(segments.len() as u8);
    for s in segments {
        out.push(s.len() as u8);
    }
    for s in segments {
        out.extend_from_slice(s);
    }
    let crc = crate::audit::crc::crc32_ogg(&out);
    out[22..26].copy_from_slice(&crc.to_le_bytes());
    out
}

#[test]
fn vorbis_identification() {
    let mut packet = b"\x01vorbis".to_vec();
    packet.extend_from_slice(&0u32.to_le_bytes()); // version
    packet.push(2); // channels
    packet.extend_from_slice(&44_100u32.to_le_bytes());
    packet.extend_from_slice(&0u32.to_le_bytes()); // max
    packet.extend_from_slice(&192_000u32.to_le_bytes()); // nominal
    let mut tags = RawTags::default();
    let rate = read_vorbis_identification(&packet, &mut tags);
    assert_eq!(rate, Some(44_100));
    assert_eq!(tags.properties.channels, Some(2));
    assert_eq!(tags.properties.bitrate_kbps, Some(192));
}

#[test]
fn opus_identification() {
    let mut packet = b"OpusHead".to_vec();
    packet.push(1); // version
    packet.push(2); // channels
    packet.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
    packet.extend_from_slice(&44_100u32.to_le_bytes());
    let mut tags = RawTags::default();
    let rate = read_opus_identification(&packet, &mut tags);
    assert_eq!(rate, Some(48_000));
    assert_eq!(tags.pre_skip(), 312);
}

#[test]
fn packet_reassembly() {
    let long = vec![0xAAu8; 255];
    let rest = vec![0xBBu8; 10];
    let data = [
        page(7, 0, false, &[b"\x01vorbis-ident"]),
        page(7, 0, false, &[&long, &rest]),
    ]
    .concat();
    let pages = parse_pages(&data);
    let packets = reassemble_packets(&pages, 7, 2);
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0], b"\x01vorbis-ident");
    assert_eq!(packets[1].len(), 265);
}

#[test]
fn last_granule_position() {
    let data = [
        page(7, 1000, false, &[b"a"]),
        page(7, 44_100, false, &[b"b"]),
        page(9, 99_999, false, &[b"c"]), // other stream: ignored
    ]
    .concat();
    assert_eq!(last_granule(&data, 7), Some(44_100));
}

#[test]
fn a_large_ogg_granule_does_not_overflow_duration_conversion() {
    let mut identification = b"OpusHead".to_vec();
    identification.extend_from_slice(&[1, 2]);
    identification.extend_from_slice(&0u16.to_le_bytes());
    identification.extend_from_slice(&48_000u32.to_le_bytes());
    identification.extend_from_slice(&[0; 3]);
    let samples = i64::MAX as u64;
    let bytes = page(7, samples, false, &[&identification]);
    let fixture = super::super::test_support::BinaryFile::new("opus", &bytes);
    let tags = fixture.read().unwrap();
    assert_eq!(tags.properties.duration_ms, Some(samples / 48));
}

#[test]
fn capture_patterns_inside_a_page_payload_do_not_replace_its_duration() {
    let mut identification = b"OpusHead".to_vec();
    identification.extend_from_slice(&[1, 2]);
    identification.extend_from_slice(&0u16.to_le_bytes());
    identification.extend_from_slice(&48_000u32.to_le_bytes());
    identification.extend_from_slice(&[0; 3]);
    let embedded = page(7, 4_800_000, false, &[]);
    let bytes = [
        page(7, 0, false, &[&identification]),
        page(7, 48_000, false, &[&embedded]),
    ]
    .concat();
    let fixture = super::super::test_support::BinaryFile::new("opus", &bytes);
    assert_eq!(fixture.read().unwrap().properties.duration_ms, Some(1000));
}

#[test]
fn an_unaligned_tail_resumes_after_an_incomplete_embedded_capture_pattern() {
    let mut identification = b"OpusHead".to_vec();
    identification.extend_from_slice(&[1, 2]);
    identification.extend_from_slice(&0u16.to_le_bytes());
    identification.extend_from_slice(&48_000u32.to_le_bytes());
    identification.extend_from_slice(&[0; 3]);
    let mut payload = vec![b'x'; 65_025];
    let mut embedded = page(7, 4_800_000, false, &[]);
    embedded[26] = 255;
    embedded.extend_from_slice(&[255; 255]);
    payload[5000..5000 + embedded.len()].copy_from_slice(&embedded);
    let final_payload = [b'x'; 1024];
    let bytes = [
        page(7, 0, false, &[&identification]),
        page(7, 24_000, false, &payload.chunks(255).collect::<Vec<_>>()),
        page(
            7,
            48_000,
            false,
            &final_payload.chunks(255).collect::<Vec<_>>(),
        ),
    ]
    .concat();
    assert!(bytes.len() > TAIL_WINDOW);
    let fixture = super::super::test_support::BinaryFile::new("opus", &bytes);
    assert_eq!(fixture.read().unwrap().properties.duration_ms, Some(1000));
}

#[test]
fn an_unaligned_tail_does_not_admit_a_complete_capture_spanning_the_final_page() {
    let mut identification = b"OpusHead".to_vec();
    identification.extend_from_slice(&[1, 2]);
    identification.extend_from_slice(&0u16.to_le_bytes());
    identification.extend_from_slice(&48_000u32.to_le_bytes());
    identification.extend_from_slice(&[0; 3]);
    let mut payload = vec![b'x'; 65_025];
    let filler = vec![0; 60_000];
    let embedded = page(7, 4_800_000, false, &filler.chunks(255).collect::<Vec<_>>());
    let header_size = 27 + usize::from(embedded[26]);
    payload[5000..5000 + header_size].copy_from_slice(&embedded[..header_size]);
    let final_payload = [b'x'; 1024];
    let bytes = [
        page(7, 0, false, &[&identification]),
        page(7, 24_000, false, &payload.chunks(255).collect::<Vec<_>>()),
        page(
            7,
            48_000,
            false,
            &final_payload.chunks(255).collect::<Vec<_>>(),
        ),
    ]
    .concat();
    assert!(bytes.len() > TAIL_WINDOW);
    let fixture = super::super::test_support::BinaryFile::new("opus", &bytes);
    assert_eq!(fixture.read().unwrap().properties.duration_ms, Some(1000));
}

#[test]
fn ogg_flac_unknown_header_count_and_unknown_total_use_bounded_comments_and_tail() {
    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(original);
    let packets = reassemble_packets(&pages, pages[0].serial, 2);
    for total_unknown in [false, true] {
        let mut identification = packets[0].clone();
        identification[7..9].fill(0);
        if total_unknown {
            let packed =
                u64::from_be_bytes(identification[27..35].try_into().unwrap()) & !0x0f_ffff_ffff;
            identification[27..35].copy_from_slice(&packed.to_be_bytes());
        }
        let bytes = [
            page(7, 0, false, &[&identification]),
            page(7, 0, false, &[&packets[1]]),
            page(
                7,
                if total_unknown { 44100 } else { 88200 },
                false,
                &[&[0xff, 0xf8]],
            ),
        ]
        .concat();
        let file = super::super::test_support::BinaryFile::new("oga", &bytes);
        let tags = file.read().unwrap();
        assert_eq!(tags.properties.duration_ms, Some(1000));
        assert_eq!(tags.first("title"), Some("Ogg catalogue reference"));
        assert_eq!(tags.properties.bit_depth, Some(16));
    }
}
#[test]
fn ogg_flac_mapping_rejects_inconsistent_identification_without_invented_properties() {
    let bytes = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(bytes);
    let packet = reassemble_packets(&pages, pages[0].serial, 1).remove(0);
    for (at, value) in [(5, 2), (9, b'X'), (13, 1), (16, 33)] {
        let mut packet = packet.clone();
        packet[at] = value;
        assert!(flac_mapping::header_packets(&packet).is_err());
    }
}
