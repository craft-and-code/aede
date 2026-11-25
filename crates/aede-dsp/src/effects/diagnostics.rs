//! Produced PCM observations, before any device queue or integer quantization.
use super::LimiterStats;
/// RMS is a 100 ms exponential window with zero prehistory; peaks are maxima since opening.
#[derive(Clone, Copy, Debug, Default)]
pub struct DspDiagnostics {
    pub sample_rate: u32,
    /// Admitted output channel count; stereo RMS/peak arrays describe the front pair.
    pub output_channels: u16,
    pub input_frames: u64,
    pub output_frames: u64,
    pub input_rms: [f64; 2],
    pub output_rms: [f64; 2],
    pub input_peak: [f64; 2],
    pub output_peak: [f64; 2],
    pub limiter: Option<LimiterStats>,
    pub guarded_samples: u64,
    pub limiter_latency_frames: usize,
    /// Processing quantum, not an inserted delay in the sample timeline.
    pub convolution_quantum_frames: usize,
    pub convolution_tail_frames: usize,
    /// Additional causal crossfeed flush; not a global direct-path delay.
    pub crossfeed_tail_frames: usize,
    /// Fixed pink-response compensation, before convolution/crossfeed/protection.
    pub equalizer_compensation_db: f64,
    pub volume: f64,
    pub source_gain_db: Option<f64>,
    pub preventive_headroom_db: Option<f64>,
    pub measured_peak: bool,
    /// Remaining frame-aligned filter fade; excludes already queued device PCM.
    pub filter_transition_frames: usize,
    /// Extra attenuation required by a live target relative to source preparation.
    pub live_filter_headroom_db: f64,
}
/// Exponential stereo meter used for front-channel observations after a shared protector.
pub struct Meter {
    decay: f64,
    energy: [f64; 2],
    peak: [f64; 2],
    frames: u64,
}
impl Meter {
    pub fn new(rate: u32) -> Self {
        Self {
            decay: (-1. / (0.1 * f64::from(rate))).exp(),
            energy: [0.; 2],
            peak: [0.; 2],
            frames: 0,
        }
    }
    pub fn push(&mut self, frames: &[[f64; 2]]) {
        for frame in frames {
            for (ch, value) in frame.iter().enumerate() {
                self.energy[ch] =
                    self.decay * self.energy[ch] + (1. - self.decay) * (*value).powi(2);
                self.peak[ch] = self.peak[ch].max(value.abs());
            }
        }
        self.frames = self.frames.saturating_add(frames.len() as u64);
    }
    pub fn snapshot(&self) -> (u64, [f64; 2], [f64; 2]) {
        (self.frames, self.energy.map(|v| v.sqrt()), self.peak)
    }
}
