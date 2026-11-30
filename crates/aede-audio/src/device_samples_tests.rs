use super::*;
use crate::dsp::{OutputQuantizer, QuantizationMode};

#[test]
fn pcm32_words_keep_low_bits_through_signed_unsigned_and_wide_device_storage() {
    let mut quantizer = OutputQuantizer::default();
    let mut state = 0x4a19_7d2c_6b85_03e1u64;
    for index in 0..100_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let word = match index {
            0 => i32::MIN,
            1 => i32::MAX,
            2 => 1,
            3 => -1,
            _ => state as i32,
        };
        let pcm = f64::from(word) / 2147483648.;
        assert_eq!(i32::from_pcm(pcm, &mut quantizer), word);
        assert_eq!(
            u32::from_pcm(pcm, &mut quantizer),
            (i64::from(word) + (1_i64 << 31)) as u32
        );
        assert_eq!(i64::from_pcm(pcm, &mut quantizer), i64::from(word) << 32);
        assert_eq!(
            u64::from_pcm(pcm, &mut quantizer),
            ((i128::from(word) << 32) + (1_i128 << 63)) as u64
        );
        assert_eq!(f64::from_pcm(pcm, &mut quantizer).to_bits(), pcm.to_bits());
    }
    assert_eq!(quantizer.stats(), crate::dsp::QuantizationStats::default());
}

#[test]
fn float64_device_mapping_retains_signed_zero_subnormals_and_adjacent_values() {
    let mut quantizer = OutputQuantizer::new(QuantizationMode::Tpdf);
    for word in [
        0,
        1u64 << 63,
        1,
        (1u64 << 63) | 1,
        0.125f64.to_bits() + 1,
        (-0.5f64).to_bits() - 1,
        1f64.to_bits() - 1,
        (-1f64).to_bits() - 1,
    ] {
        assert_eq!(
            f64::from_pcm(f64::from_bits(word), &mut quantizer).to_bits(),
            word
        );
    }
    assert_eq!(quantizer.stats(), crate::dsp::QuantizationStats::default());
    let mut fresh = OutputQuantizer::new(QuantizationMode::Tpdf);
    assert_eq!(
        i16::from_pcm(0.1, &mut quantizer),
        i16::from_pcm(0.1, &mut fresh)
    );
}

#[test]
fn representable_pcm_and_float_sinks_retain_identity_and_integer_endpoints_are_bounded() {
    let mut q = OutputQuantizer::default();
    for raw in [-32768_i16, -123, 0, 123, 32767] {
        let sample = f64::from(raw) / 32768.;
        assert_eq!(i16::from_pcm(sample, &mut q), raw);
        assert_eq!(
            u16::from_pcm(sample, &mut q),
            (i32::from(raw) + 32768) as u16
        );
        assert_eq!(
            f32::from_pcm(sample, &mut q).to_bits(),
            (sample as f32).to_bits()
        );
        assert_eq!(f64::from_pcm(sample, &mut q), sample);
    }
    for raw in [i32::MIN, -(1 << 29) - 1, -1, 0, 1, (1 << 29) + 1, i32::MAX] {
        let sample = f64::from(raw) / 2147483648.;
        assert_eq!(i32::from_pcm(sample, &mut q), raw);
    }
    assert_eq!(i64::from_pcm(-1., &mut q), i64::MIN);
    assert_eq!(i64::from_pcm(1., &mut q), i64::MAX);
    assert_eq!(u64::from_pcm(-1., &mut q), 0);
    assert_eq!(u64::from_pcm(1., &mut q), u64::MAX);
    assert_eq!(
        cpal::I24::from_pcm(-1., &mut q).to_sample::<i32>(),
        i32::MIN
    );
    assert_eq!(
        cpal::I24::from_pcm(1., &mut q).to_sample::<i32>(),
        0x7fffff00
    );
}
#[test]
fn reduced_precision_dither_sequence_does_not_restart_at_callback_boundaries() {
    let input = vec![0.25 / 32768.; 30000];
    let render = |block| {
        let mut q = OutputQuantizer::default();
        input
            .chunks(block)
            .flat_map(|part| {
                part.iter()
                    .map(|v| i16::from_pcm(*v, &mut q))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(render(127), render(4096));
}

#[test]
fn every_native_format_keeps_gated_silence_and_packed_endpoints_safe() {
    let mut q = OutputQuantizer::new(QuantizationMode::Tpdf);
    macro_rules! silent {
        ($ty:ty) => {
            assert_eq!(<$ty>::from_pcm(0., &mut q), <$ty>::EQUILIBRIUM);
        };
    }
    silent!(i8);
    silent!(i16);
    silent!(i32);
    silent!(i64);
    silent!(u8);
    silent!(u16);
    silent!(u32);
    silent!(u64);
    silent!(cpal::I24);
    silent!(cpal::U24);
    assert_eq!(q.stats().quantized_samples, 0);
    assert_eq!(cpal::I24::from_pcm(1., &mut q).inner(), 8388607);
    assert_eq!(cpal::U24::from_pcm(1., &mut q).inner(), 16777215);
    assert_eq!(cpal::I24::from_pcm(-1., &mut q).inner(), -8388608);
    assert_eq!(cpal::U24::from_pcm(-1., &mut q).inner(), 0);
}
