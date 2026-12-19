//! Bounded single-producer PCM handoff to an audio callback.
//!
//! The ring stores interleaved samples and publishes only complete frames.
//! Allocation and validation happen outside the callback. Rendering copies
//! directly from preallocated ring storage and never converts inserted silence.
//! This cohesive producer/consumer protocol retains the original Aède queue
//! together; its sibling tests are excluded from implementation size.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::format::IntegerPcmFormat;
use rtrb::{Consumer, Producer, RingBuffer};

/// A concurrent observation of the bounded queue, expressed in PCM frames.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueueSnapshot {
    pub queued_frames: usize,
    pub capacity_frames: usize,
    pub consumed_frames: u64,
    pub underrun_frames: u64,
    pub underrun_callbacks: u64,
    pub failed: bool,
}

struct Counters {
    submitted_samples: AtomicU64,
    consumed_samples: AtomicU64,
    underrun_frames: AtomicU64,
    underrun_callbacks: AtomicU64,
    closed: AtomicBool,
    failed: AtomicBool,
}

/// Shared callback-safe stop signal for host errors, without queue ownership.
#[derive(Clone)]
pub struct QueueFailure(Arc<Counters>);

impl QueueFailure {
    pub fn fail(&self) {
        self.0.failed.store(true, Ordering::Release);
    }
}

/// Queue admission, separate from any device representation conversion.
pub trait QueueSample: Copy {
    fn valid(self) -> bool;
}

impl QueueSample for f64 {
    fn valid(self) -> bool {
        self.is_finite() && (-1.0..=1.0).contains(&self)
    }
}

impl QueueSample for i32 {
    fn valid(self) -> bool {
        // ExactPcmSession validates the source-depth range before submission.
        true
    }
}

/// The decoding thread's sole writer to a fixed-capacity PCM queue.
pub struct PcmProducer<T: QueueSample = f64> {
    ring: Producer<T>,
    channels: usize,
    capacity_frames: usize,
    counters: Arc<Counters>,
}

/// The audio callback's sole reader of complete interleaved PCM frames.
pub struct PcmConsumer<T: QueueSample = f64> {
    capacity_frames: usize,
    ring: Consumer<T>,
    channels: usize,
    counters: Arc<Counters>,
    strict: bool,
    gate: Option<crate::buffering::BufferGate>,
}

/// Allocation-free failure from a single-frame callback read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameReadError {
    InvalidLength,
    Failed,
    Unavailable,
}
impl std::fmt::Display for FrameReadError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::InvalidLength => "complete frame required",
            Self::Failed => "audio frame queue is retired",
            Self::Unavailable => "audio frame queue changed unexpectedly",
        })
    }
}
impl std::error::Error for FrameReadError {}

/// Allocate the queue before starting the audio stream. Zero channels, zero
/// capacity and capacities that overflow an allocation are rejected.
pub fn pcm_queue<T: QueueSample>(
    channels: usize,
    capacity_frames: usize,
    strict: bool,
) -> io::Result<(PcmProducer<T>, PcmConsumer<T>)> {
    let capacity_samples = capacity_frames
        .checked_mul(channels)
        .filter(|&samples| {
            samples > 0
                && std::mem::size_of::<T>() > 0
                && samples <= isize::MAX as usize / std::mem::size_of::<T>()
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid PCM queue capacity"))?;
    let (producer, consumer) = RingBuffer::new(capacity_samples);
    let counters = Arc::new(Counters {
        submitted_samples: AtomicU64::new(0),
        consumed_samples: AtomicU64::new(0),
        underrun_frames: AtomicU64::new(0),
        underrun_callbacks: AtomicU64::new(0),
        closed: AtomicBool::new(false),
        failed: AtomicBool::new(false),
    });
    Ok((
        PcmProducer {
            ring: producer,
            channels,
            capacity_frames,
            counters: Arc::clone(&counters),
        },
        PcmConsumer {
            capacity_frames,
            ring: consumer,
            channels,
            counters,
            strict,
            gate: None,
        },
    ))
}

impl<T: QueueSample> PcmProducer<T> {
    pub fn failure_handle(&self) -> QueueFailure {
        QueueFailure(Arc::clone(&self.counters))
    }
    /// Validate the entire input, then publish the largest complete-frame
    /// prefix that fits. Return samples written, or `WouldBlock` if no frame
    /// fits. Invalid PCM never publishes even a preceding valid prefix.
    pub fn write_samples(&mut self, samples: &[T]) -> io::Result<usize> {
        if !samples.len().is_multiple_of(self.channels)
            || samples.iter().any(|&sample| !sample.valid())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PCM requires complete valid frames",
            ));
        }
        self.write_validated(samples.len(), samples.iter().copied())
    }

    fn write_validated(
        &mut self,
        samples: usize,
        values: impl Iterator<Item = T>,
    ) -> io::Result<usize> {
        if self.counters.failed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "strict PCM queue has failed",
            ));
        }
        if self.counters.closed.load(Ordering::Acquire) || self.ring.is_abandoned() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "PCM queue is closed",
            ));
        }
        if samples == 0 {
            return Ok(0);
        }
        let available = self.ring.slots();
        let accepted = samples.min(available / self.channels * self.channels);
        if accepted == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // Only the consumer can change available slots, and it can only add
        // free slots. This reservation cannot shrink between these calls.
        let chunk = self
            .ring
            .write_chunk_uninit(accepted)
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        let written = chunk.fill_from_iter(values.take(accepted));
        self.counters
            .submitted_samples
            .fetch_add(written as u64, Ordering::Release);
        Ok(written)
    }

    /// Seal the producer while allowing queued frames to reach the callback.
    pub fn close_input(&self) {
        self.counters.closed.store(true, Ordering::Release);
    }

    /// Whether the callback has consumed every submitted sample.
    pub fn drained(&self) -> bool {
        self.counters.submitted_samples.load(Ordering::Acquire)
            == self.counters.consumed_samples.load(Ordering::Acquire)
    }

    /// Observe bounded queue occupancy and monotonically increasing counters.
    /// Occupancy is approximate while the producer and callback are advancing.
    pub fn observer(&self) -> QueueObserver {
        QueueObserver {
            counters: Arc::clone(&self.counters),
            channels: self.channels,
            capacity_frames: self.capacity_frames,
        }
    }
    pub fn snapshot(&self) -> QueueSnapshot {
        self.observer().snapshot()
    }
}

