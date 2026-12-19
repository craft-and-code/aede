//! Single-file native preview with optional shared DSP profiles and bounded PCM buffering.
//! Hosts supply source-gain evidence; catalogue selections and listening history stay outside.
use crate::decode::PcmStreamDecoder;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
mod filter_updates;
mod render;
mod worker;

/// Independent mute and volume shared across successive preview streams.
pub struct Gain {
    volume: AtomicU64,
    muted: AtomicBool,
}
impl Default for Gain {
    fn default() -> Self {
        Self {
            volume: AtomicU64::new(1_f64.to_bits()),
            muted: AtomicBool::new(false),
        }
    }
}
impl Gain {
    /// Non-finite choices are ignored; finite volume is clamped to 0–1.
    pub fn set_volume(&self, volume: f64) {
        if volume.is_finite() {
            self.volume
                .store(volume.clamp(0., 1.).to_bits(), Ordering::Relaxed);
        }
    }
    /// Muting preserves the selected volume.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }
    pub(super) fn value(&self) -> f64 {
        if self.muted.load(Ordering::Relaxed) {
            0.
        } else {
            f64::from_bits(self.volume.load(Ordering::Relaxed))
        }
    }
}
struct Signals {
    paused: AtomicBool,
    cancel: AtomicBool,
    finished: AtomicBool,
    failed: AtomicBool,
    consumed: AtomicU64,
    processed: AtomicBool,
    programme_frames: AtomicU64,
    level: AtomicU64,
    error: Mutex<Option<String>>,
    diagnostics: Mutex<Option<crate::dsp::effects::DspDiagnostics>>,
    source: Mutex<Option<crate::integrity::SourceReport>>,
    driver_xruns: AtomicU64,
    callback_frames: AtomicUsize,
    latency: crate::latency::OutputLatency,
    tail: crate::output_tail::Quiescence,
    effects: Mutex<filter_updates::FilterUpdates>,
}
impl Default for Signals {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(true),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            consumed: AtomicU64::new(0),
            processed: AtomicBool::new(false),
            programme_frames: AtomicU64::new(u64::MAX),
            level: AtomicU64::new(0),
            error: Mutex::new(None),
            diagnostics: Mutex::new(None),
            source: Mutex::new(None),
            driver_xruns: AtomicU64::new(0),
            callback_frames: AtomicUsize::new(0),
            latency: Default::default(),
            tail: Default::default(),
            effects: Mutex::new(Default::default()),
        }
    }
}
impl Signals {
    fn playback_finished(&self, now: std::time::Duration) -> bool {
        self.finished.load(Ordering::Acquire) && self.tail.ready(now)
    }
}
/// Device-clocked observation, polled outside the audio callback.
pub struct Snapshot {
    /// Seconds actually consumed, plus the requested seek offset.
    pub position_secs: f64,
    /// Rough post-volume RMS display level, not an analysis measurement.
    pub level: f64,
    /// Natural EOF after all admitted PCM has drained.
    pub finished: bool,
    /// Decode or device error. Never reinterpret it as natural completion.
    pub error: Option<String>,
}
/// Validate a seek before any decoder/device work; reject non-representable frame arithmetic.
pub fn validate_position(seconds: f64) -> Result<(), String> {
    if !seconds.is_finite() || seconds < 0. || seconds > u64::MAX as f64 / 384_000. {
        return Err("Invalid audio position.".into());
    }
    Ok(())
}
fn open_pcm_clock<T>(
    source_rate: u32,
    required_rate: Option<u32>,
    mut select: impl FnMut(Option<u32>, bool) -> Result<cpal::SupportedStreamConfig, String>,
    current: impl Fn() -> Result<(), String>,
    mut open: impl FnMut(cpal::SupportedStreamConfig) -> Result<T, String>,
) -> Result<T, String> {
    if required_rate.is_some() {
        return open(select(required_rate, true)?);
    }

    let preferred = (8_000..=384_000)
        .contains(&source_rate)
        .then_some(source_rate);
    let config = select(preferred, false)?;
    if Some(config.sample_rate()) != preferred {
        return open(config);
    }

    // Some hosts advertise rates they cannot open. Capture the ordinary
    // configuration before attempting to change the device clock.
    let fallback = select(None, false)
        .ok()
        .filter(|fallback| fallback.sample_rate() != config.sample_rate());
    match (open(config), fallback) {
        (Err(preferred_error), Some(fallback)) => {
            // A retired owner should not retry the device or report a stale
            // configuration error as a playback failure.
            current()?;
            let result = open(fallback);
            current()?;
            result.map_err(|fallback_error| {
                format!("{preferred_error} Default PCM output also failed: {fallback_error}")
            })
        }
        (result, _) => result,
    }
}

