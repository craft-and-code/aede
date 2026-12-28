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

fn with_auxiliary_stream(original: &[u8], auxiliary_first: bool) -> Vec<u8> {
    let serial = parse_pages(original)[0].serial.wrapping_add(1);
    let mut auxiliary_header = page(serial, 0, false, &[b"auxiliary headers"]);
    auxiliary_header[5] = 2;
    let crc = crate::audit::crc::crc32_ogg_page(&auxiliary_header);
    auxiliary_header[22..26].copy_from_slice(&crc.to_le_bytes());

    let mut auxiliary_end = page(serial, 0, false, &[]);
    auxiliary_end[5] = 4;
    auxiliary_end[18..22].copy_from_slice(&1u32.to_le_bytes());
    let crc = crate::audit::crc::crc32_ogg_page(&auxiliary_end);
    auxiliary_end[22..26].copy_from_slice(&crc.to_le_bytes());

    let segments_end = 27 + usize::from(original[26]);
    let first_page_end = segments_end
        + original[27..segments_end]
            .iter()
            .map(|&len| usize::from(len))
            .sum::<usize>();
    let split = if auxiliary_first { 0 } else { first_page_end };
    let (beginning, rest) = original.split_at(split);
    let mut bytes = beginning.to_vec();
    bytes.extend_from_slice(&auxiliary_header);
    bytes.extend_from_slice(rest);
    bytes.extend_from_slice(&auxiliary_end);
    bytes
}

#[test]
fn a_leading_ogg_auxiliary_stream_does_not_hide_flac_metadata_or_artwork() {
    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let bytes = with_auxiliary_stream(original, true);
    let fixture = super::super::test_support::BinaryFile::new("oga", &bytes);
    for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "flac");
        assert_eq!(tags.properties.duration_ms, Some(1000));
        assert_eq!(tags.first("title"), Some("Ogg catalogue reference"));
        assert!(tags.has_embedded_art);
    }
    let pictures = flac_pictures(&mut File::open(fixture.path()).unwrap());
    assert_eq!(pictures.unwrap().unwrap().len(), 1);
}

#[test]
fn grouped_vorbis_keeps_metadata_without_treating_the_final_granule_as_length() {
    let original = include_bytes!("../../tests/fixtures/track.ogg");
    let ordinary = super::super::test_support::BinaryFile::new("ogg", original)
        .read()
        .unwrap();
    assert!(ordinary.first("title").is_some());
    assert!(ordinary.properties.duration_ms.is_some());
    for auxiliary_first in [false, true] {
        let bytes = with_auxiliary_stream(original, auxiliary_first);
        let fixture = super::super::test_support::BinaryFile::new("ogg", &bytes);
        let tags = fixture.read().unwrap();
        assert_eq!(tags.properties.codec, "vorbis");
        assert_eq!(tags.first("title"), ordinary.first("title"));
        assert_eq!(tags.properties.sample_rate, ordinary.properties.sample_rate);
        assert_eq!(tags.properties.duration_ms, None);
    }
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
    let packets = reassemble_packets(&pages, 7, 2, false);
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0], b"\x01vorbis-ident");
    assert_eq!(packets[1].len(), 265);
}

#[test]
fn packet_reassembly_requires_a_real_boundary_at_eof_and_after_a_broken_continuation() {
    let prefix = [b'x'; 255];
    let head = page(7, 0, false, &[b"id", &prefix]);
    let pages = parse_pages(&head);
    assert_eq!(reassemble_packets(&pages, 7, 2, false), [b"id".to_vec()]);
    assert_eq!(
        reassemble_packets(&pages, 7, 2, true),
        [b"id".to_vec(), prefix.to_vec()]
    );

    let data = [head, page(7, 0, false, &[b"next"])].concat();
    assert_eq!(
        reassemble_packets(&parse_pages(&data), 7, 2, false),
        [b"id".to_vec(), b"next".to_vec()]
    );

    let data = [
        page(7, 0, false, &[b"id", &prefix]),
        page(9, 0, false, &[b"other stream"]),
        page(7, 0, true, &[b"end", b"extra"]),
    ]
    .concat();
    assert_eq!(
        reassemble_packets(&parse_pages(&data), 7, 2, false),
        [b"id".to_vec(), [&prefix[..], b"end"].concat()]
    );
}

