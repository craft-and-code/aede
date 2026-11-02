//! CLI telemetry over the canonical SDK device conversion; no numeric policy lives here.
use aede_audio::device_samples::DeviceSample;
use aede_dsp::{OutputQuantizer, QuantizationMode};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
pub(super) struct SampleConversion {
    quantizer: OutputQuantizer,
    quantized: Arc<AtomicU64>,
}
impl SampleConversion {
    pub(super) fn new(without_effects: bool, quantized: Arc<AtomicU64>) -> Self {
        Self {
            quantizer: OutputQuantizer::new(if without_effects {
                QuantizationMode::PreserveExact
            } else {
                QuantizationMode::Tpdf
            }),
            quantized,
        }
    }
    pub(super) fn convert<T: DeviceSample>(&mut self, sample: f32) -> T {
        let before = self.quantizer.stats().quantized_samples;
        let value = T::from_pcm(sample, &mut self.quantizer);
        let count = self.quantizer.stats().quantized_samples - before;
        if count != 0 {
            self.quantized.fetch_add(count, Ordering::Relaxed);
        }
        value
    }
}
#[cfg(test)]
#[path = "play_sample_conversion_tests.rs"]
mod tests;
