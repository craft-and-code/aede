use super::*;
use std::sync::Arc;
#[test]
fn inspection_retains_actual_gain_leading_silence_and_stereo_response() {
    let impulse = Arc::new(Impulse::new(48000, 2, &[0., 0., 1., -0.5]).unwrap());
    let view = impulse.inspect(48000).unwrap();
    assert_eq!(view.leading_silence_frames, [1, 1]);
    assert_eq!(view.dominant_tap_frames, [1, 1]);
    assert_eq!(view.adaptation_delay_ms, 0.);
    assert!(view.magnitude_db[0].iter().all(|v| v.abs() < 1e-10));
    assert!(
        view.magnitude_db[1]
            .iter()
            .all(|v| (v + 6.020599913).abs() < 1e-8)
    );
}
#[test]
fn every_decimated_tap_is_represented_and_a_silent_ir_has_no_invented_dominant_delay() {
    let mut samples = vec![0.; 65536];
    samples[23456] = 0.8;
    samples[65432] = -0.7;
    let ir = Arc::new(Impulse::new(48000, 1, &samples).unwrap());
    let view = ir.inspect(48000).unwrap();
    assert_eq!(view.envelope.first().unwrap().0, 0);
    assert_eq!(view.envelope.last().unwrap().1, 65536);
    assert!(view.envelope.iter().any(|v| v.3[0] == 0.8));
    assert!(view.envelope.iter().any(|v| v.2[0] == -0.7));
    let silent = Arc::new(Impulse::new(48000, 1, &[0.; 100]).unwrap())
        .inspect(48000)
        .unwrap();
    assert_eq!(silent.leading_silence_frames, [100, 100]);
    assert_eq!(silent.dominant_tap_frames, [0, 0]);
}

#[test]
fn two_tap_response_matches_the_independent_closed_form() {
    let view = Arc::new(Impulse::new(48000, 1, &[1., -0.5]).unwrap())
        .inspect(48000)
        .unwrap();
    for (&hz, &db) in view.frequencies_hz.iter().zip(&view.magnitude_db[0]) {
        let expected = 10. * (1.25 - (std::f64::consts::TAU * hz / 48000.).cos()).log10();
        assert!((db - expected).abs() < 1e-10);
    }
}
#[test]
fn prepared_envelope_matches_the_actual_rendered_impulse_at_a_different_clock() {
    let impulse = Arc::new(Impulse::new(48000, 1, &[0., 1., -0.2]).unwrap());
    let view = impulse.inspect(96000).unwrap();
    let mut renderer = crate::effects::Convolver::new(impulse.at_rate(96000).unwrap());
    let mut output = renderer.push(&[[1., 1.]]).unwrap().to_vec();
    output.extend_from_slice(renderer.finish().unwrap());
    assert_eq!(output.len(), view.output_frames);
    assert_eq!(view.source_frames, 3);
    assert!((view.adaptation_delay_ms - 2. / 3.).abs() < 1e-12);
    for (frame, bin) in output.iter().zip(view.envelope) {
        assert_eq!(bin.1 - bin.0, 1);
        for (value, expected) in frame.iter().zip(bin.3) {
            assert!((value - expected).abs() < 1e-6);
        }
    }
}

#[test]
fn reducing_the_clock_reports_the_delay_at_the_lower_rate() {
    let impulse = Arc::new(Impulse::new(384000, 1, &[1., 0.]).unwrap());
    let view = impulse.inspect(8000).unwrap();
    assert_eq!(view.adaptation_delay_ms, 4.);
    assert_eq!(view.dominant_tap_frames, [32, 32]);
}
