use super::*;

#[test]
fn original_bit_crc_matches_independent_polynomial_division() {
    // Divide the full polynomial, including 32 appended zeros. This oracle
    // deliberately does not use the production byte-wise feedback recurrence.
    for input in [vec![], vec![0], vec![1], vec![0xff], (0..=255).collect()] {
        let mut polynomial: Vec<bool> = input
            .iter()
            .flat_map(|b| (0..8).rev().map(move |i| b & (1 << i) != 0))
            .collect();
        let original = polynomial.len();
        polynomial.extend([false; 32]);
        for i in 0..original {
            if polynomial[i] {
                for offset in [0, 1, 28, 32] {
                    polynomial[i + offset] ^= true;
                }
            }
        }
        let expected = polynomial[original..]
            .iter()
            .fold(0u32, |n, b| (n << 1) | u32::from(*b));
        assert_eq!(crc(&input), expected);
    }
}

fn fixture(level: u32) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/dst/stereo{level}.dff"))
}
fn drain(source: &mut super::super::RawSource) -> Result<Vec<u8>, DsdError> {
    let mut result = Vec::new();
    while let Some(block) = source.next_chunk(|| Ok(()))? {
        result.extend(block.bytes);
    }
    Ok(result)
}
#[test]
fn compressed_reference_frames_restore_every_original_bit_at_all_dst_clocks() {
    for level in [64, 128, 256] {
        let path = fixture(level);
        let expected: Vec<u8> = std::fs::read(path.with_extension("dsd"))
            .unwrap()
            .into_iter()
            .map(u8::reverse_bits)
            .collect();
        let mut source = super::super::RawSource::open(&path).unwrap();
        let info = source.info();
        assert_eq!(info.sample_rate, level * 44_100);
        assert_eq!(info.samples, u64::from(level * 44_100 / 75 * 3));
        assert_eq!(drain(&mut source).unwrap(), expected);
        let bytes_per_frame = level as usize * 44_100 / 75 / 8;
        for at in [
            0,
            1,
            bytes_per_frame - 1,
            bytes_per_frame,
            bytes_per_frame + 1,
            bytes_per_frame * 3,
        ] {
            source.seek(at as u64 * 8).unwrap();
            assert_eq!(drain(&mut source).unwrap(), expected[at * 2..]);
        }
    }
}
#[test]
fn dst_checksum_failure_and_cancellation_are_terminal_without_silence_publication() {
    let mut bytes = std::fs::read(fixture(64)).unwrap();
    let at = bytes.windows(4).position(|v| v == b"DSTC").unwrap();
    bytes[at + 12] ^= 1;
    let temp = super::super::test_fixtures::source(&bytes);
    let mut source = super::super::RawSource::open(&temp.0).unwrap();
    assert!(
        source
            .next_chunk(|| Ok(()))
            .err()
            .unwrap()
            .to_string()
            .contains("CRC")
    );
    assert!(source.next_chunk(|| Ok(())).is_err());
    assert!(source.seek(0).is_err());
    let mut source = super::super::RawSource::open(&fixture(64)).unwrap();
    assert!(
        source
            .next_chunk(|| Err(DsdError("cancelled".into())))
            .is_err()
    );
    assert!(source.next_chunk(|| Ok(())).is_err());
}
#[test]
fn dst_structural_count_rate_and_partial_crc_sequences_are_refused() {
    let original = std::fs::read(fixture(64)).unwrap();
    let frte = original.windows(4).position(|v| v == b"FRTE").unwrap();
    for (offset, value) in [(frte + 15, 4), (frte + 17, 74), (frte, b'X')] {
        let mut bytes = original.clone();
        bytes[offset] = value;
        let temp = super::super::test_fixtures::source(&bytes);
        assert!(super::super::RawSource::open(&temp.0).is_err());
    }
    let at = original.windows(4).position(|v| v == b"DSTC").unwrap();
    let mut bytes = original.clone();
    bytes[at..at + 4].copy_from_slice(b"JUNK");
    let temp = super::super::test_fixtures::source(&bytes);
    assert!(super::super::RawSource::open(&temp.0).is_err());
}

