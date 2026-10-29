use super::*;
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
