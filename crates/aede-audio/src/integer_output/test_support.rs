//! Device-free native lifecycle oracle; it records accepted source bytes, never idle padding.
use super::{Settings, render::Renderer};
use crate::{
    exact_output::{ExactOutputFormat, ExactPcmAdapter, ExactSampleRepresentation},
    format::IntegerPcmFormat,
    native_output::{
        driver::{self, FactoryFor},
        state::Signals,
    },
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
#[derive(Default)]
pub(super) struct Record {
    pub tail_ms: AtomicU64,
    pub opened: AtomicUsize,
    pub closed: AtomicUsize,
    pub bytes: Mutex<Vec<u8>>,
    pub retired: AtomicBool,
    pub retire_on_open: AtomicBool,
}
struct Device {
    render: Renderer,
    signals: Arc<Signals>,
    record: Arc<Record>,
    frame_bytes: usize,
}
impl driver::Driver for Device {
    fn verify(&self) -> Result<(), String> {
        Ok(())
    }
    fn tail(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.record.tail_ms.load(Ordering::Acquire))
    }
    fn close(&mut self) -> Result<(), String> {
        self.record.closed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn service(&mut self) -> Result<(), driver::ServiceError> {
        let before = self.signals.consumed.load(Ordering::Acquire);
        let mut bytes = [0; 64];
        self.render.render(&mut bytes);
        let frames = self.signals.consumed.load(Ordering::Acquire) - before;
        self.record
            .bytes
            .lock()
            .map_err(|_| "test recorder poisoned")?
            .extend_from_slice(&bytes[..frames as usize * self.frame_bytes]);
        Ok(())
    }
}
pub(super) fn factory(
    record: Arc<Record>,
    settings: Settings,
) -> FactoryFor<IntegerPcmFormat, i32> {
    Arc::new(move |fmt, input, signals| {
        record.opened.fetch_add(1, Ordering::SeqCst);
        if record.retire_on_open.load(Ordering::Acquire) {
            record.retired.store(true, Ordering::Release);
        }
        let out = ExactOutputFormat::new(
            fmt.sample_rate(),
            fmt.layout(),
            ExactSampleRepresentation::Signed32Le,
            Some(32),
        )
        .map_err(|e| e.to_string())?;
        let adapter = ExactPcmAdapter::new(fmt, out).map_err(|e| e.to_string())?;
        let (_, reserve) = settings.frames(fmt.sample_rate())?;
        let frame_bytes = usize::from(fmt.channels()) * 4;
        Ok(Box::new(Device {
            render: Renderer::new(input, adapter, signals.clone(), reserve),
            signals,
            record: record.clone(),
            frame_bytes,
        }))
    })
}
