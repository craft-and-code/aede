//! Shared normal-mode quasi-peak response for the IIa and IIb scales.
//! Reference: EBU Tech 3205, §§3.1, 3.3 and 3.10.

/// A stereo programme meter for normalized PCM, independent of the display scale.
/// Construction prepares coefficients. Observation is allocation-free and advances by one frame.
pub struct TypeIiPpm {
    attack: [f64; 2],
    release: f64,
    envelope: [[f64; 2]; 2],
}

impl TypeIiPpm {
    /// Prepare the published tone-burst and return response at the PCM sample rate.
    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate.max(1));
        Self {
            // Two charging time constants reproduce the short and long bursts.
            attack: [0.0008, 0.005].map(|seconds| -(-1. / (rate * seconds)).exp_m1()),
            release: 10_f64.powf(-24. / (20. * 2.8 * rate)),
            envelope: [[0.; 2]; 2],
        }
    }

    /// Observe two normalized PCM samples, or a silent frame when the output has no PCM.
    pub fn push(&mut self, samples: [f32; 2]) {
        for (paths, sample) in self.envelope.iter_mut().zip(samples) {
            let magnitude = f64::from(if sample.is_finite() {
                sample.abs().min(1.)
            } else {
                0.
            });
            for (held, attack) in paths.iter_mut().zip(self.attack) {
                let charged = *held + (magnitude - *held) * attack;
                let next = (*held * self.release).max(charged);
                *held = if next < 1e-8 { 0. } else { next };
            }
        }
    }

    /// Return linear quasi-peak indications calibrated against a steady 1 kHz sine.
    /// The calibration factor cannot represent a bounded input as above digital full scale.
    pub fn levels(&self) -> [f32; 2] {
        self.envelope
            .map(|[fast, slow]| (1.025 * (0.41 * fast + 0.59 * slow)).min(1.) as f32)
    }

    /// Retire the envelope when the transport discards its previous PCM timeline.
    pub fn reset(&mut self) {
        self.envelope = [[0.; 2]; 2];
    }
}

#[cfg(test)]
#[path = "programme_peak_tests.rs"]
mod tests;
