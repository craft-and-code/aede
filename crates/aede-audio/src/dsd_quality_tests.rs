//! THD+N/gain with an independent 20-kHz measurement low-pass, not DAC certification.
use super::{
    Decoder, Profile,
    test_fixtures::{dsf, signal, source},
};
use std::f64::consts::TAU;
fn second_order(rate: u32, frequency: f64, samples: usize) -> Vec<u8> {
    let mut bytes = vec![0; samples.div_ceil(8)];
    let (mut first, mut second, mut previous) = (0., 0., 0.);
    for i in 0..samples {
        first += 0.35 * (TAU * frequency * i as f64 / f64::from(rate)).sin() - previous;
        second += first - previous;
        previous = if second >= 0. { 1. } else { -1. };
        if previous > 0. {
            bytes[i / 8] |= 1 << (i % 8);
        }
    }
    bytes
}
fn measurement_lowpass() -> Vec<f64> {
    let mut taps: Vec<_> = (0..257)
        .map(|i| {
            let n = f64::from(i) - 128.;
            let sinc = if n == 0. {
                40000. / 88200.
            } else {
                (TAU * 20000. / 88200. * n).sin() / (std::f64::consts::PI * n)
            };
            sinc * (0.42 - 0.5 * (TAU * f64::from(i) / 256.).cos()
                + 0.08 * (2. * TAU * f64::from(i) / 256.).cos())
        })
        .collect();
    let dc = taps.iter().sum::<f64>();
    for tap in &mut taps {
        *tap /= dc;
    }
    taps
}
#[test]
fn independent_noise_measurement_filter_keeps_the_tone_and_rejects_ultrasonic_noise() {
    let taps = measurement_lowpass();
    let response = |frequency: f64| {
        let (mut real, mut imaginary) = (0., 0.);
        for (i, tap) in taps.iter().enumerate() {
            let phase = TAU * frequency * i as f64 / 88200.;
            real += tap * phase.cos();
            imaginary += tap * phase.sin();
        }
        real.hypot(imaginary)
    };
    assert!((response(997.) - 1.).abs() < 0.0001);
    assert!(response(32000.) < 0.00001);
}
#[test]
fn dsd_listening_gain_and_audio_band_residual_are_bounded_with_two_independent_modulators() {
    let frames = 16384usize;
    let frequency = 88200. * 185. / frames as f64;
    for rate in [2_822_400, 5_644_800, 11_289_600, 22_579_200] {
        for (order, generator) in [signal, second_order].into_iter().enumerate() {
            let bits = rate as usize / 4;
            let encoded = dsf(&[generator(rate, frequency, bits)], rate, bits as u64, true);
            let file = source(&encoded);
            let mut decoder = Decoder::open(&file.0, Profile::Listening).unwrap();
            let mut pcm = Vec::new();
            while let Some(block) = decoder.next_chunk_f64(|| Ok(())).unwrap() {
                pcm.extend(block);
            }
            assert_eq!(
                pcm.len(),
                (bits as u64).div_ceil(u64::from(rate / 88200)) as usize
            );
            let window = &pcm[1024..1024 + frames];
            let (mut real, mut imaginary) = (0., 0.);
            for (i, sample) in window.iter().enumerate() {
                let phase = TAU * 185. * i as f64 / frames as f64;
                real += sample * phase.cos();
                imaginary += sample * phase.sin();
            }
            real *= 2. / frames as f64;
            imaginary *= 2. / frames as f64;
            let amplitude = real.hypot(imaginary);
            let residual: Vec<_> = window
                .iter()
                .enumerate()
                .map(|(i, sample)| {
                    let phase = TAU * 185. * i as f64 / frames as f64;
                    sample - real * phase.cos() - imaginary * phase.sin()
                })
                .collect();
            let taps = measurement_lowpass();
            let noise = residual
                .windows(taps.len())
                .map(|samples| {
                    samples
                        .iter()
                        .zip(&taps)
                        .map(|(sample, tap)| sample * tap)
                        .sum::<f64>()
                        .powi(2)
                })
                .sum::<f64>()
                / (residual.len() - taps.len() + 1) as f64;
            let thdn = 10. * (noise / (amplitude * amplitude / 2.)).log10();
            assert!(
                (amplitude - 0.35).abs() < 0.003,
                "{rate}: gain amplitude {amplitude}"
            );
            // These floors qualify this low-order synthetic modulator, not commercial DSD.
            let maximum = if order == 0 { -40. } else { -60. };
            assert!(
                thdn < maximum,
                "{rate}, order {}: 20-kHz low-pass residual {thdn} dB",
                order + 1
            );
            assert_eq!(std::fs::read(&file.0).unwrap(), encoded);
        }
    }
}
