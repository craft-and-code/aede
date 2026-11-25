use super::*;

#[test]
fn neutral_processing_preserves_signal_below_float32_precision() {
    let sample = 0.5_f64 + 2_f64.powi(-40);
    assert_ne!(sample, f64::from(sample as f32));
    let mut samples = [sample, -sample];
    let mut dsp = Dsp::new(PcmFormat::new(48000, 2).unwrap());
    dsp.process(&mut samples).unwrap();
    assert_eq!(samples, [sample, -sample]);
}
