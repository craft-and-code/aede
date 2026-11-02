//! Canonical final device mapping. Source/transport integers and DoP bypass this module.
use crate::dsp::OutputQuantizer;
use cpal::{Sample, SizedSample};
/// Native device word conversion over one callback-owned quantizer.
/// Exact digital zero is kept silent (mute, transport tails and unused speakers);
/// hosts submit those samples without adding TPDF noise or advancing its sequence.
/// This is a silence-gated output policy, not an unconditional noise-floor claim.
pub trait DeviceSample: SizedSample {
    fn from_pcm(value: f32, quantizer: &mut OutputQuantizer) -> Self;
}
macro_rules! integer {
    ($ty:ty,$method:ident) => {
        impl DeviceSample for $ty {
            fn from_pcm(value: f32, quantizer: &mut OutputQuantizer) -> Self {
                if value == 0. {
                    Self::EQUILIBRIUM
                } else {
                    quantizer.$method(value)
                }
            }
        }
    };
}
integer!(i8, i8);
integer!(i16, i16);
integer!(i32, i32);
integer!(i64, i64);
integer!(u8, u8);
integer!(u16, u16);
integer!(u32, u32);
integer!(u64, u64);
impl DeviceSample for cpal::I24 {
    fn from_pcm(value: f32, quantizer: &mut OutputQuantizer) -> Self {
        // Raw quantization is bounded before CPAL's checked 24-bit packing.
        if value == 0. {
            Self::EQUILIBRIUM
        } else {
            Self::from_sample(quantizer.i24(value) << 8)
        }
    }
}
impl DeviceSample for cpal::U24 {
    fn from_pcm(value: f32, quantizer: &mut OutputQuantizer) -> Self {
        if value == 0. {
            Self::EQUILIBRIUM
        } else {
            Self::from_sample(quantizer.u24(value) << 8)
        }
    }
}
impl DeviceSample for f32 {
    fn from_pcm(value: f32, quantizer: &mut OutputQuantizer) -> Self {
        quantizer.floating(value)
    }
}
impl DeviceSample for f64 {
    fn from_pcm(value: f32, quantizer: &mut OutputQuantizer) -> Self {
        f64::from(quantizer.floating(value))
    }
}
#[cfg(test)]
#[path = "device_samples_tests.rs"]
mod tests;
