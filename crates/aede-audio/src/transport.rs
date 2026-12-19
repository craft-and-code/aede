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
    gain: f64,
    fade_from: f64,
    smooth_stop: bool,
    read_stop_pcm: bool,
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
        self.fade_from = 0.;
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
            gain: 0.,
            fade_from: 0.,
            smooth_stop: false,
            read_stop_pcm: false,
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
        self.gate.ready(available, finished, 0)
    }
    pub fn rebuffering(&self) -> bool {
        self.gate.rebuffering()
    }
    pub fn starved(&mut self) {
        self.gate.starved();
    }
    /// Admit only the queued frames that will contribute to the interruption
    /// fade. The exact zero endpoint and subsequent silence take no PCM.
    pub fn wants_stop_frame(&self) -> bool {
        if self.quiet {
            self.read_stop_pcm && self.remaining > 1
        } else {
            self.length > 0 && self.gain > 0.
        }
    }

    /// A zero crossing can occur before all frames of the fade have played.
    pub fn pause_fade_complete(&self) -> bool {
        self.quiet && self.remaining == 0
    }

    pub fn sample(&mut self, sample: Option<[f64; N]>, paused: bool) -> [f64; N] {
        if !paused && let Some(sample) = sample {
            if self.quiet && self.played {
                self.rising = self.length;
                self.fade_from = self.gain;
            }
            self.quiet = false;
            self.played = true;
            self.last = sample;
            if self.rising == 0 {
                self.gain = 1.;
                return sample;
            }
            self.rising -= 1;
            let progress = 1. - self.rising as f64 / self.length as f64;
            self.gain = self.fade_from + (1. - self.fade_from) * progress;
            return sample.map(|value| value * self.gain);
        }
        if !self.quiet {
            self.remaining = if paused && self.gain > 0. && self.length > 0 {
                self.length + 1
            } else {
                0
            };
            self.fade_from = self.gain;
            self.smooth_stop = paused && sample.is_some();
            self.read_stop_pcm = self.smooth_stop;
            self.quiet = true;
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            if self.read_stop_pcm
                && let Some(sample) = sample
            {
                self.last = sample;
            } else {
                // A short source can run out mid-fade. Finish with its last
                // frame and keep the same envelope until exact silence.
                self.read_stop_pcm = false;
            }
            let t = self.remaining as f64 / self.length as f64;
            let envelope = if self.smooth_stop {
                t * t * (3. - 2. * t)
            } else {
                t
            };
            self.gain = self.fade_from * envelope;
            self.last.map(|value| value * self.gain)
        } else {
            self.gain = 0.;
            [0.; N]
        }
    }
    pub fn flush(&mut self, ring: &mut Consumer<[f64; N]>, consumed: &AtomicU64) -> bool {
        let requested = self.reset.requested.load(Ordering::Acquire);
        if requested == self.reset.applied.load(Ordering::Relaxed) || !self.pause_fade_complete() {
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
