//! Callback-owned PCM edges, with source consumption kept separate from pause tails.
use aede_audio::{queue::PcmConsumer, transport::Transport};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
pub(super) struct Control {
    origin: Instant,
    pub(super) paused: AtomicBool,
    silent: AtomicBool,
    until: AtomicU64,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            paused: AtomicBool::new(false),
            silent: AtomicBool::new(false),
            until: AtomicU64::new(0),
        }
    }
}
fn nanos(time: Duration) -> u64 {
    time.as_nanos().min(u128::from(u64::MAX)) as u64
}
impl Control {
    pub(super) fn elapsed(&self) -> Duration {
        self.origin.elapsed()
    }
    pub(super) fn request(&self) {
        self.silent.store(false, Ordering::Release);
        self.paused.store(true, Ordering::Release);
    }
    pub(super) fn ready(&self, now: Duration) -> bool {
        self.silent.load(Ordering::Acquire) && nanos(now) >= self.until.load(Ordering::Acquire)
    }
    fn observe(&self, at: Duration, audio: bool, tail: bool, latency: Duration, buffer: Duration) {
        if audio {
            self.until.fetch_max(
                nanos(at.saturating_add(latency).saturating_add(buffer)),
                Ordering::Release,
            );
        }
        self.silent.store(
            self.paused.load(Ordering::Acquire) && tail,
            Ordering::Release,
        );
    }
}
pub(super) struct Ramp {
    control: Arc<Control>,
    transport: Transport,
    rate: u32,
    channels: usize,
    device_channels: usize,
    last: [f64; 8],
}
impl Ramp {
    pub(super) fn elapsed(&self) -> Duration {
        self.control.elapsed()
    }
    pub(super) fn new(
        rate: u32,
        channels: usize,
        device_channels: usize,
        ms: u32,
        control: Arc<Control>,
    ) -> Result<Self, String> {
        if !(1..=8).contains(&channels) {
            return Err("PCM ramp requires one to eight channels".into());
        }
        if !(channels..=8).contains(&device_channels) {
            return Err("Device output cannot carry the queued PCM frame.".into());
        }
        let mut transport =
            Transport::with_ramp_ms(rate, Arc::default(), ms).map_err(str::to_owned)?;
        transport.fade_in();
        Ok(Self {
            control,
            transport,
            rate,
            channels,
            device_channels,
            last: [0.; 8],
        })
    }
    pub(super) fn render<T: Copy>(
        &mut self,
        pending: &mut PcmConsumer,
        output: &mut [T],
        silence: T,
        mut convert: impl FnMut(f64) -> T,
        at: Duration,
        latency: Duration,
    ) {
        let frames = output.len() / self.device_channels;
        let packed = &mut output[..frames * self.channels];
        let mut audio = false;
        let mut tail = true;
        if self.control.paused.load(Ordering::Acquire) {
            for frame in packed.chunks_exact_mut(self.channels) {
                let gain = self.transport.sample(None, true)[0];
                tail = true;
                for (channel, target) in frame.iter_mut().enumerate() {
                    let value = self.last[channel] * gain;
                    audio |= value != 0.;
                    tail &= value == 0.;
                    *target = convert(value);
                }
            }
        } else {
            let mut index = 0;
            let mut gain = 1.;
            pending.render_mapped(packed, silence, |value| {
                let channel = index % self.channels;
                if channel == 0 {
                    gain = self.transport.sample(Some([1.; 2]), false)[0];
                    tail = true;
                }
                self.last[channel] = value;
                index += 1;
                let value = value * gain;
                audio |= value != 0.;
                tail &= value == 0.;
                convert(value)
            });
            if index < packed.len() {
                self.last.fill(0.);
                self.transport.sample(None, false);
                tail = true;
            }
        }
        if self.channels < self.device_channels {
            // Expand backwards in the callback's own buffer. Spare slots never pass
            // through the quantizer, so they retain exact digital silence.
            for frame in (0..frames).rev() {
                let source = frame * self.channels;
                let target = frame * self.device_channels;
                output.copy_within(source..source + self.channels, target);
                output[target + self.channels..target + self.device_channels].fill(silence);
            }
        }
        output[frames * self.device_channels..].fill(silence);
        let buffer = Duration::from_secs_f64(frames as f64 / f64::from(self.rate));
        self.control.observe(at, audio, tail, latency, buffer);
    }
}
#[cfg(test)]
#[path = "play_ramp_tests.rs"]
mod tests;
