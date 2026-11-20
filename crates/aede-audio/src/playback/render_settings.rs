//! Portable renderer admission; consumers select devices without duplicating policy.
use crate::dsp::ResamplingQuality;
pub const TARGET_LUFS_LIMITS: [f64; 2] = [-30., -9.];
pub const BUFFER_MS_LIMITS: [u32; 2] = [100, 4000];
const MIN_PREFILL_MS: u32 = 50;
const LIVE_RENDER_AHEAD_MS: u32 = 40;
pub const OUTPUT_RATES: [u32; 13] = [
    8000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000,
];
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSettings {
    pub target_lufs: f32,
    /// None retains the host's ordinary device/source-clock negotiation.
    pub output_rate: Option<u32>,
    pub quality: ResamplingQuality,
    /// Capacity, not a promise of measured end-to-end latency.
    pub buffer_ms: u32,
}
impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            target_lufs: super::TARGET_LUFS,
            output_rate: None,
            quality: ResamplingQuality::Standard,
            buffer_ms: 500,
        }
    }
}
impl RenderSettings {
    /// These controls need a native backend with an observable device clock and queue.
    pub fn requires_native(self) -> bool {
        self.output_rate.is_some() || self.buffer_ms != Self::default().buffer_ms
    }

    /// Admit wire values before narrowing floating-point precision.
    pub fn admit_target(value: f64) -> Result<f32, String> {
        if !value.is_finite() || !(TARGET_LUFS_LIMITS[0]..=TARGET_LUFS_LIMITS[1]).contains(&value) {
            return Err("Invalid loudness target.".into());
        }
        Ok(value as f32)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.target_lufs.is_finite()
            || !(TARGET_LUFS_LIMITS[0]..=TARGET_LUFS_LIMITS[1])
                .contains(&f64::from(self.target_lufs))
            || self.output_rate.is_some_and(|r| !OUTPUT_RATES.contains(&r))
            || !(BUFFER_MS_LIMITS[0]..=BUFFER_MS_LIMITS[1]).contains(&self.buffer_ms)
        {
            return Err("Invalid renderer settings.".into());
        }
        Ok(())
    }
    /// The remote source must permit enough unacknowledged PCM to fill the chosen local buffer.
    pub fn transport_window_ms(&self) -> u32 {
        self.buffer_ms.saturating_add(500).max(1000)
    }
    pub fn buffer_frames(&self, rate: u32) -> Result<usize, String> {
        self.validate()?;
        if !(8000..=384000).contains(&rate) {
            return Err("Invalid output clock.".into());
        }
        usize::try_from((u64::from(rate) * u64::from(self.buffer_ms)).div_ceil(1000))
            .map_err(|_| "Output buffer is too large.".into())
    }
    /// Rebuffer one fifth of capacity, with at least 50 ms ready before restarting output.
    pub fn prefill_frames(&self, rate: u32) -> Result<usize, String> {
        let floor = (u64::from(rate) * u64::from(MIN_PREFILL_MS)).div_ceil(1000) as usize;
        Ok((self.buffer_frames(rate)? / 5).max(floor))
    }

    /// Maximum already-filtered PCM when the renderer retains its main reserve before live DSP.
    /// Keep three observed device periods available for callback scheduling and filter updates.
    /// Pass zero until the first callback reports its size. The physical ring remains the upper bound.
    pub fn live_output_frames(rate: u32, capacity_frames: usize, callback_frames: usize) -> usize {
        let floor = (u64::from(rate) * u64::from(LIVE_RENDER_AHEAD_MS)).div_ceil(1000) as usize;
        capacity_frames.min(floor.max(callback_frames.saturating_mul(3)))
    }

    /// Startup and recovery reserve for transports configured in whole milliseconds.
    pub fn prefill_ms(&self) -> u32 {
        (self.buffer_ms / 5).max(MIN_PREFILL_MS)
    }
}
#[cfg(test)]
#[path = "render_settings_tests.rs"]
mod tests;
