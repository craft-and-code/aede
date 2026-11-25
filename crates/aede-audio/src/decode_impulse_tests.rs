use super::*;
#[test]
fn flac_coefficients_and_wav_coefficients_have_identical_convolution_and_gain() {
    for (bytes, channels, samples) in [
        (
            &include_bytes!("../tests/fixtures/impulses/mono.flac")[..],
            1,
            vec![0., 0.5, -0.25, 0.125],
        ),
        (
            &include_bytes!("../tests/fixtures/impulses/stereo.flac")[..],
            2,
            vec![0., 0., 0.5, -0.25, 0., 0.125],
        ),
    ] {
        let wav = crate::test_support::Wave::new(&samples, channels);
        let expected = read(&wav.0).unwrap();
        // Deliberately keep the WAV suffix: admission follows bytes, not the filename.
        std::fs::write(&wav.0, bytes).unwrap();
        let actual = read(&wav.0).unwrap();
        assert_eq!(actual, expected);
        let mut a = aede_dsp::effects::Convolver::new(actual);
        let mut b = aede_dsp::effects::Convolver::new(expected);
        let input = [[0.25, -0.5], [0.1, 0.3]];
        assert_eq!(a.push(&input).unwrap(), b.push(&input).unwrap());
        assert_eq!(a.finish().unwrap(), b.finish().unwrap());
    }
}
#[test]
fn flac_import_refuses_truncated_damaged_and_over_budget_filters() {
    let bytes = include_bytes!("../tests/fixtures/impulses/mono.flac");
    let wave = crate::test_support::Wave::new(&[], 1);
    std::fs::write(&wave.0, &bytes[..bytes.len() - 1]).unwrap();
    assert!(read(&wave.0).is_err());
    let mut damaged = bytes.to_vec();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    std::fs::write(&wave.0, damaged).unwrap();
    assert!(read(&wave.0).is_err());
    std::fs::write(
        &wave.0,
        include_bytes!("../tests/fixtures/impulses/too-long.flac"),
    )
    .unwrap();
    assert!(read(&wave.0).unwrap_err().to_string().contains("65536"));
}
#[test]
fn wav_impulse_preserves_gain_and_leading_silence_and_rejects_non_wav() {
    let wave = crate::test_support::Wave::new(&[0., 0.5, -0.25], 1);
    let impulse = read(&wave.0).unwrap();
    assert_eq!(impulse.frames(), 3);
    assert_eq!(impulse.sample_rate(), 48000);
    assert_eq!(impulse.channels(), 1);
    let mut processor = aede_dsp::effects::Convolver::new(impulse);
    assert!(processor.push(&[[1.; 2]]).unwrap().is_empty());
    let response = processor.finish().unwrap();
    assert_eq!(response.len(), 3);
    for (frame, value) in response.iter().zip([0., 0.5, -0.25]) {
        assert!((frame[0] - value).abs() < 1e-7);
        assert_eq!(frame[0], frame[1]);
    }
    let mut truncated = std::fs::read(&wave.0).unwrap();
    truncated.pop();
    std::fs::write(&wave.0, truncated).unwrap();
    assert!(read(&wave.0).is_err());
    std::fs::write(&wave.0, b"not a WAV document").unwrap();
    assert!(read(&wave.0).is_err());
}

#[test]
fn stereo_impulses_retain_independent_gain_and_reject_nonfinite_or_oversized_data() {
    let wave = crate::test_support::Wave::new(&[0.5, -0.25, 0., 0.125], 2);
    let impulse = read(&wave.0).unwrap();
    assert_eq!(impulse.channels(), 2);
    let mut processor = aede_dsp::effects::Convolver::new(impulse);
    processor.push(&[[1.; 2]]).unwrap();
    assert_eq!(processor.finish().unwrap(), &[[0.5, -0.25], [0., 0.125]]);
    let invalid = crate::test_support::Wave::new(&[f32::NAN], 1);
    assert!(read(&invalid.0).is_err());
    let too_long = crate::test_support::Wave::new(&vec![0.; 65537], 1);
    assert!(read(&too_long.0).is_err());
}
