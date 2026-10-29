use super::*;
use symphonia::core::{formats::FormatOptions, probe::Hint};

#[test]
fn unknown_flac_length_does_not_hide_a_truncated_final_frame() {
    let mut bytes = include_bytes!("../tests/fixtures/format-parity/stereo32.flac").to_vec();
    bytes[21] &= 0xf0;
    bytes[22..42].fill(0); // Legal unknown count and absent MD5.
    let control = crate::test_support::Wave::new(&[], 1);
    std::fs::write(&control.0, &bytes).unwrap();
    let mut decoder = crate::decode::PcmStreamDecoder::open(&control.0).unwrap();
    let mut samples = 0;
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        samples += chunk.len();
    }
    assert_eq!(samples, 1031 * 2);
    for missing in [1, 10] {
        let source = crate::test_support::Wave::new(&[], 1);
        let truncated = &bytes[..bytes.len() - missing];
        std::fs::write(&source.0, truncated).unwrap();
        if let Ok(mut decoder) = crate::decode::PcmStreamDecoder::open(&source.0) {
            loop {
                match decoder.next_chunk() {
                    Ok(Some(_)) => {}
                    Ok(None) => panic!("FLAC completed with {missing} missing bytes"),
                    Err(_) => break,
                }
            }
            assert!(decoder.next_chunk().is_err());
        }
        assert_eq!(std::fs::read(&source.0).unwrap(), truncated);
    }
}

#[test]
fn unknown_flac_length_cannot_skip_a_crc_failure_before_a_valid_frame() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-core/tests/fixtures/track.flac");
    let mut probed = crate::decode::probe_file(
        std::fs::File::open(&path).unwrap(),
        &Hint::new(),
        &FormatOptions::default(),
    )
    .unwrap();
    let first = probed.format.next_packet().unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes
        .windows(first.data.len())
        .position(|w| w == first.data.as_ref())
        .unwrap();
    bytes[at + first.data.len() - 1] ^= 1;
    bytes[21] &= 0xf0;
    bytes[22..42].fill(0);
    let source = crate::test_support::Wave::new(&[], 1);
    std::fs::write(&source.0, &bytes).unwrap();
    let mut decoder = crate::decode::PcmStreamDecoder::open(&source.0).unwrap();
    loop {
        match decoder.next_chunk() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("a bad CRC was silently skipped"),
            Err(_) => break,
        }
    }
    assert!(decoder.next_chunk().is_err());
    assert_eq!(std::fs::read(source.0.as_path()).unwrap(), bytes);
}

#[test]
fn reference_flac_packets_must_contain_exactly_one_complete_frame() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-parity/stereo-flac.mka");
    let original = std::fs::read(&path).unwrap();
    let mut probed = crate::decode::probe_file(
        std::fs::File::open(&path).unwrap(),
        &Hint::new(),
        &FormatOptions {
            enable_gapless: true,
            ..Default::default()
        },
    )
    .unwrap();
    let first = probed.format.next_packet().unwrap();
    let second = probed.format.next_packet().unwrap();
    let mut control =
        crate::decode::make_decoder(&probed.params, &DecoderOptions::default()).unwrap();
    assert!(control.decode(&first).unwrap().frames() > 0);
    assert!(control.decode(&second).unwrap().frames() > 0);
    for suffix in [&[0u8][..], second.data.as_ref()] {
        let mut data = first.data.to_vec();
        data.extend(suffix);
        let combined = Packet::new_from_boxed_slice(
            first.track_id(),
            first.ts(),
            first.dur(),
            data.into_boxed_slice(),
        );
        let mut decoder =
            crate::decode::make_decoder(&probed.params, &DecoderOptions::default()).unwrap();
        assert!(decoder.decode(&combined).is_err());
        assert_eq!(decoder.last_decoded().frames(), 0);
        decoder.reset();
        assert!(decoder.decode(&first).is_err());
        assert_eq!(decoder.finalize().verify_ok, Some(false));
    }
    assert_eq!(std::fs::read(path).unwrap(), original);
}

fn with_channel_fields(fields: &[&str]) -> Vec<u8> {
    let bytes = include_bytes!("../tests/fixtures/format-parity/stereo32.flac");
    let mut out = bytes.to_vec();
    let mut at = 4;
    loop {
        let length = u32::from_be_bytes([0, out[at + 1], out[at + 2], out[at + 3]]) as usize;
        let last = out[at] & 0x80 != 0;
        out[at] &= 0x7f;
        at += 4 + length;
        if last {
            break;
        }
    }
    let mut body = Vec::new();
    body.extend(0u32.to_le_bytes());
    body.extend((fields.len() as u32).to_le_bytes());
    for field in fields {
        body.extend((field.len() as u32).to_le_bytes());
        body.extend(field.as_bytes());
    }
    let mut block = vec![0x84];
    block.extend(&(body.len() as u32).to_be_bytes()[1..]);
    block.extend(body);
    out.splice(at..at, block);
    out
}
#[test]
fn flac_declared_speakers_survive_protected_probing_prefixes_and_codec_initialization() {
    for prefix in [
        vec![],
        b"unrelated prefix".to_vec(),
        b"ID3\x04\0\0\0\0\0\0".to_vec(),
    ] {
        let mut bytes = prefix;
        bytes.extend(with_channel_fields(&[
            "waveformatextensible_channel_mask=0X000C",
        ]));
        let file = crate::test_support::Wave::new(&[], 1);
        std::fs::write(&file.0, &bytes).unwrap();
        let mut decoder = crate::decode::PcmStreamDecoder::open(&file.0).unwrap();
        assert_eq!(decoder.channel_mask, Some(0xc));
        let mut count = 0;
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            count += chunk.len();
        }
        assert_eq!(count, 1031 * 2);
        assert_eq!(std::fs::read(&file.0).unwrap(), bytes);
    }
    for fields in [
        vec!["WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x0"],
        vec!["WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x1"],
        vec![
            "WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0xc",
            "WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x3",
        ],
        vec!["WAVEFORMATEXTENSIBLE_CHANNEL_MASK=€1"],
    ] {
        let file = crate::test_support::Wave::new(&[], 1);
        std::fs::write(&file.0, with_channel_fields(&fields)).unwrap();
        assert!(crate::decode::PcmStreamDecoder::open(&file.0).is_err());
    }
}
