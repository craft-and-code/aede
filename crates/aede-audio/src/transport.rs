//! Bounded transport transitions keep device output open and discarded PCM unacknowledged.
use crate::ring::Consumer;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
#[derive(Default)]
pub struct Reset {
    pub requested: AtomicU64,
    pub applied: AtomicU64,
    pub consumed: AtomicU64,
}
pub type Transport = ChannelTransport<2>;
/// The same interruption ramp and reset ownership for any fixed PCM bus width.
pub struct ChannelTransport<const N: usize> {
    pub reset: Arc<Reset>,
    length: u32,
    remaining: u32,
    rising: u32,
    last: [f64; N],
    quiet: bool,
    played: bool,
    gate: crate::buffering::BufferGate,
    seek_reserve: usize,
}
impl<const N: usize> ChannelTransport<N> {
    /// Arm the configured fade for a newly opened PCM segment. Call only
    /// after an explicit transport action; natural track joins retain unity.
    pub fn fade_in(&mut self) {
        // N intervals include both the exact zero and unity endpoints.
        self.rising = if self.length == 0 { 0 } else { self.length + 1 };
    }
    pub fn new(rate: u32, reset: Arc<Reset>) -> Self {
        Self::configured(rate, reset, 5)
    }
    /// Capture a 0–100 ms PCM interruption ramp; zero disables gain smoothing.
    /// This changes explicit segment/pause edges, never natural track joins.
    pub fn with_ramp_ms(
        rate: u32,
        reset: Arc<Reset>,
        milliseconds: u32,
    ) -> Result<Self, &'static str> {
        if rate == 0 || milliseconds > 100 {
            return Err("PCM ramp requires a positive rate and 0–100 milliseconds");
        }
        Ok(Self::configured(rate, reset, milliseconds))
    }
    fn configured(rate: u32, reset: Arc<Reset>, milliseconds: u32) -> Self {
        Self {
            reset,
            length: if milliseconds == 0 {
                0
            } else {
                (u64::from(rate) * u64::from(milliseconds) / 1000).max(1) as u32
            },
            remaining: 0,
            rising: 0,
            last: [0.; N],
            quiet: false,
            played: false,
            gate: crate::buffering::BufferGate::new((rate / 10).max(1) as usize),
            seek_reserve: (rate / 100).max(1) as usize,
        }
    }
    /// Keep 100 ms of scheduling reserve in the existing half-second ring.
    /// A completed short source drains immediately; held PCM is never acknowledged.
    /// Capture a bounded startup/recovery reserve before handing this transport to a callback.
    pub fn with_reserve_frames(mut self, frames: usize) -> Result<Self, &'static str> {
        self.gate.set_reserve(frames)?;
        Ok(self)
    }
    pub fn ready(&mut self, available: usize, finished: bool) -> bool {
        self.gate.ready(available, finished)
    }
    pub fn rebuffering(&self) -> bool {
        self.gate.rebuffering()
    }
    pub fn starved(&mut self) {
        self.gate.starved();
    }
    pub fn sample(&mut self, sample: Option<[f64; N]>, paused: bool) -> [f64; N] {
        if let Some(sample) = sample {
            if self.quiet && self.played {
                self.rising = self.length;
            }
            self.quiet = false;
            self.played = true;
            let gain = if self.rising > 0 {
                self.rising -= 1;
                1. - self.rising as f64 / self.length as f64
            } else {
                1.
            };
            self.last = sample.map(|value| value * gain);
            return self.last;
        }
        if !self.quiet {
            self.remaining = if paused && self.length > 0 {
                self.length + 1
            } else {
                0
            };
            self.quiet = true;
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            self.last
                .map(|value| value * self.remaining as f64 / self.length as f64)
        } else {
            [0.; N]
        }
    }
    pub fn flush(&mut self, ring: &mut Consumer<[f64; N]>, consumed: &AtomicU64) -> bool {
        let requested = self.reset.requested.load(Ordering::Acquire);
        if requested == self.reset.applied.load(Ordering::Relaxed)
            || !self.quiet
            || self.remaining > 0
        {
            return false;
        }
        while ring.pop().is_ok() {}
        self.reset
            .consumed
            .store(consumed.swap(0, Ordering::Relaxed), Ordering::Relaxed);
        self.last = [0.; N];
        self.gate.restart_after_seek(self.seek_reserve);
        self.reset.applied.store(requested, Ordering::Release);
        true
    }
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