#[test]
fn multichannel_dst_and_raw_dsf_keep_each_named_speaker_in_both_pcm_profiles() {
    use super::super::{
        Decoder, Profile, RawSource,
        test_fixtures::{dsf, source},
    };
    for (channels, mask) in [(5, 0x607), (6, 0x60f)] {
        let path = fixture(64).with_file_name(format!("surround{channels}-64.dff"));
        let raw = std::fs::read(path.with_extension("dsd")).unwrap();
        let planes: Vec<Vec<u8>> = (0..channels)
            .map(|c| {
                raw.chunks_exact(channels)
                    .map(|f| f[c].reverse_bits())
                    .collect()
            })
            .collect();
        let mut bits = RawSource::open(&path).unwrap();
        assert_eq!(bits.info().channel_mask, mask);
        assert_eq!(
            drain(&mut bits).unwrap(),
            raw.iter()
                .copied()
                .map(u8::reverse_bits)
                .collect::<Vec<_>>()
        );
        let samples = (raw.len() / channels * 8) as u64;
        let dsf = source(&dsf(&planes, 2_822_400, samples, true));
        for profile in [Profile::Measurement, Profile::Listening] {
            let decode = |path: &std::path::Path| {
                let mut d = Decoder::open(path, profile).unwrap();
                let mut out = Vec::new();
                while let Some(p) = d.next_chunk(|| Ok(())).unwrap() {
                    out.extend(p);
                }
                out
            };
            let actual = decode(&path);
            assert_eq!(actual, decode(&dsf.0));
            for c in 0..channels {
                let mono = source(&super::super::test_fixtures::dsf(
                    &[planes[c].clone()],
                    2_822_400,
                    samples,
                    true,
                ));
                assert_eq!(
                    actual
                        .chunks_exact(channels)
                        .map(|f| f[c])
                        .collect::<Vec<_>>(),
                    decode(&mono.0)
                );
            }
            let stream = if profile == Profile::Listening {
                crate::decode::PcmStreamDecoder::open_for_playback(&path)
            } else {
                crate::decode::PcmStreamDecoder::open(&path)
            }
            .unwrap();
            assert_eq!(stream.channel_mask, Some(mask));
        }
    }
}

#[test]
fn dst_without_optional_crcs_and_with_unknown_chunks_still_restores_original_bits() {
    use super::super::test_fixtures::{chunk, source};
    let original = std::fs::read(fixture(64)).unwrap();
    let dst_at = original.windows(4).position(|v| v == b"FRTE").unwrap() - 12;
    let size = u64::from_be_bytes(original[dst_at + 4..dst_at + 12].try_into().unwrap()) as usize;
    let mut at = dst_at + 12;
    let mut payload = Vec::new();
    while at < dst_at + 12 + size {
        let bytes = u64::from_be_bytes(original[at + 4..at + 12].try_into().unwrap()) as usize;
        let end = at + 12 + bytes + bytes % 2;
        if &original[at..at + 4] != b"DSTC" {
            payload.extend_from_slice(&original[at..end]);
        }
        at = end;
    }
    payload.extend(chunk(b"TEST", b"compatible addition"));
    let mut data = original[..dst_at].to_vec();
    data.extend(chunk(b"DST ", &payload));
    let end = (data.len() - 12) as u64;
    data[4..12].copy_from_slice(&end.to_be_bytes());
    let temp = source(&data);
    let mut reader = super::super::RawSource::open(&temp.0).unwrap();
    let expected: Vec<_> = std::fs::read(fixture(64).with_extension("dsd"))
        .unwrap()
        .into_iter()
        .map(u8::reverse_bits)
        .collect();
    assert_eq!(drain(&mut reader).unwrap(), expected);
}

#[test]
fn dff_itu_surround_roles_are_side_channels_while_dsf_back_roles_remain_back() {
    use super::super::{
        RawSource,
        test_fixtures::{dsf, source},
    };
    for (channels, side_mask, back_mask) in [(5, 0x607, 0x37), (6, 0x60f, 0x3f)] {
        let path = fixture(64).with_file_name(format!("surround{channels}-64.dff"));
        assert_eq!(
            RawSource::open(&path).unwrap().info().channel_mask,
            side_mask
        );
        let file = source(&dsf(&vec![vec![0x69; 8]; channels], 2_822_400, 64, true));
        assert_eq!(
            RawSource::open(&file.0).unwrap().info().channel_mask,
            back_mask
        );
    }
}
