//! Canonical integer queue to exact device bytes. The callback never allocates.
use crate::{
    exact_output::ExactPcmAdapter,
    native_output::state::{Fault, Signals},
    queue::PcmConsumer,
};
use std::sync::{Arc, atomic::Ordering};
pub(crate) struct Renderer {
    input: PcmConsumer<i32>,
    adapter: ExactPcmAdapter,
    signals: Arc<Signals>,
    reserve: usize,
    started: bool,
}
impl Renderer {
    pub fn new(
        input: PcmConsumer<i32>,
        adapter: ExactPcmAdapter,
        signals: Arc<Signals>,
        reserve: usize,
    ) -> Self {
        Self {
            input,
            adapter,
            signals,
            reserve,
            started: false,
        }
    }
    pub fn channels(&self) -> usize {
        usize::from(self.adapter.source_format().channels())
    }
    pub fn frame_bytes(&self) -> usize {
        self.channels()
            * self
                .adapter
                .output_format()
                .representation()
                .bytes_per_sample()
    }
    pub fn render(&mut self, output: &mut [u8]) {
        output.fill(0);
        if !output.len().is_multiple_of(self.frame_bytes()) {
            self.signals.fail(Fault::Buffer);
            return;
        }
        if self.signals.admitted.load(Ordering::Acquire)
            && self.input.input_closed()
            && self.input.available_frames() == 0
            && self.signals.fault.load(Ordering::Acquire) == 0
        {
            self.signals.source_finished.store(true, Ordering::Release);
        }
        if self.signals.cancel.load(Ordering::Acquire)
            || self.signals.fault.load(Ordering::Acquire) != 0
            || !self.signals.admitted.load(Ordering::Acquire)
            || self.signals.paused.load(Ordering::Acquire)
        {
            return;
        }
        if !self.started {
            if self.input.available_frames() < self.reserve && !self.input.input_closed() {
                return;
            }
            self.started = true;
        }
        let channels = self.channels();
        let frame_bytes = self.frame_bytes();
        for frame in output.chunks_exact_mut(frame_bytes) {
            if self.signals.fault.load(Ordering::Acquire) != 0
                || self.signals.cancel.load(Ordering::Acquire)
                || self.signals.paused.load(Ordering::Acquire)
            {
                break;
            }
            let mut source = [0; 2];
            match self.input.try_read_frame(&mut source[..channels]) {
                Ok(true) => {
                    if self
                        .adapter
                        .write_frame(&source[..channels], frame)
                        .is_err()
                    {
                        self.signals.fail(Fault::Buffer);
                        break;
                    }
                    self.signals.consumed.fetch_add(1, Ordering::Release);
                }
                Ok(false) if self.input.input_closed() => {
                    self.signals.source_finished.store(true, Ordering::Release);
                    break;
                }
                Ok(false) => {
                    self.signals.fail(Fault::Underrun);
                    break;
                }
                Err(_) => {
                    self.signals.fail(Fault::Source);
                    break;
                }
            }
        }
        if self.input.input_closed()
            && self.input.available_frames() == 0
            && self.signals.fault.load(Ordering::Acquire) == 0
        {
            self.signals.source_finished.store(true, Ordering::Release);
        }
    }
}
#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
