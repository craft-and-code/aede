//! One bounded integer queue and explicit exclusive-device visit shared by all hosts.
use super::device::factory;
use crate::{
    format::IntegerPcmFormat,
    native_output::{
        driver::{self, FactoryFor},
        state::{Fault, Signals},
    },
    playback::{BUFFER_MS_LIMITS, RenderSettings},
    queue::{PcmConsumer, PcmProducer},
};
use std::{
    sync::{Arc, atomic::Ordering, mpsc},
    thread::JoinHandle,
};
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub buffer_ms: u32,
    pub prefill_ms: u32,
}
impl Default for Settings {
    fn default() -> Self {
        RenderSettings::default().into()
    }
}
impl From<RenderSettings> for Settings {
    fn from(render: RenderSettings) -> Self {
        Self {
            buffer_ms: render.buffer_ms,
            prefill_ms: render.prefill_ms(),
        }
    }
}
impl Settings {
    pub fn frames(self, rate: u32) -> Result<(usize, usize), String> {
        if !(8000..=384000).contains(&rate)
            || !(BUFFER_MS_LIMITS[0]..=BUFFER_MS_LIMITS[1]).contains(&self.buffer_ms)
            || self.prefill_ms == 0
            || self.prefill_ms > self.buffer_ms
        {
            return Err("invalid exact integer buffering".into());
        }
        Ok((
            ((u64::from(rate) * u64::from(self.buffer_ms)).div_ceil(1000)) as usize,
            ((u64::from(rate) * u64::from(self.prefill_ms)).div_ceil(1000)) as usize,
        ))
    }
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub supplied_frames: u64,
    pub consumed_frames: u64,
    pub queued_frames: usize,
    pub admitted: bool,
    pub completed: bool,
    pub stopped: bool,
    pub error: Option<String>,
}
/// Original source integers only. Pause inserts idle outside source coverage;
/// no software volume, DSP, dither, rate/layout conversion or float queue exists.
/// `completed` additionally requires native drain and successful lease restoration.
pub struct StreamOutput {
    format: IntegerPcmFormat,
    producer: PcmProducer<i32>,
    consumer: Option<PcmConsumer<i32>>,
    signals: Arc<Signals>,
    factory: FactoryFor<IntegerPcmFormat, i32>,
    reserve: usize,
    preparing: Option<mpsc::Receiver<Result<(), String>>>,
    worker: Option<JoinHandle<Result<(), String>>>,
    supplied: u64,
    sealed: bool,
    closed: bool,
    close_error: Option<String>,
}
impl StreamOutput {
    /// Read structural route facts and prepare storage for an explicit device.
    /// No lease or callback is acquired until bounded prefill/EOF.
    pub fn open(
        format: IntegerPcmFormat,
        device: &str,
        settings: Settings,
    ) -> Result<Self, String> {
        let (_, reserve) = settings.frames(format.sample_rate())?;
        Self::with_factory(format, settings, factory(device, reserve)?)
    }
    pub(super) fn with_factory(
        format: IntegerPcmFormat,
        settings: Settings,
        factory: FactoryFor<IntegerPcmFormat, i32>,
    ) -> Result<Self, String> {
        let (capacity, reserve) = settings.frames(format.sample_rate())?;
        let (producer, consumer) =
            crate::queue::pcm_queue(usize::from(format.channels()), capacity, true)
                .map_err(|e| e.to_string())?;
        Ok(Self {
            format,
            producer,
            consumer: Some(consumer),
            signals: Arc::new(Signals::new(u64::MAX, false, false)),
            factory,
            reserve,
            preparing: None,
            worker: None,
            supplied: 0,
            sealed: false,
            closed: false,
            close_error: None,
        })
    }
    fn current(&self) -> Result<(), String> {
        if let Some(error) = &self.close_error {
            return Err(error.clone());
        }
        if let Some(error) = self.signals.error() {
            return Err(label(error));
        }
        if self.closed {
            return Err("integer output is closed".into());
        }
        Ok(())
    }
    /// Return accepted scalar samples; zero means bounded backpressure. The
    /// entire block is validated before publishing any prefix. Retry its suffix only.
    pub fn write(&mut self, samples: &[i32]) -> Result<usize, String> {
        self.current()?;
        if self.sealed || samples.is_empty() || samples.len() > 16384 {
            return self.refuse("invalid or late integer block");
        }
        let accepted = match self.producer.write_integer(samples, self.format) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(0),
            // A failed native factory can drop its consumer before publishing its cause.
            // This queue is already terminal; do not replace that cause with a source fault.
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => return Err(e.to_string()),
            Err(e) => return self.refuse(&e.to_string()),
        };
        self.supplied = self
            .supplied
            .checked_add((accepted / usize::from(self.format.channels())) as u64)
            .ok_or("integer source frame overflow")?;
        if self.producer.snapshot().queued_frames >= self.reserve {
            self.signals.ready.store(true, Ordering::Release);
        }
        Ok(accepted)
    }
    /// Call only after successful source EOF / wire proof. Short/tampered streams
    /// must be closed without sealing; they cannot claim natural completion.
    pub fn finish(&mut self) -> Result<(), String> {
        self.current()?;
        if self.sealed {
            return self.refuse("integer input was already sealed");
        }
        self.sealed = true;
        self.producer.close_input();
        self.signals.decoder_done.store(true, Ordering::Release);
        self.signals.ready.store(true, Ordering::Release);
        Ok(())
    }
    pub fn pause(&self, paused: bool) {
        self.signals.paused.store(paused, Ordering::Release);
    }
    /// Poll on the control thread, including while paused. A completed drain
    /// remains observable after close. The caller still checks source ownership.
    pub fn poll_admitted(
        &mut self,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Snapshot, String> {
        let result = self.poll(&current);
        if let Err(error) = result {
            self.signals.fail_message(Fault::Source, error.clone());
            return match self.close() {
                Ok(()) => Err(error),
                Err(cleanup) if cleanup == error => Err(error),
                Err(cleanup) => Err(format!("{error}; {cleanup}")),
            };
        }
        result
    }
    fn poll(&mut self, current: &impl Fn() -> Result<(), String>) -> Result<Snapshot, String> {
        if self.closed {
            let snapshot = self.snapshot();
            if snapshot.completed {
                current()?;
                return Ok(snapshot);
            }
        }
        self.current()?;
        current()?;
        if self.worker.is_none()
            && !self.signals.stopped.load(Ordering::Acquire)
            && self.signals.ready.load(Ordering::Acquire)
        {
            let consumer = self
                .consumer
                .take()
                .ok_or("integer queue owner was retired")?;
            let signals = self.signals.clone();
            let factory = self.factory.clone();
            let format = self.format;
            let (tx, rx) = mpsc::sync_channel(1);
            self.preparing = Some(rx);
            self.worker = Some(
                std::thread::Builder::new()
                    .name("integer-device".into())
                    .spawn(move || driver::run(factory, format, consumer, signals, tx))
                    .map_err(|e| e.to_string())?,
            );
        }
        if let Some(receiver) = &self.preparing {
            match receiver.try_recv() {
                Ok(Ok(())) => {
                    current()?;
                    self.signals.current().map_err(label)?;
                    self.signals.admitted.store(true, Ordering::Release);
                    self.preparing = None;
                }
                Ok(Err(error)) => return Err(label(error)),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("integer device preparation stopped".into());
                }
            }
        }
        self.current()?;
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let worker = self.worker.take().ok_or("integer worker disappeared")?;
            worker
                .join()
                .map_err(|_| "integer worker panicked")?
                .map_err(label)?;
        }
        Ok(self.snapshot())
    }
    pub fn snapshot(&self) -> Snapshot {
        let q = self.producer.snapshot();
        let error = self
            .close_error
            .clone()
            .or_else(|| self.signals.error().map(label));
        Snapshot {
            supplied_frames: self.supplied,
            consumed_frames: self.signals.consumed.load(Ordering::Acquire),
            queued_frames: q.queued_frames,
            admitted: self.signals.admitted.load(Ordering::Acquire),
            completed: error.is_none()
                && self.signals.completed.load(Ordering::Acquire)
                && self.sealed
                && self.signals.consumed.load(Ordering::Acquire) == self.supplied,
            stopped: self.signals.stopped.load(Ordering::Acquire),
            error,
        }
    }
    fn refuse<T>(&self, error: &str) -> Result<T, String> {
        self.signals.fail_message(Fault::Source, error.into());
        Err(error.into())
    }
    /// Stop and restore the selected device. A late cleanup failure is retained.
    pub fn close(&mut self) -> Result<(), String> {
        if self.closed {
            return self.close_error.clone().map_or(Ok(()), Err);
        }
        self.closed = true;
        self.signals.cancel.store(true, Ordering::Release);
        let result = if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "integer worker panicked".to_owned())
                .and_then(|v| v.map_err(label))
        } else {
            Ok(())
        };
        self.signals.stopped.store(true, Ordering::Release);
        self.close_error = result.as_ref().err().cloned();
        result
    }
}
impl Drop for StreamOutput {
    fn drop(&mut self) {
        if let Err(e) = self.close() {
            eprintln!("integer output cleanup failed: {e}");
        }
    }
}
fn label(error: String) -> String {
    error.replace("DoP", "integer PCM")
}
#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
