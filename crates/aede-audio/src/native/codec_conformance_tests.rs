//! Original vectors exercising public reference-library format contracts.
use super::tests::{Scratch, fixture};
use super::*;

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
fn stereo_ape32_rejects_a_bad_frame_crc_before_publishing_samples() {
    let dir = Scratch::new("stereo32-crc");
    let mut data = fs::read(fixture("stereo32-wide.ape")).unwrap();
    // The single seek entry points to the frame's stored CRC.
    let start = u32::from_le_bytes(data[76..80].try_into().unwrap()) as usize;
    data[start] ^= 1;
    let mut decoder = Decoder::open(&dir.write("damaged.ape", &data))
        .unwrap()
        .unwrap();
    assert!(decoder.next_chunk().is_err());
    assert!(decoder.next_chunk().is_err());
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
