//! Original vectors exercising public reference-library format contracts.
use super::tests::{Scratch, fixture};
use super::*;

#[test]
fn ape24_alternating_peaks_decode_without_overflow_or_lost_bits() {
    let path = fixture("alternating24.ape");
    let mut decoder = Decoder::open(&path).unwrap().unwrap();
    assert_eq!(decoder.info().bits, Some(24));
    assert_eq!(decoder.info().channels, 1);
    assert_eq!(decoder.info().sample_rate, 96_000);
    let mut count = 0;
    while let Some(pcm) = decoder.next_chunk_f64_admitted(|| Ok(())).unwrap() {
        for sample in pcm {
            let code = if count & 1 == 0 {
                7_800_001
            } else {
                -7_800_001
            };
            assert_eq!(sample, f64::from(code) / 8_388_608.0, "sample {count}");
            count += 1;
        }
    }
    assert_eq!(count, 2_048);
}

#[test]
fn stereo_ape32_preserves_low_bits_across_a_wide_channel_difference() {
    let path = fixture("stereo32-wide.ape");
    let mut decoder = Decoder::open(&path).unwrap().unwrap();
    assert_eq!(decoder.info().bits, Some(32));
    assert_eq!(decoder.info().channels, 2);
    assert_eq!(decoder.info().sample_rate, 96_000);
    let mut frames = 0;
    while let Some(pcm) = decoder.next_chunk_f64_admitted(|| Ok(())).unwrap() {
        let (stereo, remainder) = pcm.as_chunks::<2>();
        assert!(remainder.is_empty());
        for &pair in stereo {
            let left = f64::from(1_073_741_825 - frames) / 2_147_483_648.0;
            assert_eq!(pair, [left, -left], "frame {frames}");
            frames += 1;
        }
    }
    assert_eq!(frames, 256);
}

#[test]
fn ape24_and_stereo_ape32_reject_bad_frame_crc_before_publishing_samples() {
    let dir = Scratch::new("ape-crc");
    for name in ["alternating24.ape", "stereo32-wide.ape"] {
        let mut data = fs::read(fixture(name)).unwrap();
        // Both single-frame fixtures store their first seek entry at byte 76.
        let start = u32::from_le_bytes(data[76..80].try_into().unwrap()) as usize;
        data[start] ^= 1;
        let mut decoder = Decoder::open(&dir.write(name, &data)).unwrap().unwrap();
        assert!(decoder.next_chunk().is_err(), "{name}");
        assert!(decoder.next_chunk().is_err(), "{name}");
    }
}

#[test]
fn wavpack_float_exponents_are_adapted_to_normalized_pcm() {
    let path = fixture("float32-norm142.wv");
    let before = fs::read(&path).unwrap();
    let mut decoder = Decoder::open(&path).unwrap().unwrap();
    assert_eq!(decoder.info().frames, Some(4));
    assert_eq!(decoder.info().bits, None);
    assert_eq!(
        decoder.next_chunk().unwrap().unwrap(),
        [0.5, -0.5, 0.25, -0.25]
    );
    assert!(decoder.next_chunk().unwrap().is_none());
    assert_eq!(fs::read(path).unwrap(), before);
}
