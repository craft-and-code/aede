//! One final PCM policy; exact integer/native routes never enter this float adapter.
use crate::TpdfQuantizer;
/// Intent of a float-based output stream, independent of an application or device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuantizationMode {
    /// Preserve values on the destination grid; TPDF only when rounding is necessary.
    #[default]
    PreserveExact,
    /// Dither processed programme samples, including values already on the grid.
    Tpdf,
}
/// Callback-local observations; synthetic digital silence bypasses this converter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuantizationStats {
    pub quantized_samples: u64,
    pub non_finite_samples: u64,
}
/// Continuous final integer conversion, with no allocation, shared state or locking.
/// Mode changes do not reseed the generator. Floating output never consumes dither.
#[derive(Default)]
pub struct OutputQuantizer {
    dither: TpdfQuantizer,
    mode: QuantizationMode,
    stats: QuantizationStats,
}
macro_rules! integer {
    ($method:ident,$ty:ty,$bits:literal,$bias:expr) => {
        pub fn $method(&mut self, sample: f32) -> $ty {
            if !sample.is_finite() {
                self.stats.non_finite_samples = self.stats.non_finite_samples.saturating_add(1);
                return $bias as $ty;
            }
            if self.mode == QuantizationMode::PreserveExact
                && let Some(value) = exact_signed(sample, $bits)
            {
                return (value + $bias) as $ty;
            }
            self.stats.quantized_samples = self.stats.quantized_samples.saturating_add(1);
            self.dither.$method(sample)
        }
    };
}
impl OutputQuantizer {
    pub fn new(mode: QuantizationMode) -> Self {
        Self {
            mode,
            ..Default::default()
        }
    }
    /// Preserve the sequence through policy changes and compatible stream joins.
    pub fn set_mode(&mut self, mode: QuantizationMode) {
        self.mode = mode;
    }
    pub fn stats(&self) -> QuantizationStats {
        self.stats
    }
    /// Floating sinks preserve finite PCM, including full scale and signed zero.
    /// Invalid PCM is silenced and counted instead of reaching an unchecked device conversion.
    pub fn floating(&mut self, sample: f32) -> f32 {
        if sample.is_finite() {
            sample
        } else {
            self.stats.non_finite_samples = self.stats.non_finite_samples.saturating_add(1);
            0.
        }
    }
    integer!(i8, i8, 8, 0);
    integer!(i16, i16, 16, 0);
    integer!(i24, i32, 24, 0);
    integer!(i32, i32, 32, 0);
    integer!(i64, i64, 64, 0);
    integer!(u8, u8, 8, 1_i128 << 7);
    integer!(u16, u16, 16, 1_i128 << 15);
    integer!(u24, u32, 24, 1_i128 << 23);
    integer!(u32, u32, 32, 1_i128 << 31);
    integer!(u64, u64, 64, 1_i128 << 63);
}
fn exact_signed(sample: f32, bits: u32) -> Option<i128> {
    // Scaling by a power of two in f64 retains every f32 bit, even near integer endpoints.
    // +1 is outside signed PCM; a saturating converter must handle that endpoint.
    let half = 1_i128 << (bits - 1);
    let scaled = f64::from(sample) * half as f64;
    ((-1. ..1.).contains(&sample) && scaled.fract() == 0.).then_some(scaled as i128)
}
#[cfg(test)]
#[path = "quantization_tests.rs"]
mod tests;
