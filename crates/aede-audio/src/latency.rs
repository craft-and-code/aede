//! Driver scheduling estimates, separate from software queues and acoustic latency.
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
/// Latest callback/playback estimate and its callback block, published without locks.
#[derive(Default)]
pub struct OutputLatency(AtomicU64);
impl OutputLatency {
    /// Record CPAL's positive callback-to-playback delay. Zero, reversed/unavailable
    /// estimates and implausible delays remain unknown; no callback allocation occurs.
    pub fn observe(&self, delay: Duration, frames: usize) {
        let micros = delay.as_micros();
        let value =
            if (1..=10_000_000).contains(&micros) && frames > 0 && frames <= u32::MAX as usize {
                ((micros as u64) << 32) | frames as u64
            } else {
                0
            };
        self.0.store(value, Ordering::Release);
    }
    /// Retire a stale estimate when the device or driver reports a discontinuity.
    pub fn clear(&self) {
        self.0.store(0, Ordering::Release);
    }
    /// One coherent estimate, in microseconds, plus the callback block in frames.
    pub fn snapshot(&self) -> Option<(u32, u32)> {
        let value = self.0.load(Ordering::Acquire);
        (value != 0).then_some(((value >> 32) as u32, value as u32))
    }
}
#[cfg(test)]
#[path = "latency_tests.rs"]
mod tests;
