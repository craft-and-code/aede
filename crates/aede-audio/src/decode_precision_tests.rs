use super::*;
#[test]
fn float64_sources_keep_precision_and_the_analysis_adapter_remains_explicit() {
    let value = 0.5 + 2_f64.powi(-40);
    let file = crate::test_support::Wave::new_f64(&[value, -value], 1);
    let mut decoder = PcmStreamDecoder::open(&file.0).unwrap();
    assert_eq!(decoder.next_chunk_f64().unwrap().unwrap(), [value, -value]);
    let mut legacy = PcmStreamDecoder::open(&file.0).unwrap();
    assert_eq!(
        legacy.next_chunk().unwrap().unwrap(),
        [value as f32, -value as f32]
    );
}

#[test]
fn float64_decode_preserves_the_low_bits_of_integer_pcm32() {
    let file = crate::test_support::Wave::new(&[], 1);
    let samples = [(1_i32 << 29) + 1, -(1_i32 << 29) - 1];
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&44_u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&48000_u32.to_le_bytes());
    bytes.extend_from_slice(&192000_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&32_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    for value in samples {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    std::fs::write(&file.0, &bytes).unwrap();
    let mut decoder = PcmStreamDecoder::open(&file.0).unwrap();
    let decoded = decoder.next_chunk_f64().unwrap().unwrap();
    for (actual, original) in decoded.into_iter().zip(samples) {
        assert_eq!(actual, f64::from(original) / 2147483648.);
        assert_ne!(actual, f64::from(actual as f32));
    }
}
