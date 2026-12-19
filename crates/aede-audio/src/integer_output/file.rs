//! Local source orchestration over the same native stream and integer queue as network playback.
use super::{Settings, Snapshot, StreamOutput};
use crate::{format::IntegerPcmFormat, integer::IntegerFileDecoder, source_identity::Identity};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub format: IntegerPcmFormat,
    pub total_frames: Option<u64>,
}
#[derive(Clone, Debug)]
pub struct FileSnapshot {
    pub output: Snapshot,
    pub position_frames: u64,
    pub epoch: u64,
    pub source_integrity: Option<crate::integrity::SourceReport>,
}
// `state` serializes seek acceptance with the worker's terminal decision.
struct Controls {
    accepting: AtomicBool,
    cancel: AtomicBool,
    paused: AtomicBool,
    seek: AtomicU64,
    state: Mutex<FileSnapshot>,
}
/// Explicit local original-integer playback; no catalogue, gain or DSP settings.
/// Owner checks precede native admission, every control poll, and final source EOF.
pub struct FilePlayer {
    info: Info,
    controls: Arc<Controls>,
    worker: Option<JoinHandle<Result<(), String>>>,
    close_error: Option<String>,
}
impl FilePlayer {
    pub fn open_admitted(
        path: &Path,
        device: &str,
        settings: Settings,
        current: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    ) -> Result<Self, String> {
        current()?;
        let identity = Identity::capture(path).ok_or("integer source identity is unavailable")?;
        let reader = IntegerFileDecoder::open(path).map_err(|e| e.to_string())?;
        identity.check(path)?;
        let info = Info {
            format: reader.format(),
            total_frames: reader.total_frames(),
        };
        drop(reader);
        let initial = FileSnapshot {
            output: Snapshot {
                supplied_frames: 0,
                consumed_frames: 0,
                queued_frames: 0,
                admitted: false,
                completed: false,
                stopped: false,
                error: None,
            },
            position_frames: 0,
            epoch: 0,
            source_integrity: None,
        };
        let controls = Arc::new(Controls {
            accepting: AtomicBool::new(true),
            cancel: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            seek: AtomicU64::new(u64::MAX),
            state: Mutex::new(initial),
        });
        let ctl = controls.clone();
        let path = path.to_owned();
        let device = device.to_owned();
        let owner = Arc::new(current);
        let worker = std::thread::Builder::new()
            .name("integer-source".into())
            .spawn(move || {
                let result = run(&path, &device, settings, info, identity, &ctl, &*owner);
                if let Ok(mut state) = ctl.state.lock() {
                    ctl.accepting.store(false, Ordering::Release);
                    state.output.stopped = true;
                    if let Err(error) = &result {
                        state.output.completed = false;
                        state.output.error = Some(error.clone());
                    }
                }
                result
            })
            .map_err(|e| e.to_string())?;
        let mut player = Self {
            info,
            controls,
            worker: Some(worker),
            close_error: None,
        };
        if let Err(error) = player.wait_ready(0) {
            return match player.close() {
                Ok(()) => Err(error),
                Err(cleanup) if cleanup == error => Err(error),
                Err(cleanup) => Err(format!("{error}; {cleanup}")),
            };
        }
        Ok(player)
    }
    pub fn info(&self) -> Info {
        self.info
    }
    pub fn pause(&self, paused: bool) {
        self.controls.paused.store(paused, Ordering::Release);
    }
    pub fn snapshot(&self) -> Result<FileSnapshot, String> {
        self.controls
            .state
            .lock()
            .map(|s| s.clone())
            .map_err(|_| "integer player observation is poisoned".into())
    }
    pub fn seek_frame(&mut self, frame: u64) -> Result<(), String> {
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished)
            || self.info.total_frames.is_some_and(|n| frame > n)
            || frame == u64::MAX
        {
            return Err("integer seek is outside the active source".into());
        }
        let mut state = self
            .controls
            .state
            .lock()
            .map_err(|_| "integer player observation is poisoned")?;
        if !self.controls.accepting.load(Ordering::Acquire) {
            return Err("integer source has already retired".into());
        }
        self.controls.seek.store(frame, Ordering::Release);
        state.output.completed = false;
        state.source_integrity = None;
        Ok(())
    }
    fn wait_ready(&self, epoch: u64) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let s = self.snapshot()?;
            if let Some(error) = s.output.error {
                return Err(error);
            }
            if s.epoch >= epoch && s.output.admitted {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err("integer output admission timed out".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    /// Retire the source and restore its device. Repeated calls retain a failure.
    pub fn close(&mut self) -> Result<(), String> {
        let Some(worker) = self.worker.take() else {
            return self.close_error.clone().map_or(Ok(()), Err);
        };
        self.controls.cancel.store(true, Ordering::Release);
        if let Ok(_state) = self.controls.state.lock() {
            self.controls.accepting.store(false, Ordering::Release);
        }
        let result = worker
            .join()
            .map_err(|_| "integer source worker panicked".to_owned())
            .and_then(|v| v);
        self.close_error = result.as_ref().err().cloned();
        if let Ok(mut state) = self.controls.state.lock() {
            state.output.stopped = true;
            if let Err(error) = &result {
                state.output.completed = false;
                state.output.error = Some(error.clone());
            }
        }
        result
    }
}
impl Drop for FilePlayer {
    fn drop(&mut self) {
        if self.worker.is_some()
            && let Err(error) = self.close()
        {
            eprintln!("integer player cleanup failed: {error}");
        }
    }
}
#[path = "file_worker.rs"]
mod worker;
use worker::run;
