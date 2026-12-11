//! Shared host-tail observation for natural completion and native suspension.
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};
/// Whether a callback contains programme audio and ends in digital silence.
#[derive(Clone, Copy)]
pub struct Rendered {
    pub audio: bool,
    pub silent_tail: bool,
}
/// Callback-published playback deadline and silence acknowledgement.
/// Driver estimates describe software scheduling, never physical DAC completion.
pub struct Quiescence {
    origin: Instant,
    silent: AtomicBool,
    until: AtomicU64,
}
impl Default for Quiescence {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            silent: AtomicBool::new(false),
            until: AtomicU64::new(0),
        }
    }
}
fn nanos(value: Duration) -> u64 {
    value.as_nanos().min(u128::from(u64::MAX)) as u64
}
impl Quiescence {
    /// Monotonic time shared by the callback and control-thread observations.
    pub fn elapsed(&self) -> Duration {
        self.origin.elapsed()
    }
    /// Require a new terminal-silence observation, without erasing queued audio.
    pub fn request(&self) {
        self.silent.store(false, Ordering::Release);
    }
    /// Retain the latest predicted programme deadline; silence cannot shorten it.
    /// Unknown/reversed or implausible driver delay uses the ordinary 100 ms
    /// host allowance. This is a scheduling estimate, not hardware acknowledgement.
    pub fn observe(
        &self,
        at: Duration,
        rendered: Rendered,
        stopping: bool,
        latency: Duration,
        buffer: Duration,
    ) {
        if rendered.audio {
            let latency = if (1..=10_000_000).contains(&latency.as_micros()) {
                latency
            } else {
                Duration::from_millis(100)
            };
            self.until.fetch_max(
                nanos(at.saturating_add(latency).saturating_add(buffer)),
                Ordering::Release,
            );
        }
        self.silent
            .store(stopping && rendered.silent_tail, Ordering::Release);
    }
    /// Terminal silence was observed and all predicted audio deadlines elapsed.
    pub fn ready(&self, now: Duration) -> bool {
        self.ready_after(now, Duration::ZERO)
    }
    /// Keep a device running in silence beyond the last predicted audio deadline.
    /// A stream that rendered only silence already satisfies the device margin.
    pub fn ready_after(&self, now: Duration, terminal_silence: Duration) -> bool {
        if !self.silent.load(Ordering::Acquire) {
            return false;
        }
        let last_audio = self.until.load(Ordering::Acquire);
        last_audio == 0 || nanos(now) >= last_audio.saturating_add(nanos(terminal_silence))
    }
}
#[cfg(test)]
#[path = "output_tail_tests.rs"]
mod tests;