#[test]
fn an_orphan_ogg_continuation_cannot_become_a_metadata_packet() {
    let prefix = [b'x'; 255];
    let data = [
        page(7, u64::MAX, true, &[&prefix]),
        page(7, 0, true, &[b"orphan suffix", b"next"]),
    ]
    .concat();
    assert_eq!(
        reassemble_packets(&parse_pages(&data), 7, 1, false),
        [b"next".to_vec()]
    );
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
fn ogg_duration_ignores_negative_granule_positions() {
    let invalid = [i64::MIN, -2, -1].map(|granule| page(7, granule as u64, false, &[b"a"]));
    assert_eq!(last_granule(&invalid.concat(), 7), None);

    let mut with_timing = page(7, 44_100, false, &[b"a"]);
    with_timing.extend(invalid.concat());
    assert_eq!(last_granule(&with_timing, 7), Some(44_100));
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
    let granule = last_granule(&bytes, 7).unwrap();
    assert_eq!(granule, samples);
    assert_eq!(duration_ms(granule, 48_000), Some(samples / 48));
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
    assert_eq!(last_granule(&bytes, 7), Some(48_000));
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
    let tail_start = bytes.len().saturating_sub(TAIL_WINDOW);
    assert_eq!(last_granule(&bytes[tail_start..], 7), Some(48_000));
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
    let tail_start = bytes.len().saturating_sub(TAIL_WINDOW);
    assert_eq!(last_granule(&bytes[tail_start..], 7), Some(48_000));
}

#[test]
fn ogg_flac_unknown_header_count_and_unknown_total_use_bounded_comments_and_tail() {
    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(original);
    let packets = reassemble_packets(&pages, pages[0].serial, 2, false);
    let mut comments = packets[1].clone();
    let vendor_len = u32::from_le_bytes(comments[4..8].try_into().unwrap()) as usize;
    let count = &mut comments[8 + vendor_len..12 + vendor_len];
    let new_count = u32::from_le_bytes((&*count).try_into().unwrap()) + 1;
    count.copy_from_slice(&new_count.to_le_bytes());
    let text = b"__opus_pre_skip=44100";
    comments.extend_from_slice(&(text.len() as u32).to_le_bytes());
    comments.extend_from_slice(text);
    let block_size = (comments.len() - 4) as u32;
    comments[1..4].copy_from_slice(&block_size.to_be_bytes()[1..]);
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
            page(7, 0, false, &[&comments]),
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
fn ogg_flac_requires_a_completed_comment_packet_at_eof() {
    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(original);
    let mut identification = reassemble_packets(&pages, pages[0].serial, 1, false).remove(0);
    identification[7..9].copy_from_slice(&1u16.to_be_bytes());

    let title = b"TITLE=Packet boundary";
    let vendor = vec![b'x'; 255 - 4 - 12 - title.len()];
    let mut comment = vec![0x84, 0, 0, 251];
    comment.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    comment.extend_from_slice(&vendor);
    comment.extend_from_slice(&1u32.to_le_bytes());
    comment.extend_from_slice(&(title.len() as u32).to_le_bytes());
    comment.extend_from_slice(title);
    assert_eq!(comment.len(), 255);

    let mut bytes = page(7, 0, false, &[&identification]);
    bytes.extend(page(7, u64::MAX, false, &[&comment]));
    let truncated = super::super::test_support::BinaryFile::new("oga", &bytes);
    for result in [truncated.read(), truncated.read_from_file()] {
        assert!(matches!(
            result,
            Err(TagError::Malformed("missing Ogg FLAC metadata"))
        ));
    }

    bytes.extend(page(7, 0, true, &[b""]));
    let complete = super::super::test_support::BinaryFile::new("oga", &bytes);
    for tags in [complete.read().unwrap(), complete.read_from_file().unwrap()] {
        assert_eq!(tags.first("title"), Some("Packet boundary"));
        assert_eq!(tags.properties.duration_ms, Some(1000));
    }
}

#[test]
fn ogg_flac_admits_padding_before_comments_and_streams_without_comments() {
    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(original);
    let mut headers = reassemble_packets(&pages, pages[0].serial, 2, false);
    let mut comment = headers.pop().unwrap();
    comment[0] |= 0x80;
    let mut identification = headers.pop().unwrap();

    for with_comments in [false, true] {
        let count = if with_comments { 2u16 } else { 1u16 };
        identification[7..9].copy_from_slice(&count.to_be_bytes());
        let padding = [if with_comments { 1 } else { 0x81 }, 0, 0, 0];
        let mut bytes = page(7, 0, false, &[&identification]);
        bytes.extend(page(7, 0, false, &[&padding]));
        if with_comments {
            bytes.extend(page(7, 0, false, &[&comment]));
        }
        let fixture = super::super::test_support::BinaryFile::new("oga", &bytes);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.properties.sample_rate, Some(44_100));
            assert_eq!(tags.properties.bit_depth, Some(16));
            assert_eq!(tags.properties.duration_ms, Some(1000));
            assert_eq!(
                tags.first("title"),
                with_comments.then_some("Ogg catalogue reference")
            );
        }
    }

    identification[7..9].copy_from_slice(&1u16.to_be_bytes());
    let truncated = [
        page(7, 0, false, &[&identification]),
        page(7, 0, false, &[&[0x81, 0, 0, 1]]),
    ]
    .concat();
    let fixture = super::super::test_support::BinaryFile::new("oga", &truncated);
    assert!(matches!(
        fixture.read(),
        Err(TagError::Malformed("missing Ogg FLAC metadata"))
    ));
}