impl PcmProducer<i32> {
    /// Refuse invalid source-depth samples before any prefix enters the ring.
    pub fn write_integer(
        &mut self,
        samples: &[i32],
        format: IntegerPcmFormat,
    ) -> io::Result<usize> {
        if usize::from(format.channels()) != self.channels
            || samples.iter().any(|sample| !format.contains(*sample))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "integer PCM disagrees with source format",
            ));
        }
        self.write_samples(samples)
    }
}

impl PcmProducer<f64> {
    /// Validate complete little-endian floating-point PCM before publication.
    /// Return bytes written; the writer initializes ring slots directly from
    /// the encoded samples and does not allocate an intermediate PCM buffer.
    pub fn write_f64le(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let (samples, remainder) = bytes.as_chunks::<8>();
        if !remainder.is_empty()
            || !samples.len().is_multiple_of(self.channels)
            || samples
                .iter()
                .any(|&sample| !f64::from_le_bytes(sample).valid())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "f64le requires complete finite guarded frames",
            ));
        }
        self.write_validated(
            samples.len(),
            samples.iter().map(|&sample| f64::from_le_bytes(sample)),
        )
        .map(|written| written * 8)
    }
}

impl<S: QueueSample> PcmConsumer<S> {
    /// Configure startup/recovery reserve before the device callback takes ownership.
    pub fn with_reserve_frames(mut self, frames: usize) -> Result<Self, &'static str> {
        if frames == 0 || frames > self.capacity_frames {
            return Err("PCM reserve must fit the queue capacity");
        }
        self.gate = Some(crate::buffering::BufferGate::new(frames));
        Ok(self)
    }

    /// Remove one whole frame into caller-owned storage, without conversion or
    /// synthesized silence. Specialized transports supply their own idle bits;
    /// an empty queue is not classified as an underrun by this primitive.
    pub fn try_read_frame(&mut self, output: &mut [S]) -> Result<bool, FrameReadError> {
        if output.len() != self.channels {
            return Err(FrameReadError::InvalidLength);
        }
        if self.has_failed() {
            return Err(FrameReadError::Failed);
        }
        if self.ring.slots() < self.channels {
            return Ok(false);
        }
        let chunk = self
            .ring
            .read_chunk(self.channels)
            .map_err(|_| FrameReadError::Unavailable)?;
        let (first, second) = chunk.as_slices();
        for (output, input) in output.iter_mut().zip(first.iter().chain(second)) {
            *output = *input;
        }
        chunk.commit_all();
        self.counters
            .consumed_samples
            .fetch_add(self.channels as u64, Ordering::Release);
        Ok(true)
    }

    /// Source frames actually removed by this consumer, excluding inserted silence.
    pub fn consumed_frames(&self) -> u64 {
        self.counters.consumed_samples.load(Ordering::Acquire) / self.channels as u64
    }

    pub fn available_frames(&self) -> usize {
        self.ring.slots() / self.channels
    }

    pub fn input_closed(&self) -> bool {
        self.counters.closed.load(Ordering::Acquire)
    }

    pub fn has_failed(&self) -> bool {
        self.counters.failed.load(Ordering::Acquire)
    }

    /// Render available whole frames, then exact digital silence. The callback
    /// performs bounded copying and atomic counter updates; it does not allocate,
    /// deallocate, lock, log or wait. Ordinary playback silences an incomplete
    /// final output frame without consuming any source channel. Strict playback
    /// fails before consuming source samples if the callback is not frame-aligned.
    pub fn render_mapped<T: Copy>(
        &mut self,
        output: &mut [T],
        silence: T,
        mut convert: impl FnMut(S) -> T,
    ) {
        let closed_before = self.counters.closed.load(Ordering::Acquire);
        let started_before = self.counters.submitted_samples.load(Ordering::Acquire) > 0;
        output.fill(silence);
        if self.counters.failed.load(Ordering::Acquire) {
            return;
        }
        if self.strict && !output.len().is_multiple_of(self.channels) {
            // A partial frame would insert a channel sample outside the source
            // timeline. There is no exact continuation through that callback.
            self.counters.failed.store(true, Ordering::Release);
            return;
        }
        let requested_frames = output.len() / self.channels;
        if requested_frames == 0 {
            return;
        }
        let available_frames = self.ring.slots() / self.channels;
        // Avoid restarting directly into another shortage. A request bigger
        // than the whole queue must still advance when the queue is full.
        let callback_reserve = requested_frames.min(self.capacity_frames);
        if let Some(gate) = &mut self.gate
            && !gate.ready(available_frames, closed_before, callback_reserve)
        {
            if gate.rebuffering() {
                self.counters
                    .underrun_frames
                    .fetch_add(requested_frames as u64, Ordering::Relaxed);
                self.counters
                    .underrun_callbacks
                    .fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        let samples = requested_frames.min(available_frames) * self.channels;
        let mut consumed = 0;
        if samples > 0
            && let Ok(chunk) = self.ring.read_chunk(samples)
        {
            let (first, second) = chunk.as_slices();
            for (source, target) in first.iter().chain(second).zip(&mut output[..samples]) {
                *target = convert(*source);
            }
            chunk.commit_all();
            consumed = samples;
            self.counters
                .consumed_samples
                .fetch_add(consumed as u64, Ordering::Release);
        }
        let missing_frames = requested_frames - consumed / self.channels;
        if missing_frames > 0
            && !closed_before
            && let Some(gate) = &mut self.gate
        {
            gate.starved();
        }
        // Fresh closure plus an empty queue proves this callback tail is outside the
        // programme, including ordinary playback. A late final close is not starvation.
        let finished = self.counters.closed.load(Ordering::Acquire) && self.ring.slots() == 0;
        // The ring commit can precede its producer diagnostic counter. Once
        // audio has left the ring, the subsequent silence is a real shortage.
        if missing_frames > 0
            && !finished
            && (started_before || self.counters.consumed_samples.load(Ordering::Relaxed) > 0)
        {
            self.counters
                .underrun_frames
                .fetch_add(missing_frames as u64, Ordering::Release);
            self.counters
                .underrun_callbacks
                .fetch_add(1, Ordering::Release);
            if self.strict {
                self.counters.failed.store(true, Ordering::Release);
            }
        }
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;

/// Cloneable control-thread view; the callback only updates existing counters.
#[derive(Clone)]
pub struct QueueObserver {
    counters: Arc<Counters>,
    channels: usize,
    capacity_frames: usize,
}
impl QueueObserver {
    #[cfg(feature = "output")]
    pub(crate) fn input_closed(&self) -> bool {
        self.counters.closed.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        let submitted = self.counters.submitted_samples.load(Ordering::Acquire);
        let consumed = self.counters.consumed_samples.load(Ordering::Acquire);
        let queued = submitted.saturating_sub(consumed) / self.channels as u64;
        QueueSnapshot {
            queued_frames: usize::try_from(queued)
                .unwrap_or(usize::MAX)
                .min(self.capacity_frames),
            capacity_frames: self.capacity_frames,
            consumed_frames: consumed / self.channels as u64,
            underrun_frames: self.counters.underrun_frames.load(Ordering::Acquire),
            underrun_callbacks: self.counters.underrun_callbacks.load(Ordering::Acquire),
            failed: self.counters.failed.load(Ordering::Acquire),
        }
    }
}
