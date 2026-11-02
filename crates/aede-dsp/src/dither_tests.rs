use super::TpdfQuantizer;

#[test]
fn integer_endpoints_and_unsigned_silence_are_bounded() {
    let mut quantizer = TpdfQuantizer::new();
    assert_eq!(quantizer.i16(-1.0), i16::MIN);
    assert_eq!(quantizer.i16(1.0), i16::MAX);
    assert_eq!(quantizer.i24(-1.0), -8_388_608);
    assert_eq!(quantizer.i24(1.0), 8_388_607);
    assert_eq!(quantizer.i32(-1.0), i32::MIN);
    assert_eq!(quantizer.i32(1.0), i32::MAX);
    assert_eq!(quantizer.u16(-1.0), 0);
    assert_eq!(quantizer.u16(1.0), u16::MAX);
    assert_eq!(quantizer.u24(-1.0), 0);
    assert_eq!(quantizer.u24(1.0), 16_777_215);
    assert_eq!(quantizer.u32(-1.0), 0);
    assert_eq!(quantizer.u32(1.0), u32::MAX);
    let below_one = f32::from_bits(1.0_f32.to_bits() - 1);
    for _ in 0..100 {
        assert!(quantizer.i16(below_one) > 0);
        assert!(quantizer.u32(below_one) > 1_u32 << 31);
    }
}

#[test]
fn dither_is_zero_mean_and_decorrelates_zero_level_quantization() {
    let mut quantizer = TpdfQuantizer::new();
    let samples = (0..100_000).map(|_| quantizer.i16(0.0)).collect::<Vec<_>>();
    let mean = samples.iter().map(|value| f64::from(*value)).sum::<f64>() / samples.len() as f64;
    let nonzero = samples.iter().filter(|value| **value != 0).count();
    assert!(mean.abs() < 0.01, "mean {mean}");
    assert!(nonzero > 10_000 && nonzero < 25_000, "nonzero {nonzero}");
    assert!(samples.iter().all(|value| value.abs() <= 1));
}

#[test]
fn dither_sequence_is_continuous_across_blocks() {
    let pcm = (0..10_000)
        .map(|index| (index as f32 * 0.002).sin() * 0.2)
        .collect::<Vec<_>>();
    let mut one = TpdfQuantizer::new();
    let all = pcm
        .iter()
        .map(|sample| one.i16(*sample))
        .collect::<Vec<_>>();
    let mut split = TpdfQuantizer::new();
    let mut chunks = Vec::new();
    for chunk in pcm.chunks(137) {
        chunks.extend(chunk.iter().map(|sample| split.i16(*sample)));
    }
    assert_eq!(all, chunks);
}

#[test]
fn wide_integer_endpoints_and_sub_lsb_values_remain_bounded_and_unbiased() {
    let mut q = TpdfQuantizer::new();
    assert_eq!(q.i64(-1.), i64::MIN);
    assert_eq!(q.i64(1.), i64::MAX);
    assert_eq!(q.u64(-1.), 0);
    assert_eq!(q.u64(1.), u64::MAX);
    let input = (0.25_f64 / 2_f64.powi(63)) as f32;
    let mean = (0..100000).map(|_| q.i64(input) as f64).sum::<f64>() / 100000.;
    assert!((mean - 0.25).abs() < 0.01, "{mean}");
}

#[test]
fn wide_integer_dither_is_not_erased_by_the_float_addition_at_large_amplitudes() {
    for (sample, centre) in [(0.125, 1_i128 << 60), (-0.25, -(1_i128 << 61))] {
        let mut q = TpdfQuantizer::new();
        let mut sum = 0_i128;
        let mut changed = 0;
        for _ in 0..20000 {
            let delta = i128::from(q.i64(sample)) - centre;
            assert!((-1..=1).contains(&delta));
            sum += delta;
            changed += usize::from(delta != 0);
        }
        assert!((sum as f64 / 20000.).abs() < 0.02);
        assert!(
            (4000..6000).contains(&changed),
            "changed samples: {changed}"
        );
    }
}
