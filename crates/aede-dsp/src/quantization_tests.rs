use super::*;
#[test]
fn every_pcm16_word_and_exact_widening_survives_without_dither() {
    let mut q = OutputQuantizer::default();
    for word in i32::from(i16::MIN)..=i32::from(i16::MAX) {
        let sample = word as f64 / 32768.;
        assert_eq!(i32::from(q.i16(sample)), word);
        assert_eq!(q.i24(sample), word << 8);
        assert_eq!(q.i32(sample), word << 16);
        assert_eq!(i32::from(q.u16(sample)) - 32768, word);
        assert_eq!(
            i64::from(q.u24(sample)) - (1_i64 << 23),
            i64::from(word) << 8
        );
        assert_eq!(
            i64::from(q.u32(sample)) - (1_i64 << 31),
            i64::from(word) << 16
        );
    }
    assert_eq!(q.stats(), QuantizationStats::default());
}
#[test]
fn tiny_values_are_unbiased_and_processing_dithers_representable_values() {
    for mode in [QuantizationMode::PreserveExact, QuantizationMode::Tpdf] {
        let mut q = OutputQuantizer::new(mode);
        let mut sum = 0.;
        for _ in 0..100000 {
            sum += f64::from(q.i16(0.25 / 32768.));
        }
        assert!((sum / 100000. - 0.25).abs() < 0.01);
        assert_eq!(q.stats().quantized_samples, 100000);
    }
    let mut q = OutputQuantizer::new(QuantizationMode::Tpdf);
    let mut raw = TpdfQuantizer::new();
    for value in [0., 0.125, -0.25, 0.3, 1., -1.] {
        assert_eq!(q.i16(value), raw.i16(value));
    }
    assert_eq!(q.stats().quantized_samples, 6);
}
#[test]
fn invalid_values_are_counted_and_do_not_advance_dither() {
    let mut q = OutputQuantizer::new(QuantizationMode::Tpdf);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(q.i24(value), 0);
        assert_eq!(q.u64(value), 1_u64 << 63);
        assert_eq!(q.floating(value), 0.);
    }
    assert_eq!(q.stats().non_finite_samples, 9);
    assert_eq!(q.stats().quantized_samples, 0);
    let mut raw = TpdfQuantizer::new();
    assert_eq!(q.i16(0.2), raw.i16(0.2));
}
#[test]
fn wide_endpoints_unsigned_bias_and_last_f64_below_one_are_safe() {
    for mode in [QuantizationMode::PreserveExact, QuantizationMode::Tpdf] {
        let mut q = OutputQuantizer::new(mode);
        assert_eq!(q.i64(-1.), i64::MIN);
        assert_eq!(q.i64(1.), i64::MAX);
        assert_eq!(q.u64(-1.), 0);
        assert_eq!(q.u64(1.), u64::MAX);
        assert_eq!(q.i24(1.), 8388607);
        assert_eq!(q.i24(-1.), -8388608);
        assert_eq!(q.u24(1.), 16777215);
        assert_eq!(q.u24(-1.), 0);
        for value in [f64::MAX, -f64::MAX, f64::from_bits(1_f64.to_bits() - 1)] {
            assert!((-8388608..=8388607).contains(&q.i24(value)));
        }
    }
}
#[test]
fn policy_changes_and_float_output_keep_the_same_continuous_sequence() {
    let mut q = OutputQuantizer::default();
    let mut raw = TpdfQuantizer::new();
    assert_eq!(q.i16(0.25), 8192);
    for value in [-0., 0.25, 1., -1.] {
        assert_eq!(q.floating(value).to_bits(), value.to_bits());
    }
    assert_eq!(q.stats().quantized_samples, 0);
    q.set_mode(QuantizationMode::Tpdf);
    assert_eq!(q.i16(0.1), raw.i16(0.1));
    q.set_mode(QuantizationMode::PreserveExact);
    assert_eq!(q.i16(0.125), 4096);
    assert_eq!(q.i16(0.3), raw.i16(0.3));
    q.set_mode(QuantizationMode::Tpdf);
    assert_eq!(q.i16(0.), raw.i16(0.));
}
