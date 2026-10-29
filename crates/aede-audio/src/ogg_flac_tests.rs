use super::*;
#[test]
fn ogg_flac_real_integer_precisions_keep_independent_pcm_and_exact_frames() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ogg-flac");
    for (name, rate, channels, frames) in [
        ("mono16", 44100, 1, 44100),
        ("surround24", 48000, 6, 10001),
        ("stereo32", 96000, 2, 1031),
    ] {
        let mut decoder = PcmStreamDecoder::open(&root.join(format!("{name}.oga"))).unwrap();
        assert_eq!((decoder.sample_rate, decoder.channels), (rate, channels));
        let expected: Vec<f32> = std::fs::read(root.join(format!("{name}.oga.f32")))
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let mut actual = Vec::new();
        while let Some(block) = decoder.next_chunk().unwrap() {
            actual.extend(block);
        }
        assert_eq!(actual.len(), frames * channels);
        assert_eq!(actual, expected, "{name}");
        assert!(decoder.next_chunk().unwrap().is_none());
    }
}