#[test]
fn ogg_flac_cover_discovery_requires_complete_packets_and_nonempty_picture_data() {
    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(original);
    let headers = reassemble_packets(&pages, pages[0].serial, 2, false);
    let mut comments = headers[1].clone();
    comments[0] &= 0x7f;
    let png = include_bytes!("../../tests/fixtures/images/rgba.png");
    let picture = |payload: &[u8], image_size: u32, extra_packet_bytes: u32| {
        let mime = b"image/png";
        let mut body = 3u32.to_be_bytes().to_vec();
        body.extend_from_slice(&(mime.len() as u32).to_be_bytes());
        body.extend_from_slice(mime);
        for field in [0u32, 1, 1, 32, 0, image_size] {
            body.extend_from_slice(&field.to_be_bytes());
        }
        body.extend_from_slice(payload);
        let mut packet = vec![6];
        packet.extend_from_slice(&(body.len() as u32 + extra_packet_bytes).to_be_bytes()[1..]);
        packet.extend(body);
        packet
    };
    let valid = picture(png, png.len() as u32, 0);
    let empty = picture(b"", 0, 0);
    let short_image = picture(png, png.len() as u32 + 1, 0);
    let short_packet = picture(png, png.len() as u32, 1);
    for (mut pictures, expected) in [
        (vec![empty.clone()], false),
        (vec![short_image.clone()], false),
        (vec![short_packet.clone()], false),
        (vec![empty, short_image, short_packet, valid.clone()], true),
        (vec![valid], true),
    ] {
        let mut identification = headers[0].clone();
        identification[7..9].copy_from_slice(&((pictures.len() + 1) as u16).to_be_bytes());
        let mut file = page(7, 0, false, &[&identification]);
        file.extend(page(7, 0, false, &[&comments]));
        pictures.last_mut().unwrap()[0] |= 0x80;
        for packet in pictures {
            file.extend(page(7, 0, false, &[&packet]));
        }
        let fixture = super::super::test_support::BinaryFile::new("oga", &file);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.first("title"), Some("Ogg catalogue reference"));
            assert_eq!(tags.has_embedded_art, expected);
        }
        let mut opened = File::open(fixture.path()).unwrap();
        let images = flac_pictures(&mut opened).unwrap().unwrap();
        assert_eq!(images.len(), usize::from(expected));
        assert_eq!(std::fs::read(fixture.path()).unwrap(), file);
    }
}

