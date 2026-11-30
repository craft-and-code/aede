//! Streaming 8x polyphase reconstruction; the detector never modifies programme PCM.
use super::Error;
const PHASES: usize = 8;
pub(super) const HISTORY: usize = 64;
/// Oversampled stereo peak estimate, including stored sample peaks and finite tails.
pub type TruePeak = LinkedTruePeak<2>;
/// One linked detector for a fixed number of channels, using the same reconstruction kernel.
pub struct LinkedTruePeak<const N: usize> {
    taps: [[f64; PHASES]; HISTORY],
    delay: [[f64; HISTORY]; N],
    peak: f64,
}
impl<const N: usize> Default for LinkedTruePeak<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> LinkedTruePeak<N> {
    pub fn new() -> Self {
        let mut taps = [[0.; HISTORY]; PHASES];
        let length = PHASES * HISTORY;
        for (p, phase) in taps.iter_mut().enumerate() {
            for (k, tap) in phase.iter_mut().enumerate() {
                let n = k * PHASES + p;
                let x = (n as f64 - (length - 1) as f64 * 0.5) / PHASES as f64;
                let sinc = if x.abs() < 1e-12 {
                    1.
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let angle = std::f64::consts::TAU * n as f64 / (length - 1) as f64;
                *tap = sinc * (0.42 - 0.5 * angle.cos() + 0.08 * (2. * angle).cos());
            }
            let sum: f64 = phase.iter().sum();
            for tap in phase {
                *tap /= sum;
            }
        }
        Self {
            // Independent phase accumulators can be vectorized without
            // reassociating any channel's f64 multiply/add sequence.
            taps: std::array::from_fn(|k| std::array::from_fn(|p| taps[p][k])),
            delay: [[0.; HISTORY]; N],
            peak: 0.,
        }
    }
    /// One frame returns the largest estimate resolved at this input instant.
    pub fn push(&mut self, frame: [f64; N]) -> Result<f64, Error> {
        super::validate(&[frame])?;
        let mut peak = 0_f64;
        for (ch, &value) in frame.iter().enumerate() {
            self.delay[ch].copy_within(0..HISTORY - 1, 1);
            self.delay[ch][0] = value;
            peak = peak.max(value.abs());
            let mut values = [0.; PHASES];
            for (taps, &sample) in self.taps.iter().zip(&self.delay[ch]) {
                for (value, &tap) in values.iter_mut().zip(taps) {
                    *value += tap * sample;
                }
            }
            for value in values {
                peak = peak.max(value.abs());
            }
        }
        self.peak = self.peak.max(peak);
        Ok(peak)
    }
    /// Account for pending interpolation after a finite programme, not at natural joins.
    pub fn finish(&mut self) -> Result<f64, Error> {
        for _ in 0..HISTORY {
            self.push([0.; N])?;
        }
        Ok(self.peak)
    }
    pub fn peak(&self) -> f64 {
        self.peak
    }
    pub fn dbtp(&self) -> f64 {
        if self.peak == 0. {
            f64::NEG_INFINITY
        } else {
            20. * self.peak.log10()
        }
    }
}
#[cfg(test)]
#[path = "peak_tests.rs"]
mod tests;