/// A local device stream and one bounded decoder worker, owned by the creating thread.
/// Drop stops future production; no callback locks, logging, IPC or track-sized buffer.
pub struct MinimalPlayer {
    observer: crate::queue::QueueObserver,
    profile_identity: Option<identity::Identity>,
    _stream: cpal::Stream,
    worker: Option<std::thread::JoinHandle<()>>,
    signals: Arc<Signals>,
    gain: Arc<Gain>,
    path: PathBuf,
    source_rate: u32,
    rate: u32,
    offset: f64,
    profile: Option<(
        crate::playback::PlaybackProfile,
        crate::playback::SourceGain,
    )>,
}
impl MinimalPlayer {
    /// Open the default device, initially paused; reading is progressive and bounded.
    pub fn open(path: &Path, gain: Arc<Gain>) -> Result<Self, String> {
        Self::open_admitted(path, gain, || Ok(()))
    }
    /// Recheck a captured owner between synchronous preparation stages and before publication.
    /// Retiring admission does not forcibly interrupt a filesystem/backend call already in flight.
    pub fn open_admitted(
        path: &Path,
        gain: Arc<Gain>,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Self, String> {
        Self::open_at(path, gain, 0., None, &current)
    }
    /// Open the same shared DSP session used by catalogue and remote playback.
    /// The source owner supplies normalization evidence; this adapter never analyzes or edits files.
    pub fn open_profile_admitted(
        path: &Path,
        gain: Arc<Gain>,
        profile: crate::playback::PlaybackProfile,
        source_gain: crate::playback::SourceGain,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Self, String> {
        profile.validate()?;
        Self::open_at(path, gain, 0., Some((profile, source_gain)), &current)
    }
    fn open_at(
        path: &Path,
        gain: Arc<Gain>,
        offset: f64,
        profile: Option<(
            crate::playback::PlaybackProfile,
            crate::playback::SourceGain,
        )>,
        current: &impl Fn() -> Result<(), String>,
    ) -> Result<Self, String> {
        current()?;
        let profile_identity = profile
            .as_ref()
            .and_then(|_| identity::Identity::capture(path));
        let (decoder, discard_frames) =
            PcmStreamDecoder::open_at_playback_offset(path, offset, current)?;
        if let Some(identity) = &profile_identity {
            identity.check(path)?;
        }
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No audio output device found.")?;
        let render = profile.as_ref().map(|(p, _)| p.render).unwrap_or_default();
        let source_rate = decoder.sample_rate;
        let render::Prepared {
            stream,
            producer,
            signals,
            rate,
            channels,
        } = open_pcm_clock(
            source_rate,
            render.output_rate,
            |requested, required| {
                crate::device_events::pcm_configuration_for_source(
                    &device,
                    decoder.channels as u16,
                    requested,
                    required,
                )
            },
            current,
            |config| {
                current()?;
                render::prepare(&device, config, render, profile.is_some(), &gain)
            },
        )?;
        current()?;
        let converter = if let Some((profile, source_gain)) = &profile {
            worker::Converter::profiled(
                &decoder,
                rate,
                channels,
                profile.clone(),
                *source_gain,
                gain.value(),
            )?
        } else {
            worker::Converter::new(&decoder, rate, channels, gain.value())?
        };
        let observer = producer.observer();
        current()?;
        let owned = signals.clone();
        let worker_gain = gain.clone();
        let worker = std::thread::Builder::new()
            .name("audio-preview-decode".into())
            .spawn(move || {
                if let Err(error) = worker::produce_with_gain(
                    decoder,
                    converter,
                    producer,
                    discard_frames,
                    &owned,
                    &worker_gain,
                ) && !owned.cancel.load(Ordering::Acquire)
                {
                    if let Ok(mut slot) = owned.error.lock() {
                        *slot = Some(error);
                    }
                    owned.failed.store(true, Ordering::Release);
                }
            })
            .map_err(|e| e.to_string())?;
        let player = Self {
            observer,
            profile_identity,
            _stream: stream,
            worker: Some(worker),
            signals,
            gain,
            path: path.to_owned(),
            source_rate,
            rate,
            offset,
            profile,
        };
        current()?;
        player._stream.play().map_err(|e| e.to_string())?;
        current()?;
        Ok(player)
    }
    /// Queue compatible filter changes on the decoder worker. False explicitly needs reopen.
    pub fn update_profile_filters(
        &mut self,
        next: crate::playback::PlaybackProfile,
    ) -> Result<bool, String> {
        let Some((captured, _)) = &self.profile else {
            return Ok(false);
        };
        let Some(effects) = captured.live_filters(&next, self.rate)? else {
            return Ok(false);
        };
        if self.signals.finished.load(Ordering::Acquire) {
            return Ok(false);
        }
        if self.signals.failed.load(Ordering::Acquire)
            || self.signals.cancel.load(Ordering::Acquire)
            || self
                .worker
                .as_ref()
                .is_none_or(|worker| worker.is_finished())
        {
            return Ok(false);
        }
        if !self
            .signals
            .effects
            .lock()
            .map_err(|_| "DSP update unavailable.")?
            .submit(effects)
        {
            return Ok(false);
        }
        if let Some((profile, _)) = &mut self.profile {
            *profile = next;
        }
        Ok(true)
    }
    /// Suspend consumption immediately; already decoded bounded PCM is retained.
    pub fn pause(&self) {
        self.signals.paused.store(true, Ordering::Release);
    }
    /// Resume consumption without rebuilding the stream.
    pub fn resume(&self) {
        self.signals.paused.store(false, Ordering::Release);
    }
    /// Reopen at a native FLAC packet or discard cancellable pre-roll for other sources.
    /// Prepare new PCM before replacing the stream; pause and gain are preserved.
    pub fn seek(&mut self, seconds: f64) -> Result<(), String> {
        self.seek_admitted(seconds, || Ok(()))
    }
    /// Keep the caller's exact owner through preparation and before replacing/resuming the stream.
    pub fn seek_admitted(
        &mut self,
        seconds: f64,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        current()?;
        if let Some(identity) = &self.profile_identity {
            identity.check(&self.path)?;
        }
        validate_position(seconds)?;
        let path = self.path.clone();
        let gain = self.gain.clone();
        let profile = self.profile.clone();
        let expected = self.profile_identity.clone();
        let admitted = || {
            current()?;
            if let Some(identity) = &expected {
                identity.check(&path)?;
            }
            Ok(())
        };
        replace_prepared(
            admitted,
            || {
                let next = Self::open_at(&path, gain, seconds, profile, &admitted)?;
                next.wait_for_seek_prefill(&admitted)?;
                Ok(next)
            },
            |next| {
                install_prepared(
                    self,
                    next,
                    &current,
                    |player| player.signals.paused.load(Ordering::Acquire),
                    Self::pause,
                    Self::resume,
                )
            },
        )
    }

    fn wait_for_seek_prefill(
        &self,
        current: &impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let render = self
            .profile
            .as_ref()
            .map(|(p, _)| p.render)
            .unwrap_or_default();
        let reserve = render.prefill_frames(self.rate)?;
        // A slow file or backend may still need the old buffering path. Do not
        // hold the control thread indefinitely waiting for a replacement.
        let deadline = Instant::now() + Duration::from_millis(u64::from(render.buffer_ms));
        loop {
            current()?;
            if let Some(error) = self.snapshot().error {
                return Err(error);
            }
            let callback = self.signals.callback_frames.load(Ordering::Acquire);
            let closed = self.observer.input_closed();
            let queue = self.observer.snapshot();
            if seek_prefilled(queue, reserve, callback, closed) || Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    /// Generated DSP observations from the decoder worker, possibly ahead of the device queue.
    pub fn dsp_diagnostics(&self) -> Option<crate::dsp::effects::DspDiagnostics> {
        *self
            .signals
            .diagnostics
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }
    /// Decoder evidence, never a claim about the device or post-DSP signal.
    pub fn source_integrity(&self) -> Option<crate::integrity::SourceReport> {
        self.signals
            .source
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    /// Decoded source PCM and opened stream rates in Hz, respectively.
    /// For DSD converted to PCM, the first value is the listening PCM rate.
    pub fn pcm_rates(&self) -> (u32, u32) {
        (self.source_rate, self.rate)
    }
    /// Control-thread queue counters without touching the real-time callback.
    pub fn output_health(&self) -> crate::integrity::OutputHealth {
        let p = self.observer.snapshot();
        crate::integrity::OutputHealth {
            device_latency: self.signals.latency.snapshot(),
            sample_rate: self.rate,
            capacity_frames: p.capacity_frames,
            queued_frames: p.queued_frames,
            underrun_frames: p.underrun_frames,
            driver_xruns: self.signals.driver_xruns.load(Ordering::Acquire),
        }
    }
    /// No UI/framework work is performed by the callback; poll on the application's control thread.
    pub fn snapshot(&self) -> Snapshot {
        let failed = self.signals.failed.load(Ordering::Acquire);
        Snapshot {
            position_secs: self.offset
                + self
                    .signals
                    .consumed
                    .load(Ordering::Acquire)
                    .min(self.signals.programme_frames.load(Ordering::Acquire))
                    as f64
                    / self.rate as f64,
            level: f64::from_bits(self.signals.level.load(Ordering::Relaxed)),
            finished: !failed && self.signals.playback_finished(self.signals.tail.elapsed()),
            error: if failed {
                self.signals
                    .error
                    .lock()
                    .ok()
                    .and_then(|e| e.clone())
                    .or_else(|| Some("Audio output failed.".into()))
            } else {
                None
            },
        }
    }
}
impl Drop for MinimalPlayer {
    fn drop(&mut self) {
        self.signals.paused.store(true, Ordering::Release);
        self.signals.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        // No retired worker accumulation. Stop/seek may wait for one regular-file decode read.
    }
}

fn seek_prefilled(
    queue: crate::queue::QueueSnapshot,
    reserve: usize,
    callback: usize,
    closed: bool,
) -> bool {
    callback != 0
        && (closed || queue.queued_frames >= reserve.max(callback).min(queue.capacity_frames))
}

// Keep the existing prepare/replace order testable without opening a physical device.
fn replace_prepared<T>(
    current: impl Fn() -> Result<(), String>,
    prepare: impl FnOnce() -> Result<T, String>,
    commit: impl FnOnce(T) -> Result<(), String>,
) -> Result<(), String> {
    current()?;
    let prepared = prepare();
    current()?;
    commit(prepared?)
}
// Replacing a visit drops/joins its previous worker, which can block after preparation admission.
fn install_prepared<T>(
    slot: &mut T,
    next: T,
    current: &impl Fn() -> Result<(), String>,
    paused: impl Fn(&T) -> bool,
    pause: impl Fn(&T),
    resume: impl Fn(&T),
) -> Result<(), String> {
    current()?;
    let was_paused = paused(slot);
    pause(slot);
    *slot = next;
    // Retirement joined the previous decoder; recheck before permitting any new audio.
    current()?;
    if !was_paused {
        resume(slot);
    }
    Ok(())
}
#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;

use crate::source_identity as identity;
