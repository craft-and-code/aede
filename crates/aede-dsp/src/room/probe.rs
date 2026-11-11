//! Periodic multisine magnitude measurement; no clock-alignment or absolute SPL claim.
use super::{Error, Measurement, Point};
use rustfft::{FftPlanner, num_complex::Complex};
/// A quiet, periodic, bin-aligned signal; the audio host supplies startup/shutdown ramps.
pub struct Probe {
    pub samples: Vec<f32>,
    bins: Vec<usize>,
    rate: u32,
}
const SIZE: usize = 32768;
impl Probe {
    /// Fixed 48 kHz acquisition keeps input/output clock admission explicit.
    pub fn new() -> Self {
        let rate = 48000;
        let mut bins = Vec::new();
        for i in 0..128 {
            let hz = 24. * 750_f64.powf(f64::from(i) / 127.);
            let bin = (hz * f64::from(SIZE as u32) / f64::from(rate)).round() as usize;
            if bins.last().is_none_or(|last| bin >= last + 4) {
                bins.push(bin);
            }
        }
        let mut samples = vec![0_f32; SIZE];
        for (i, &bin) in bins.iter().enumerate() {
            // Quadratic phases spread peaks deterministically; peak normalization is authoritative.
            let phase = std::f64::consts::PI * (i * i) as f64 / bins.len() as f64;
            for (n, v) in samples.iter_mut().enumerate() {
                *v += (std::f64::consts::TAU * bin as f64 * n as f64 / SIZE as f64 + phase).sin()
                    as f32;
            }
        }
        let peak = samples.iter().fold(0_f32, |a, v| a.max(v.abs()));
        for v in &mut samples {
            *v *= 10_f32.powf(-30. / 20.) / peak;
        }
        Self {
            samples,
            bins,
            rate,
        }
    }
    /// Require microphone calibration coverage at every generated probe frequency.
    pub fn validate_calibration(&self, calibration: &Measurement) -> Result<(), Error> {
        for &bin in &self.bins {
            calibration.at(bin as f64 * f64::from(self.rate) / SIZE as f64)?;
        }
        Ok(())
    }
    /// Average complete Hann windows after device startup. Silence/clip/insufficient SNR refuse.
    pub fn analyze(
        &self,
        samples: &[f32],
        calibration: Option<&Measurement>,
    ) -> Result<Measurement, Error> {
        if samples.len() < SIZE * 2
            || samples.len() > 48000 * 10
            || samples.iter().any(|v| !v.is_finite() || v.abs() >= 0.98)
        {
            return Err(Error::Measurement);
        }
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(SIZE);
        let power = |source: &[f32]| {
            let mut values: Vec<_> = source
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    Complex::new(
                        f64::from(v)
                            * (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / SIZE as f64).cos()),
                        0.,
                    )
                })
                .collect();
            fft.process(&mut values);
            values.iter().map(|v| v.norm_sqr()).collect::<Vec<_>>()
        };
        let reference = power(&self.samples);
        let mut measured = vec![0.; SIZE];
        let mut windows = 0;
        for window in samples.as_chunks::<SIZE>().0 {
            for (a, b) in measured.iter_mut().zip(power(window)) {
                *a += b;
            }
            windows += 1;
        }
        for v in &mut measured {
            *v /= f64::from(windows);
        }
        let mut points = Vec::new();
        for &bin in &self.bins {
            let energy = |p: &[f64]| p[bin - 1] + p[bin] + p[bin + 1];
            let signal = energy(&measured);
            let noise = (measured[bin - 2] + measured[bin + 2]) * 1.5;
            if signal <= 1e-12 || signal < noise * 10. {
                return Err(Error::Measurement);
            }
            let hz = bin as f64 * f64::from(self.rate) / SIZE as f64;
            let calibration = calibration.map(|c| c.at(hz)).transpose()?.unwrap_or(0.);
            points.push(Point {
                hz,
                db: 10. * (signal / energy(&reference)).log10() - calibration,
            });
        }
        Measurement::new(points)
    }
}
impl Default for Probe {
    fn default() -> Self {
        Self::new()
    }
}
#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
