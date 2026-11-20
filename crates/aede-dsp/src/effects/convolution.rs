//! Uniform partitioned overlap-add; buffers depend on the IR, never programme length.
use super::{Error, validate};
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::sync::Arc;
pub(super) const BLOCK: usize = 256;
const FFT: usize = 2 * BLOCK;
/// Maximum decoded taps per channel, including any rate adaptation.
pub const MAX_TAPS: usize = 65536;
/// A finite mono or stereo FIR, captured independently of its source document.
#[derive(Debug)]
pub struct Impulse {
    rate: u32,
    channels: usize,
    taps: Vec<[f32; 2]>,
    bound: f64,
    rate_bound: std::sync::Mutex<Option<(u32, f64)>>,
}
impl PartialEq for Impulse {
    fn eq(&self, other: &Self) -> bool {
        self.rate == other.rate
            && self.channels == other.channels
            && self.taps == other.taps
            && self.bound == other.bound
    }
}
impl Impulse {
    /// Mono coefficients are duplicated to stereo; gain and leading silence are preserved.
    pub fn new(rate: u32, channels: usize, samples: &[f32]) -> Result<Self, Error> {
        if !(8000..=384000).contains(&rate)
            || !(1..=2).contains(&channels)
            || samples.is_empty()
            || !samples.len().is_multiple_of(channels)
            || samples.len() / channels > MAX_TAPS
            || samples.iter().any(|v| !v.is_finite())
        {
            return Err(Error::InvalidProfile);
        }
        let taps: Vec<_> = samples
            .chunks_exact(channels)
            .map(|v| [v[0], v[channels - 1]])
            .collect();
        let bound = (0..2)
            .map(|ch| taps.iter().map(|v| f64::from(v[ch]).abs()).sum::<f64>())
            .fold(0., f64::max);
        if !bound.is_finite() || bound > 1e6 {
            return Err(Error::InvalidProfile);
        }
        Ok(Self {
            rate,
            channels,
            taps,
            bound,
            rate_bound: std::sync::Mutex::new(None),
        })
    }
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn frames(&self) -> usize {
        self.taps.len()
    }
    /// Immutable channel-expanded source coefficients for portable profile serialization.
    pub fn coefficients(&self) -> &[[f32; 2]] {
        &self.taps
    }
    /// Conservative sample-domain L-infinity amplification bound.
    pub fn peak_bound(&self) -> f64 {
        self.bound.max(1.)
    }
    /// Cache only one derived scalar, so repeated gain preparation never resamples the IR.
    pub fn peak_bound_at_rate(self: &Arc<Self>, rate: u32) -> Result<f64, Error> {
        if rate == self.rate {
            return Ok(self.peak_bound());
        }
        if let Some((cached_rate, bound)) =
            *self.rate_bound.lock().map_err(|_| Error::InvalidProfile)?
            && cached_rate == rate
        {
            return Ok(bound);
        }
        let bound = self.at_rate(rate)?.peak_bound();
        *self.rate_bound.lock().map_err(|_| Error::InvalidProfile)? = Some((rate, bound));
        Ok(bound)
    }
    /// Adapt coefficients to the device clock while preserving the DC sum convention.
    pub fn at_rate(self: &Arc<Self>, rate: u32) -> Result<Arc<Self>, Error> {
        if rate == self.rate {
            return Ok(self.clone());
        }
        if !(8000..=384000).contains(&rate) {
            return Err(Error::InvalidProfile);
        }
        // A single sample is a gain operator, independent of sample rate.
        if self.taps.len() == 1 {
            return Self::new(rate, 2, &self.taps[0]).map(Arc::new);
        }
        // Redistribute each coefficient through a finite bandlimited kernel.
        // Keeping both sides adds a documented 32/source-rate delay instead of
        // silently discarding pre-ringing and changing short responses' DC gain.
        let ratio = f64::from(rate) / f64::from(self.rate);
        let half = 32_f64;
        let frames = ((self.taps.len() as f64 - 1. + 2. * half) * ratio).ceil() as usize + 1;
        if frames > MAX_TAPS {
            return Err(Error::InvalidProfile);
        }
        let cutoff = ratio.min(1.);
        let mut output = vec![[0_f64; 2]; frames];
        for (k, tap) in self.taps.iter().enumerate() {
            let center = (k as f64 + half) * ratio;
            let begin = (center - half * ratio).floor().max(0.) as usize;
            let end = ((center + half * ratio).ceil() as usize + 1).min(frames);
            let weight = |index: usize| {
                let distance = (index as f64 - center) / ratio;
                if distance.abs() > half {
                    return 0.;
                }
                let x = std::f64::consts::PI * distance * cutoff;
                let sinc = if x.abs() < 1e-12 { 1. } else { x.sin() / x };
                let phase = std::f64::consts::PI * distance / half;
                cutoff * sinc * (0.42 + 0.5 * phase.cos() + 0.08 * (2. * phase).cos())
            };
            let sum: f64 = (begin..end).map(weight).sum();
            if !sum.is_finite() || sum.abs() < 1e-12 {
                return Err(Error::InvalidProfile);
            }
            for (index, value) in output.iter_mut().enumerate().take(end).skip(begin) {
                let factor = weight(index) / sum;
                for ch in 0..2 {
                    value[ch] += f64::from(tap[ch]) * factor;
                }
            }
        }
        let samples: Vec<_> = output.into_iter().flatten().map(|v| v as f32).collect();
        Self::new(rate, 2, &samples).map(Arc::new)
    }
}
/// Stereo streaming convolution; finish appends the full FIR tail once.
pub struct Convolver {
    impulse: Arc<Impulse>,
    forward: Arc<dyn Fft<f64>>,
    inverse: Arc<dyn Fft<f64>>,
    filters: Vec<[Vec<Complex<f64>>; 2]>,
    history: Vec<[Vec<Complex<f64>>; 2]>,
    at: usize,
    overlap: [Vec<f64>; 2],
    scratch: Vec<Complex<f64>>,
    work: Vec<Complex<f64>>,
    sum: Vec<Complex<f64>>,
    pending: Vec<[f32; 2]>,
    output: Vec<[f32; 2]>,
    input_frames: u64,
    emitted: u64,
    finished: bool,
}
impl Convolver {
    pub fn new(impulse: Arc<Impulse>) -> Self {
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(FFT);
        let inverse = planner.plan_fft_inverse(FFT);
        let mut scratch = vec![
            Complex::default();
            forward
                .get_inplace_scratch_len()
                .max(inverse.get_inplace_scratch_len())
        ];
        let mut filters = Vec::new();
        for block in impulse.taps.chunks(BLOCK) {
            let mut pair = std::array::from_fn(|_| vec![Complex::default(); FFT]);
            for ch in 0..2 {
                for (i, frame) in block.iter().enumerate() {
                    pair[ch][i].re = f64::from(frame[ch]);
                }
                forward.process_with_scratch(&mut pair[ch], &mut scratch);
            }
            filters.push(pair);
        }
        let history = (0..filters.len())
            .map(|_| std::array::from_fn(|_| vec![Complex::default(); FFT]))
            .collect();
        Self {
            impulse,
            forward,
            inverse,
            filters,
            history,
            at: 0,
            overlap: std::array::from_fn(|_| vec![0.; BLOCK]),
            scratch,
            work: vec![Complex::default(); FFT],
            sum: vec![Complex::default(); FFT],
            pending: Vec::with_capacity(BLOCK),
            output: Vec::new(),
            input_frames: 0,
            emitted: 0,
            finished: false,
        }
    }
    /// Prime a fresh FIR with whole input blocks whose output has already been heard.
    /// Only the latest partition history and the overlap for the next block can affect its future.
    pub(super) fn prime_discarded(
        &mut self,
        samples: &[[f32; 2]],
        discard: u64,
    ) -> Result<usize, Error> {
        if self.input_frames != 0 || self.impulse.frames() == 1 {
            return Ok(0);
        }
        let blocks = discard.min(samples.len() as u64) as usize / BLOCK;
        if blocks == 0 {
            return Ok(0);
        }
        let count = blocks * BLOCK;
        validate(&samples[..count])?;
        let start = blocks.saturating_sub(self.history.len());
        for (index, block) in samples[start * BLOCK..count]
            .as_chunks::<BLOCK>()
            .0
            .iter()
            .enumerate()
        {
            self.pending.extend_from_slice(block);
            if start + index + 1 == blocks {
                self.block()?;
            } else {
                for ch in 0..2 {
                    self.store_input_spectrum(ch);
                }
                self.at = (self.at + 1) % self.history.len();
            }
            self.pending.clear();
        }
        self.output.clear();
        self.input_frames = count as u64;
        self.emitted = count as u64;
        Ok(count)
    }
    /// At most one partition is retained beyond the returned output.
    pub fn push(&mut self, samples: &[[f32; 2]]) -> Result<&[[f32; 2]], Error> {
        if self.finished {
            return Err(Error::Finished);
        }
        validate(samples)?;
        self.output.clear();
        self.input_frames = self
            .input_frames
            .checked_add(samples.len() as u64)
            .ok_or(Error::InvalidPcm)?;
        if self.impulse.frames() == 1 {
            let tap = self.impulse.taps[0];
            self.output
                .extend(samples.iter().map(|v| [v[0] * tap[0], v[1] * tap[1]]));
        } else {
            for frame in samples {
                self.pending.push(*frame);
                if self.pending.len() == BLOCK {
                    self.block()?;
                    self.pending.clear();
                }
            }
        }
        self.emitted += self.output.len() as u64;
        Ok(&self.output)
    }
    /// Return the partial block and every remaining causal response frame, without padding the programme.
    pub fn finish(&mut self) -> Result<&[[f32; 2]], Error> {
        self.output.clear();
        if self.finished {
            return Ok(&self.output);
        }
        self.finished = true;
        if self.input_frames == 0 {
            return Ok(&self.output);
        }
        let total = self
            .input_frames
            .checked_add(self.impulse.frames() as u64 - 1)
            .ok_or(Error::InvalidPcm)?;
        let remaining = usize::try_from(total - self.emitted).map_err(|_| Error::InvalidPcm)?;
        while self.output.len() < remaining {
            self.pending.resize(BLOCK, [0.; 2]);
            self.block()?;
            self.pending.clear();
        }
        self.output.truncate(remaining);
        self.emitted = total;
        Ok(&self.output)
    }
    fn store_input_spectrum(&mut self, ch: usize) {
        self.work.fill(Complex::default());
        for (i, v) in self.pending.iter().enumerate() {
            self.work[i].re = f64::from(v[ch]);
        }
        self.forward
            .process_with_scratch(&mut self.work, &mut self.scratch);
        self.history[self.at][ch].copy_from_slice(&self.work);
    }
    fn block(&mut self) -> Result<(), Error> {
        let start = self.output.len();
        self.output.resize(start + BLOCK, [0.; 2]);
        for ch in 0..2 {
            self.store_input_spectrum(ch);
            self.sum.fill(Complex::default());
            for (k, h) in self.filters.iter().enumerate() {
                let x = &self.history[(self.at + self.history.len() - k) % self.history.len()][ch];
                for (i, value) in self.sum.iter_mut().enumerate() {
                    *value += x[i] * h[ch][i];
                }
            }
            self.inverse
                .process_with_scratch(&mut self.sum, &mut self.scratch);
            for i in 0..BLOCK {
                let value = self.sum[i].re / FFT as f64 + self.overlap[ch][i];
                if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
                    return Err(Error::InvalidPcm);
                }
                self.output[start + i][ch] = value as f32;
                self.overlap[ch][i] = self.sum[BLOCK + i].re / FFT as f64;
            }
        }
        self.at = (self.at + 1) % self.history.len();
        Ok(())
    }
}
#[cfg(test)]
#[path = "convolution_tests.rs"]
mod tests;
