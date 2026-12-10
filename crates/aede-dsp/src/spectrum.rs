//! Frequency-band levels for a playback visualizer.

use std::f64::consts::TAU;

use crate::{DspError, PcmFormat};

/// Number of logarithmic display bands between 45 Hz and min(Nyquist, 16 kHz).
pub const SPECTRUM_BANDS: usize = 24;
const WINDOW: usize = 2048;
const INDEPENDENT_CHANNELS: usize = 8;

/// Twenty-four smoothed frequency-band levels from interleaved PCM.
///
/// The values are display levels in `0..=1`, not loudness measurements. Each
/// completed window uses a Hann taper and averages spectral power across up to
/// eight independent channels. Wider count-only formats retain a display mix
/// to bound the analysis window. The source PCM is only read.
pub struct Spectrum {
    format: PcmFormat,
    samples: Vec<[f64; WINDOW]>,
    taper: [f64; WINDOW],
    filled: usize,
    levels: [f64; SPECTRUM_BANDS],
}

impl Spectrum {
    /// Prepare a fresh fixed-format 2048-frame analysis window.
    /// Build this outside the real-time audio callback.
    pub fn new(format: PcmFormat) -> Self {
        let mut taper = [0.0; WINDOW];
        for (index, weight) in taper.iter_mut().enumerate() {
            *weight =
                0.5 * (1.0 - (TAU * index as f64 / (WINDOW - 1) as f64).cos()) / WINDOW as f64;
        }
        let channels = usize::from(format.channels());
        let analyzed = if channels <= INDEPENDENT_CHANNELS {
            channels
        } else {
            1
        };
        Self {
            format,
            samples: vec![[0.0; WINDOW]; analyzed],
            taper,
            filled: 0,
            levels: [0.0; SPECTRUM_BANDS],
        }
    }

    /// Consume complete PCM frames and return the latest completed window.
    ///
    /// Incomplete or non-finite input leaves both smoothing and partially
    /// collected PCM unchanged. A block may complete multiple windows; the
    /// result describes the last one, or `None` if no window completed.
    pub fn push(&mut self, samples: &[f64]) -> Result<Option<[f64; SPECTRUM_BANDS]>, DspError> {
        let channels = usize::from(self.format.channels());
        if !samples.len().is_multiple_of(channels) {
            return Err(DspError::IncompleteFrame);
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(DspError::NonFiniteSample);
        }
        let mut latest = None;
        for frame in samples.chunks_exact(channels) {
            if self.samples.len() == channels {
                for (window, &sample) in self.samples.iter_mut().zip(frame) {
                    window[self.filled] = sample;
                }
            } else {
                let weight = 0.25 / (channels - 1) as f64;
                self.samples[0][self.filled] =
                    0.75 * frame[0] + frame[1..].iter().map(|sample| sample * weight).sum::<f64>();
            }
            self.filled += 1;
            if self.filled == WINDOW {
                self.analyze();
                self.filled = 0;
                latest = Some(self.levels);
            }
        }
        Ok(latest)
    }

    fn analyze(&mut self) {
        let mut real = [0.0; WINDOW];
        let mut imaginary = [0.0; WINDOW];
        let mut power = [0.0; WINDOW / 2];
        for pair in self.samples.chunks(2) {
            for ((out, sample), taper) in real.iter_mut().zip(&pair[0]).zip(&self.taper) {
                *out = sample * taper;
            }
            let stereo = if let Some(right) = pair.get(1) {
                for ((out, sample), taper) in imaginary.iter_mut().zip(right).zip(&self.taper) {
                    *out = sample * taper;
                }
                true
            } else {
                imaginary.fill(0.0);
                false
            };
            fft(&mut real, &mut imaginary);
            for (index, sum) in power.iter_mut().enumerate().skip(1) {
                let bin = real[index].powi(2) + imaginary[index].powi(2);
                *sum += if stereo {
                    // The two mirrored bins of a packed real pair give the
                    // sum of both channel powers without their phase cross-term.
                    let mirror = WINDOW - index;
                    0.5 * (bin + real[mirror].powi(2) + imaginary[mirror].powi(2))
                } else {
                    bin
                };
            }
        }

        let high = (self.format.sample_rate() as f64 / 2.0).min(16_000.0);
        let mut peaks = [0.0_f64; SPECTRUM_BANDS];
        if high > 45.0 {
            let logarithmic_width = (high / 45.0).ln() / SPECTRUM_BANDS as f64;
            let scale = 16.0 / self.samples.len() as f64;
            for (index, power) in power.into_iter().enumerate().skip(1) {
                let hz = index as f64 * self.format.sample_rate() as f64 / WINDOW as f64;
                if !(45.0..=high).contains(&hz) {
                    continue;
                }
                let band =
                    (((hz / 45.0).ln() / logarithmic_width) as usize).min(SPECTRUM_BANDS - 1);
                peaks[band] = peaks[band].max(power * scale);
            }
        }
        for (level, peak) in self.levels.iter_mut().zip(peaks) {
            let target = if peak > 0.0 {
                ((10.0 * peak.log10() + 60.0) / 50.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let retained = if target > *level { 0.25 } else { 0.70 };
            *level = *level * retained + target * (1.0 - retained);
        }
    }
}

fn fft(real: &mut [f64; WINDOW], imaginary: &mut [f64; WINDOW]) {
    let mut swapped = 0;
    for index in 1..WINDOW {
        let mut bit = WINDOW / 2;
        while swapped & bit != 0 {
            swapped ^= bit;
            bit /= 2;
        }
        swapped ^= bit;
        if index < swapped {
            real.swap(index, swapped);
            imaginary.swap(index, swapped);
        }
    }

    let mut span = 2;
    while span <= WINDOW {
        let phase = -TAU / span as f64;
        let (step_imaginary, step_real) = phase.sin_cos();
        for start in (0..WINDOW).step_by(span) {
            let (mut rotation_real, mut rotation_imaginary) = (1.0, 0.0);
            for offset in 0..span / 2 {
                let left = start + offset;
                let right = left + span / 2;
                let right_real =
                    real[right] * rotation_real - imaginary[right] * rotation_imaginary;
                let right_imaginary =
                    real[right] * rotation_imaginary + imaginary[right] * rotation_real;
                real[right] = real[left] - right_real;
                imaginary[right] = imaginary[left] - right_imaginary;
                real[left] += right_real;
                imaginary[left] += right_imaginary;
                let next_real = rotation_real * step_real - rotation_imaginary * step_imaginary;
                rotation_imaginary =
                    rotation_real * step_imaginary + rotation_imaginary * step_real;
                rotation_real = next_real;
            }
        }
        span *= 2;
    }
}

#[cfg(test)]
#[path = "spectrum_tests.rs"]
mod tests;