#[test]
fn ogg_flac_extraction_reads_embedded_vorbis_picture_comments() {
    use lofty::picture::{MimeType, Picture, PictureInformation, PictureType};

    let original = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(original);
    let mut identification = reassemble_packets(&pages, pages[0].serial, 1, false).remove(0);
    identification[7..9].copy_from_slice(&1u16.to_be_bytes());

    let png = include_bytes!("../../tests/fixtures/images/rgba.png");
    let encode = |mime, bytes: &[u8]| {
        Picture::unchecked(bytes.to_vec())
            .mime_type(mime)
            .pic_type(PictureType::CoverFront)
            .build()
            .as_flac_bytes(PictureInformation::default(), true)
    };
    let embedded = encode(MimeType::Png, png);
    let linked = encode(
        MimeType::Unknown("-->".to_owned()),
        b"https://example.invalid/cover.png",
    );
    let mut comment = 0u32.to_le_bytes().to_vec();
    comment.extend_from_slice(&3u32.to_le_bytes());
    for data in [b"invalid base64!".as_slice(), &linked, &embedded] {
        let name = b"MeTaDaTa_Block_Picture=";
        comment.extend_from_slice(&((name.len() + data.len()) as u32).to_le_bytes());
        comment.extend_from_slice(name);
        comment.extend_from_slice(data);
    }
    let mut packet = vec![0x84];
    packet.extend_from_slice(&(comment.len() as u32).to_be_bytes()[1..]);
    packet.extend(comment);
    let mut lacing: Vec<_> = packet.chunks(255).collect();
    if packet.len().is_multiple_of(255) {
        lacing.push(&[]);
    }
    let file = [
        page(7, 0, false, &[&identification]),
        page(7, 0, false, &lacing),
    ]
    .concat();
    let fixture = super::super::test_support::BinaryFile::new("oga", &file);
    assert!(fixture.read().unwrap().has_embedded_art);
    assert_eq!(
        crate::artwork::pictures(fixture.path()).unwrap(),
        [(crate::coverart::Kind::Front, png.to_vec())]
    );
}

#[test]
fn ogg_flac_mapping_rejects_inconsistent_identification_without_invented_properties() {
    let bytes = include_bytes!("../../../aede-audio/tests/fixtures/ogg-flac/mono16.oga");
    let pages = parse_pages(bytes);
    let packet = reassemble_packets(&pages, pages[0].serial, 1, false).remove(0);
    for (at, value) in [(5, 2), (9, b'X'), (13, 1), (16, 33)] {
        let mut packet = packet.clone();
        packet[at] = value;
        assert!(flac_mapping::header_packets(&packet).is_err());
    }
}

