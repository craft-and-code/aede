use super::*;

#[test]
fn aiff_and_aifc_require_a_complete_common_chunk() {
    let common = [
        0, 1, 0, 0, 0, 1, 0, 16, 0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0,
    ];
    for (form, extension, size) in [(b"AIFF", "aiff", 16), (b"AIFC", "aifc", 18)] {
        for (chunk, payload, expected) in [
            (b"COMM", &common[..size], "truncated AIFF common chunk"),
            (b"SSND", &[0; 8][..], "missing AIFF common chunk"),
        ] {
            let mut bytes = b"FORM".to_vec();
            bytes.extend((12 + payload.len() as u32).to_be_bytes());
            bytes.extend(form);
            bytes.extend(chunk);
            bytes.extend((payload.len() as u32).to_be_bytes());
            bytes.extend(payload);
            let fixture = super::super::test_support::BinaryFile::new(extension, &bytes);
            for result in [fixture.read(), fixture.read_from_file()] {
                assert!(
                    matches!(&result, Err(TagError::Malformed(reason)) if *reason == expected),
                    "{form:?}: {result:?}"
                );
            }
        }
    }
}

#[test]
fn aiff_unrepresentable_clocks_remain_unknown_without_losing_other_metadata() {
    let fixtures: &[(&str, &[u8])] = &[
        ("aiff", include_bytes!("../../tests/fixtures/track.aiff")),
        (
            "aifc",
            include_bytes!("../../../aede-audio/tests/fixtures/format-parity/float64.aifc"),
        ),
    ];
    // Explicit extended80 encodings: 2^32, 2^1024, 1/4, -44100, infinity and NaN.
    let invalid = [
        [0x40, 0x1f, 0x80, 0, 0, 0, 0, 0, 0, 0],
        [0x43, 0xff, 0x80, 0, 0, 0, 0, 0, 0, 0],
        [0x3f, 0xfd, 0x80, 0, 0, 0, 0, 0, 0, 0],
        [0xc0, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0],
        [0x7f, 0xff, 0x80, 0, 0, 0, 0, 0, 0, 0],
        [0x7f, 0xff, 0xc0, 0, 0, 0, 0, 0, 0, 0],
        [0; 10],
    ];
    let mut failures = Vec::new();
    for (extension, original) in fixtures {
        let source = super::super::test_support::BinaryFile::new(extension, original);
        let baseline = source.read().unwrap();
        assert!(baseline.properties.sample_rate.is_some());
        assert!(baseline.properties.duration_ms.is_some());
        assert!(baseline.properties.bitrate_kbps.is_some());
        for tags in [
            read_container(original, read_aiff).unwrap(),
            source.read_from_file().unwrap(),
        ] {
            assert_eq!(tags.properties, baseline.properties);
            assert_eq!(tags.fields, baseline.fields);
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), *original);
        let mut offset = 12;
        while &original[offset..offset + 4] != b"COMM" {
            let size =
                u32::from_be_bytes(original[offset + 4..offset + 8].try_into().unwrap()) as usize;
            offset += 8 + size + size % 2;
        }
        let clock = offset + 16;
        for encoding in invalid {
            let mut bytes = original.to_vec();
            bytes[clock..clock + 10].copy_from_slice(&encoding);
            let source = super::super::test_support::BinaryFile::new(extension, &bytes);
            for (reader, result) in [
                ("native", read_container(&bytes, read_aiff)),
                ("path", source.read()),
                ("descriptor", source.read_from_file()),
            ] {
                let tags = result.unwrap();
                let mut expected = baseline.properties.clone();
                expected.sample_rate = None;
                expected.duration_ms = None;
                expected.bitrate_kbps = None;
                if tags.properties != expected {
                    failures.push(format!(
                        "{extension} {reader} {encoding:02x?}: {:?}",
                        tags.properties
                    ));
                }
                assert_eq!(tags.fields, baseline.fields);
                assert_eq!(tags.has_embedded_art, baseline.has_embedded_art);
            }
            assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
        }
        // The largest integral catalogue clock must remain representable.
        let mut bytes = original.to_vec();
        bytes[clock..clock + 10].copy_from_slice(&[0x40, 0x1e, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
        let source = super::super::test_support::BinaryFile::new(extension, &bytes);
        for tags in [source.read().unwrap(), source.read_from_file().unwrap()] {
            assert_eq!(tags.properties.sample_rate, Some(u32::MAX));
            assert_eq!(tags.properties.duration_ms, Some(0));
            assert_eq!(tags.properties.bit_depth, baseline.properties.bit_depth);
            assert_eq!(tags.properties.channels, baseline.properties.channels);
            assert_eq!(tags.properties.lossless, baseline.properties.lossless);
            assert_eq!(tags.fields, baseline.fields);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn extensible_format(subtype: u32) -> Vec<u8> {
    let mut format = Vec::new();
    format.extend(0xfffeu16.to_le_bytes());
    format.extend(1u16.to_le_bytes());
    format.extend(44_100u32.to_le_bytes());
    format.extend(176_400u32.to_le_bytes());
    format.extend(4u16.to_le_bytes());
    format.extend(32u16.to_le_bytes());
    format.extend(22u16.to_le_bytes());
    format.extend(32u16.to_le_bytes());
    format.extend(4u32.to_le_bytes());
    format.extend(subtype.to_le_bytes());
    format.extend([0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    format
}

fn read_container(
    bytes: &[u8],
    reader: fn(&mut File, u64) -> Result<RawTags, TagError>,
) -> Result<RawTags, TagError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "aede_wav_format_{}_{nonce}_{}.wav",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&path, bytes).unwrap();
    let mut file = File::open(&path).unwrap();
    let result = reader(&mut file, bytes.len() as u64);
    drop(file);
    std::fs::remove_file(path).unwrap();
    result
}

fn read_format(format: &[u8]) -> Result<RawTags, TagError> {
    let mut bytes = b"RIFF".to_vec();
    let padding = format.len() % 2;
    bytes.extend((20 + (format.len() + padding) as u32).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend((format.len() as u32).to_le_bytes());
    bytes.extend(format);
    if padding != 0 {
        bytes.push(0);
    }
    bytes.extend(b"data");
    bytes.extend(0u32.to_le_bytes());
    read_container(&bytes, read_wav)
}

#[test]
fn aifc_floating_pcm_is_uncompressed_audio_not_a_lossy_codec() {
    for (bits, codec) in [(32u16, b"fl32"), (64u16, b"fl64")] {
        let mut common = Vec::new();
        common.extend(1u16.to_be_bytes());
        common.extend(1u32.to_be_bytes());
        common.extend(bits.to_be_bytes());
        common.extend([0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]); // 44100 as extended80
        common.extend(codec);
        common.push(0); // empty Pascal compression description
        let mut body = b"AIFCFVER".to_vec();
        body.extend(4u32.to_be_bytes());
        body.extend(0xa280_5140u32.to_be_bytes());
        body.extend(b"COMM");
        body.extend((common.len() as u32).to_be_bytes());
        body.extend(common);
        body.push(0); // even chunk alignment
        body.extend(b"SSND");
        let sound_size = 8 + usize::from(bits) / 8;
        body.extend((sound_size as u32).to_be_bytes());
        body.extend(vec![0; sound_size]); // offset, block size and one zero-valued sample
        let mut bytes = b"FORM".to_vec();
        bytes.extend((body.len() as u32).to_be_bytes());
        bytes.extend(body);
        let tags = read_container(&bytes, read_aiff).unwrap();
        assert_eq!(tags.properties.codec, std::str::from_utf8(codec).unwrap());
        assert_eq!(tags.properties.bit_depth, Some(bits));
        assert_eq!(tags.properties.sample_rate, Some(44_100));
        assert!(
            tags.properties.lossless,
            "AIFC {bits}-bit floating PCM must be preserved"
        );
    }
}

#[test]
fn extensible_wav_extension_cannot_borrow_its_pad_or_the_next_chunk() {
    let mut format = extensible_format(1);
    format[16..18].copy_from_slice(&23_u16.to_le_bytes());
    assert!(matches!(
        read_format(&format),
        Err(TagError::Malformed("truncated extensible WAV format"))
    ));

    format.push(0);
    let tags = read_format(&format).unwrap();
    assert_eq!(tags.properties.codec, "pcm");
    assert_eq!(tags.properties.bit_depth, Some(32));

    format[16..18].copy_from_slice(&24_u16.to_le_bytes());
    assert!(matches!(
        read_format(&format),
        Err(TagError::Malformed("truncated extensible WAV format"))
    ));
}

#[test]
fn extensible_wav_distinguishes_integer_float_and_compressed_subtypes() {
    for (subtype, expected, lossless) in [
        (1, "pcm", true),
        (3, "pcm_float", true),
        (6, "wav_0x6", false),
    ] {
        let tags = read_format(&extensible_format(subtype)).unwrap();
        assert_eq!(tags.properties.codec, expected);
        assert_eq!(tags.properties.lossless, lossless);
        assert_eq!(tags.properties.bit_depth, lossless.then_some(32));
    }
}

#[test]
fn wav_retains_a_byte_rate_whose_conversion_to_bits_per_second_exceeds_u32() {
    let channels = 512u16;
    let sample_rate = 384_000u32;
    let bits = 32u16;
    let block_align = channels * (bits / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let mut format = 1u16.to_le_bytes().to_vec();
    format.extend(channels.to_le_bytes());
    format.extend(sample_rate.to_le_bytes());
    format.extend(byte_rate.to_le_bytes());
    format.extend(block_align.to_le_bytes());
    format.extend(bits.to_le_bytes());

    let tags = read_format(&format).unwrap();
    assert_eq!(tags.properties.channels, Some(channels));
    assert_eq!(tags.properties.sample_rate, Some(sample_rate));
    assert_eq!(tags.properties.bitrate_kbps, Some(6_291_456));
}

#[test]
fn companded_wav_does_not_report_encoded_word_width_as_pcm_precision() {
    let file = super::super::test_support::BinaryFile::new(
        "wav",
        include_bytes!("../../tests/fixtures/companded-alaw.wav.bin"),
    );
    for tags in [file.read().unwrap(), file.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "wav_0x6");
        assert!(!tags.properties.lossless);
        assert_eq!(tags.properties.known_losslessness(), Some(false));
        assert_eq!(tags.properties.sample_rate, Some(8000));
        assert_eq!(tags.properties.channels, Some(1));
        assert_eq!(tags.properties.duration_ms, Some(50));
        assert_eq!(tags.properties.bit_depth, None);
    }
}

#[test]
fn extensible_wav_does_not_guess_from_the_start_of_a_vendor_guid() {
    let mut format = extensible_format(1);
    format[39] ^= 1;
    let tags = read_format(&format).unwrap();
    assert_eq!(tags.properties.codec, "wav_0xfffe");
    assert!(!tags.properties.lossless);
    assert_eq!(tags.properties.bitrate_kbps, Some(1411));
    assert_eq!(tags.properties.known_losslessness(), None);
    assert_eq!(
        crate::stats::quality_tier(&tags.properties),
        crate::stats::QualityTier::Unknown
    );
}

#[test]
fn truncated_or_undersized_wav_format_is_refused() {
    let format = extensible_format(3);
    for length in [0, 2, 15, 16, 18, 24, 39] {
        assert!(
            read_format(&format[..length]).is_err(),
            "fmt length {length}"
        );
    }
    let mut format = format;
    format[16..18].copy_from_slice(&20u16.to_le_bytes());
    assert!(read_format(&format).is_err());
}

#[test]
fn wav_without_a_format_chunk_is_refused_by_all_metadata_entry_points() {
    let bytes = b"RIFF\x0e\0\0\0WAVEdata\x02\0\0\0\0\0";
    let source = super::super::test_support::BinaryFile::new("wav", bytes);
    for result in [
        read_container(bytes, read_wav),
        source.read(),
        source.read_from_file(),
    ] {
        assert!(matches!(
            result,
            Err(TagError::Malformed("missing WAV format chunk"))
        ));
    }
    assert_eq!(std::fs::read(source.path()).unwrap(), bytes.as_slice());
}

#[test]
fn wav_metadata_requires_one_unambiguous_format_and_data_extent() {
    type Chunk<'a> = (&'a [u8; 4], &'a [u8]);

    let format = extensible_format(1);
    let other_format = extensible_format(6);
    let data = [0; 1764];
    let fmt = (b"fmt ", format.as_slice());
    let audio = (b"data", data.as_slice());
    let cases: [(&[Chunk<'_>], Option<&str>); 4] = [
        (&[fmt, audio], None),
        (&[audio, fmt], None),
        (
            &[fmt, audio, (b"fmt ", other_format.as_slice())],
            Some("duplicate WAV format chunk"),
        ),
        (
            &[fmt, audio, (b"data", &[])],
            Some("duplicate WAV audio data chunk"),
        ),
    ];
    for (chunks, malformed) in cases {
        let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
        for &(name, payload) in chunks {
            bytes.extend_from_slice(name);
            bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            bytes.extend_from_slice(payload);
        }
        let size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        let source = super::super::test_support::BinaryFile::new("wav", &bytes);
        for result in [source.read(), source.read_from_file()] {
            if let Some(reason) = malformed {
                assert!(
                    matches!(&result, Err(TagError::Malformed(found)) if *found == reason),
                    "{result:?}"
                );
            } else {
                let tags = result.unwrap();
                assert_eq!(tags.properties.codec, "pcm");
                assert_eq!(tags.properties.channels, Some(1));
                assert_eq!(tags.properties.duration_ms, Some(10));
            }
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
}

#[test]
fn wav_info_list() {
    let mut data = Vec::new();
    for (id, value) in [(b"INAM", "So What"), (b"IART", "Miles Davis")] {
        data.extend_from_slice(id);
        data.extend_from_slice(&(value.len() as u32).to_le_bytes());
        data.extend_from_slice(value.as_bytes());
        if value.len() % 2 == 1 {
            data.push(0);
        }
    }
    let mut tags = RawTags::default();
    read_info_list(&data, &mut tags);
    assert_eq!(tags.first("title"), Some("So What"));
    assert_eq!(tags.first("artist"), Some("Miles Davis"));

    let mut tags = RawTags::default();
    tags.insert("label", "First");
    tags.insert("musicbrainz_labelid", "first-id");
    tags.insert("musicbrainz_labelid", "orphan-id");
    let mut data = b"IPUB".to_vec();
    data.extend_from_slice(&6u32.to_le_bytes());
    data.extend_from_slice(b"Second");
    read_info_list(&data, &mut tags);
    assert_eq!(tags.all("label"), ["First", "", "Second"]);
    assert_eq!(tags.all("musicbrainz_labelid"), ["first-id", "orphan-id"]);
}

#[test]
fn truncated_info_list_does_not_panic() {
    let mut data = b"INAM".to_vec();
    data.extend_from_slice(&999u32.to_le_bytes()); // dishonest size
    data.extend_from_slice(b"short");
    let mut tags = RawTags::default();
    read_info_list(&data, &mut tags);
    assert!(tags.is_empty());
}

#[test]
fn extensible_pcm_uses_signal_precision_instead_of_container_width() {
    for valid_bits in [16u16, 24, 32] {
        let mut format = extensible_format(1);
        format[18..20].copy_from_slice(&valid_bits.to_le_bytes());
        let tags = read_format(&format).unwrap();
        assert_eq!(tags.properties.bit_depth, Some(valid_bits));
        assert_eq!(tags.properties.is_hi_res(), valid_bits > 16);
        assert_eq!(
            tags.properties.quality_label(),
            format!("PCM {valid_bits}/44.1")
        );
    }
}

#[test]
fn compressed_aifc_does_not_apply_pcm_duration_or_precision_rules() {
    let mut common = Vec::new();
    common.extend(1u16.to_be_bytes());
    common.extend(690u32.to_be_bytes()); // IMA4 packets, each decodes to 64 samples
    common.extend(4u16.to_be_bytes());
    common.extend([0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);
    common.extend(b"ima4\0\0"); // compression type, empty Pascal name and alignment
    let mut body = b"AIFCFVER".to_vec();
    body.extend(4u32.to_be_bytes());
    body.extend(0xa280_5140u32.to_be_bytes());
    body.extend(b"COMM");
    body.extend((common.len() as u32).to_be_bytes());
    body.extend(common);
    body.extend(b"SSND");
    body.extend((8u32 + 690 * 34).to_be_bytes());
    body.extend(vec![0; 8 + 690 * 34]); // offset, block size and IMA4 packets
    body.extend(b"NAME");
    body.extend(14u32.to_be_bytes());
    body.extend(b"Example title\0");
    let mut bytes = b"FORM".to_vec();
    bytes.extend((body.len() as u32).to_be_bytes());
    bytes.extend(body);
    let tags = read_container(&bytes, read_aiff).unwrap();
    assert_eq!(tags.first("title"), Some("Example title"));
    assert_eq!(tags.properties.codec, "ima4");
    assert_eq!(tags.properties.channels, Some(1));
    assert_eq!(tags.properties.sample_rate, Some(44_100));
    assert!(!tags.properties.lossless);
    assert_eq!(tags.properties.duration_ms, None);
    assert_eq!(tags.properties.bit_depth, None);
    assert_eq!(tags.properties.bitrate_kbps, None);
}

#[test]
fn m0_audit_wav_chunk_payload_extents_do_not_borrow_the_optional_alignment_byte() {
    fn pcm(bits: u16) -> Vec<u8> {
        let width = bits / 8;
        let mut bytes = 1_u16.to_le_bytes().to_vec();
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(8_000_u32.to_le_bytes());
        bytes.extend((8_000 * u32::from(width)).to_le_bytes());
        bytes.extend(width.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes
    }
    fn wav(format: &[u8], format_size: u32, data: Option<(u32, usize, bool)>) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend(format_size.to_le_bytes());
        bytes.extend(format);
        if let Some((declared, present, pad)) = data {
            bytes.extend(b"data");
            bytes.extend(declared.to_le_bytes());
            bytes.resize(bytes.len() + present, 0);
            if pad {
                bytes.push(0);
            }
        }
        let length = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        bytes
    }
    let mut failures = Vec::new();
    for (bits, declared, missing, pad) in [
        (16, 16_000_u32, 0_usize, false),
        (16, 16_000, 1, false),
        (16, 16_000, 2, false),
        (8, 8_001, 0, false),
        (8, 8_001, 0, true),
    ] {
        let bytes = wav(
            &pcm(bits),
            16,
            Some((declared, declared as usize - missing, pad)),
        );
        let source = super::super::test_support::BinaryFile::new("wav", &bytes);
        for (reader, result) in [
            ("path", source.read()),
            ("descriptor", source.read_from_file()),
            ("native", read_container(&bytes, read_wav)),
        ] {
            match result {
                Ok(tags) if missing == 0 => {
                    if tags.properties.duration_ms != Some(1_000)
                        || tags.properties.bit_depth != Some(bits)
                    {
                        failures.push(format!("{reader}: complete PCM{bits} data={declared} pad={pad}: {:?}", tags.properties));
                    }
                }
                Ok(tags) if tags.properties.duration_ms.is_some() => failures.push(format!(
                    "{reader}: data missing {missing} bytes must not publish the declared duration: {:?}", tags.properties
                )),
                Err(error) if missing == 0 => failures.push(format!("{reader}: complete PCM{bits} data={declared} pad={pad} refused: {error}")),
                _ => {},
            }
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
    let mut extended_pcm = pcm(16);
    extended_pcm.extend(0_u16.to_le_bytes()); // WAVEFORMATEX cbSize = 0
    for (format, declared, present, expected_bits) in [
        (extended_pcm.clone(), 18_u32, 18_usize, Some(16)),
        (extended_pcm.clone(), 18, 17, None),
        (extended_pcm, 18, 16, None),
        (pcm(16), 16, 15, None),
        (extensible_format(1), 40, 39, None),
    ] {
        let bytes = wav(&format[..present], declared, None);
        let source = super::super::test_support::BinaryFile::new("wav", &bytes);
        for (reader, result) in [
            ("path", source.read()),
            ("descriptor", source.read_from_file()),
            ("native", read_container(&bytes, read_wav)),
        ] {
            match result {
                Ok(tags) if tags.properties.bit_depth != expected_bits => failures.push(format!(
                    "{reader}: fmt declared={declared} present={present} precision must be {expected_bits:?}: {:?}", tags.properties
                )),
                Err(error) if expected_bits.is_some() => failures.push(format!("{reader}: complete format refused: {error}")),
                _ => {},
            }
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
    let mut common = 1_u16.to_be_bytes().to_vec();
    common.extend(44_100_u32.to_be_bytes());
    common.extend(16_u16.to_be_bytes());
    common.extend([0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]); // 44100, extended80
    let mut odd_common = common.clone();
    odd_common.push(0); // retain the reader's tolerated trailing COMM byte
    let mut aifc_common = common.clone();
    aifc_common.extend(b"NONE\0"); // uncompressed, empty Pascal compression name
    for (form, chunk, declared, present, complete) in [
        (*b"AIFF", common.clone(), 18_u32, 18_usize, true),
        (*b"AIFF", common, 18, 17, false),
        (*b"AIFF", odd_common.clone(), 19, 18, false),
        (*b"AIFF", odd_common, 19, 19, true),
        (*b"AIFC", aifc_common, 23, 23, true),
    ] {
        let mut bytes = b"FORM\0\0\0\0".to_vec();
        bytes.extend(form);
        if form == *b"AIFC" {
            bytes.extend(b"FVER");
            bytes.extend(4_u32.to_be_bytes());
            bytes.extend(0xa280_5140_u32.to_be_bytes());
        }
        bytes.extend(b"COMM");
        bytes.extend(declared.to_be_bytes());
        bytes.extend(&chunk[..present]); // complete odd chunks deliberately have no final pad
        let length = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&length.to_be_bytes());
        let source = super::super::test_support::BinaryFile::new("aiff", &bytes);
        for (reader, result) in [
            ("path", source.read()),
            ("descriptor", source.read_from_file()),
            ("native", read_container(&bytes, read_aiff)),
        ] {
            match result {
                Ok(tags) => {
                    let properties = &tags.properties;
                    let expected_bits = complete.then_some(16);
                    let expected_rate = complete.then_some(44_100);
                    let expected_channels = complete.then_some(1);
                    let expected_duration = complete.then_some(1_000);
                    let expected_bitrate = complete.then_some(705);
                    if properties.bit_depth != expected_bits
                        || properties.sample_rate != expected_rate
                        || properties.channels != expected_channels
                        || properties.duration_ms != expected_duration
                        || properties.bitrate_kbps != expected_bitrate
                    {
                        failures.push(format!("{reader}: COMM declared={declared} present={present} complete={complete}: {properties:?}"));
                    }
                }
                Err(error) if complete => failures.push(format!(
                    "{reader}: complete COMM declared={declared} without pad refused: {error}"
                )),
                _ => {}
            }
        }
        assert_eq!(std::fs::read(source.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
