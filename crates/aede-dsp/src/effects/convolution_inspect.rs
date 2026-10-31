//! Bounded inspection off the render thread; decimation retains both signs of every tap.
use super::{Error, Impulse};
use rustfft::num_complex::Complex;
#[derive(Debug)]
pub struct ImpulseInspection {
    pub source_rate: u32,
    pub source_channels: usize,
    pub source_frames: usize,
    pub output_rate: u32,
    pub output_frames: usize,
    pub adaptation_delay_ms: f64,
    pub leading_silence_frames: [usize; 2],
    pub dominant_tap_frames: [usize; 2],
    pub peak_bound: f64,
    /// Each output bin covers [start, end), with left/right extrema in source amplitude units.
    pub envelope: Vec<(usize, usize, [f32; 2], [f32; 2])>,
    pub frequencies_hz: Vec<f64>,
    pub magnitude_db: [Vec<f64>; 2],
}
impl Impulse {
    /// Inspect the exact rate-adapted taps used by the renderer. No coefficient is normalized away.
    pub fn inspect(self: &std::sync::Arc<Self>, rate: u32) -> Result<ImpulseInspection, Error> {
        let prepared = self.at_rate(rate)?;
        let taps = prepared.coefficients();
        let leading =
            std::array::from_fn(|ch| taps.iter().position(|v| v[ch] != 0.).unwrap_or(taps.len()));
        let dominant = std::array::from_fn(|ch| {
            taps.iter().enumerate().fold(0, |best, (i, tap)| {
                if tap[ch].abs() > taps[best][ch].abs() {
                    i
                } else {
                    best
                }
            })
        });
        let bins = taps.len().min(256);
        let envelope = (0..bins)
            .map(|i| {
                let start = i * taps.len() / bins;
                let end = (i + 1) * taps.len() / bins;
                let low = std::array::from_fn(|ch| {
                    taps[start..end]
                        .iter()
                        .map(|v| v[ch])
                        .fold(f32::INFINITY, f32::min)
                });
                let high = std::array::from_fn(|ch| {
                    taps[start..end]
                        .iter()
                        .map(|v| v[ch])
                        .fold(f32::NEG_INFINITY, f32::max)
                });
                (start, end, low, high)
            })
            .collect();
        let frequencies_hz =
            crate::equalizer::display_frequencies(rate, 128).map_err(|_| Error::InvalidProfile)?;
        let mut magnitude_db: [Vec<f64>; 2] = std::array::from_fn(|_| Vec::with_capacity(128));
        for &frequency in &frequencies_hz {
            let step =
                Complex::from_polar(1., -std::f64::consts::TAU * frequency / f64::from(rate));
            let mut z = Complex::new(1., 0.);
            let mut sums = [Complex::new(0., 0.); 2];
            for tap in taps {
                for ch in 0..2 {
                    sums[ch] += z * f64::from(tap[ch]);
                }
                z *= step;
            }
            for ch in 0..2 {
                magnitude_db[ch].push(20. * sums[ch].norm().max(1e-12).log10());
            }
        }
        Ok(ImpulseInspection {
            source_rate: self.sample_rate(),
            source_channels: self.channels(),
            source_frames: self.frames(),
            output_rate: rate,
            output_frames: prepared.frames(),
            adaptation_delay_ms: if rate != self.sample_rate() && self.frames() > 1 {
                32000. / f64::from(self.sample_rate())
            } else {
                0.
            },
            leading_silence_frames: leading,
            dominant_tap_frames: dominant,
            peak_bound: prepared.peak_bound(),
            envelope,
            frequencies_hz,
            magnitude_db,
        })
    }
}
#[cfg(test)]
#[path = "convolution_inspect_tests.rs"]
mod tests;
