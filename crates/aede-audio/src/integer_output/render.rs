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
    output_channels: usize,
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
            output_channels: usize::from(adapter.source_format().channels()),
            adapter,
            signals,
            reserve,
            started: false,
        }
    }
    /// Keep source channels unchanged in the first slots of one HAL stream.
    /// Extra device channels contain only exact digital silence.
    pub fn with_output_channels(mut self, channels: usize) -> Result<Self, String> {
        if !(usize::from(self.adapter.source_format().channels())..=8).contains(&channels) {
            return Err("integer output needs one to eight channels covering the source".into());
        }
        self.output_channels = channels;
        Ok(self)
    }
    pub fn channels(&self) -> usize {
        self.output_channels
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
        let channels = usize::from(self.adapter.source_format().channels());
        let source_bytes = channels
            * self
                .adapter
                .output_format()
                .representation()
                .bytes_per_sample();
        let frame_bytes = self.frame_bytes();
        for frame in output.chunks_exact_mut(frame_bytes) {
            if self.signals.fault.load(Ordering::Acquire) != 0
                || self.signals.cancel.load(Ordering::Acquire)
                || self.signals.paused.load(Ordering::Acquire)
            {
                break;
            }
            let mut source = [0; 2];
            let read = self.input.try_read_frame(&mut source[..channels]);
            let (read, closed) = final_read(&mut self.input, read, &mut source[..channels]);
            match read {
                Ok(true) => {
                    if self
                        .adapter
                        .write_frame(&source[..channels], &mut frame[..source_bytes])
                        .is_err()
                    {
                        self.signals.fail(Fault::Buffer);
                        break;
                    }
                    self.signals.consumed.fetch_add(1, Ordering::Release);
                }
                Ok(false) if closed => {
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
// Observing close acquires the producer's final publication. An earlier empty
// read cannot establish EOF: the last frame may have been committed between them.
fn final_read(
    input: &mut PcmConsumer<i32>,
    read: Result<bool, crate::queue::FrameReadError>,
    frame: &mut [i32],
) -> (Result<bool, crate::queue::FrameReadError>, bool) {
    if !matches!(read, Ok(false)) {
        return (read, false);
    }
    let closed = input.input_closed();
    let read = if closed {
        input.try_read_frame(frame)
    } else {
        read
    };
    (read, closed)
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