#[test]
fn m0_audit_opus_absolute_granule_origins_do_not_become_extra_programme_duration() {
    use symphonia::core::{formats::FormatOptions, probe::Hint};

    let mut failures = Vec::new();
    for (name, original) in [
        (
            "mono",
            include_bytes!("../../tests/fixtures/track.opus").as_slice(),
        ),
        (
            "stereo",
            include_bytes!("../../../aede-audio/tests/fixtures/opus-stereo.opus").as_slice(),
        ),
    ] {
        let pages = parse_pages(original);
        let head = reassemble_packets(&pages, pages[0].serial, 1, false).remove(0);
        assert!(head.starts_with(b"OpusHead"));
        let channels = u16::from(head[9]);
        let pre_skip = u64::from(u16::from_le_bytes([head[10], head[11]]));
        let mut baseline_frames = None;
        for origin in [0_u64, 480_000] {
            let mut bytes = original.to_vec();
            let mut at = 0;
            let mut page_index = 0;
            while at < bytes.len() {
                assert_eq!(&bytes[at..at + 4], b"OggS");
                let segments = usize::from(bytes[at + 26]);
                let table_end = at + 27 + segments;
                let end = table_end
                    + bytes[at + 27..table_end]
                        .iter()
                        .map(|n| usize::from(*n))
                        .sum::<usize>();
                assert!(end <= bytes.len());
                if page_index >= 2 {
                    let granule = u64::from_le_bytes(bytes[at + 6..at + 14].try_into().unwrap());
                    assert_ne!(granule, u64::MAX);
                    bytes[at + 6..at + 14]
                        .copy_from_slice(&granule.checked_add(origin).unwrap().to_le_bytes());
                } else {
                    assert_eq!(&bytes[at + 6..at + 14], &[0; 8]);
                }
                let crc = crate::audit::crc::crc32_ogg_page(&bytes[at..end]);
                bytes[at + 22..at + 26].copy_from_slice(&crc.to_le_bytes());
                assert_eq!(crate::audit::crc::crc32_ogg_page(&bytes[at..end]), crc);
                // Only absolute timestamps and their CRCs change. Preserve the
                // entire lacing table and every actual compressed audio word.
                assert_eq!(&bytes[at + 27..end], &original[at + 27..end]);
                at = end;
                page_index += 1;
            }
            assert_eq!(page_index, 4);
            let fixture = super::super::test_support::BinaryFile::new("opus", &bytes);
            // Reuse the existing container inspector, without constructing a
            // decoder or admitting the native player's nonzero-start profile.
            let probe = aede_audio::decode::probe_file(
                File::open(fixture.path()).unwrap(),
                &Hint::new(),
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(probe.params.start_ts, origin, "{name}");
            assert_eq!(probe.params.sample_rate, Some(48_000));
            let programme_frames = probe
                .params
                .n_frames
                .unwrap()
                .checked_sub(pre_skip)
                .unwrap();
            if origin == 0 {
                baseline_frames = Some(programme_frames);
                assert_eq!(duration_ms(programme_frames, 48_000), Some(1_000));
            }
            assert_eq!(
                Some(programme_frames),
                baseline_frames,
                "{name}: unchanged encoded programme"
            );
            drop(probe);
            let mut file = File::open(fixture.path()).unwrap();
            for (reader, result) in [
                ("path", fixture.read()),
                ("descriptor", fixture.read_from_file()),
                ("native", read(&mut file, bytes.len() as u64)),
            ] {
                let tags = result
                    .unwrap_or_else(|error| panic!("{name} origin={origin}/{reader}: {error}"));
                assert_eq!(tags.properties.codec, "opus");
                assert_eq!(tags.properties.sample_rate, Some(48_000));
                assert_eq!(tags.properties.channels, Some(channels));
                assert_eq!(tags.properties.bit_depth, None);
                assert!(!tags.properties.lossless);
                if tags.properties.duration_ms != Some(1_000) {
                    failures.push(format!("{name} origin={origin}/{reader}: duration {:?}, expected the unchanged one-second programme", tags.properties.duration_ms));
                }
                let catalog = crate::model::build(
                    vec![crate::model::ScannedFile {
                        path: fixture.path().to_str().unwrap().into(),
                        size: bytes.len() as u64,
                        mtime: 1,
                        tags,
                        folder_cover: None,
                        sidecar: None,
                        integrity: None,
                        fingerprint: None,
                    }],
                    Vec::new(),
                    1,
                    &[],
                );
                if catalog.tracks[0].duration_ms != Some(1_000) {
                    failures.push(format!(
                        "{name} origin={origin}/{reader}: absolute origin leaked into the catalogue"
                    ));
                }
            }
            assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_opus_duration_belongs_to_the_identified_logical_stream() {
    let original = include_bytes!("../../tests/fixtures/track.opus");
    let mut failures = Vec::new();
    for (first_serial, second_serial) in [(1_u32, 9_u32), (9, 1)] {
        let mut bytes = Vec::new();
        let mut at = 0;
        while at < original.len() {
            let segments = usize::from(original[at + 26]);
            let table_end = at + 27 + segments;
            let end = table_end
                + original[at + 27..table_end]
                    .iter()
                    .map(|&n| usize::from(n))
                    .sum::<usize>();
            for serial in [first_serial, second_serial] {
                let mut page = original[at..end].to_vec();
                page[14..18].copy_from_slice(&serial.to_le_bytes());
                if serial == second_serial && page[5] & 4 != 0 {
                    let granule = u64::from_le_bytes(page[6..14].try_into().unwrap());
                    // Trim one more millisecond from the second stream's last
                    // packet, retaining its original encoded bytes.
                    page[6..14].copy_from_slice(&(granule - 48).to_le_bytes());
                }
                let crc = crate::audit::crc::crc32_ogg_page(&page);
                page[22..26].copy_from_slice(&crc.to_le_bytes());
                assert_eq!(&page[27..], &original[at + 27..end]);
                bytes.extend(page);
            }
            at = end;
        }
        let fixture = super::super::test_support::BinaryFile::new("opus", &bytes);
        let probe = aede_audio::decode::probe_file(
            File::open(fixture.path()).unwrap(),
            &symphonia::core::probe::Hint::new(),
            &symphonia::core::formats::FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
        )
        .unwrap();
        for (serial, expected) in [(first_serial, 1_000), (second_serial, 999)] {
            let params = &probe
                .format
                .tracks()
                .iter()
                .find(|t| t.id == serial)
                .unwrap()
                .codec_params;
            let frames = params.n_frames.unwrap() - u64::from(params.delay.unwrap());
            assert_eq!(duration_ms(frames, 48_000), Some(expected));
        }
        drop(probe);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            if tags.properties.duration_ms != Some(1_000) {
                failures.push(format!("first serial={first_serial}, second={second_serial}: {:?}, expected the first stream's one second", tags.properties.duration_ms));
            }
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
