//! Callbacks copy bounded samples only. Any callback error or queue overflow invalidates capture.
use super::capture_clock::Block;
use cpal::{FromSample, Sample, SampleFormat, SizedSample, traits::DeviceTrait};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub(super) fn input(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    channel: usize,
    queue: rtrb::Producer<f64>,
    blocks: rtrb::Producer<Block>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    fn build<T: Sample + SizedSample>(
        d: &cpal::Device,
        c: &cpal::SupportedStreamConfig,
        channel: usize,
        mut q: rtrb::Producer<f64>,
        mut blocks: rtrb::Producer<Block>,
        failed: Arc<AtomicBool>,
    ) -> Result<cpal::Stream, String>
    where
        f64: FromSample<T>,
    {
        let error = failed.clone();
        let channels = usize::from(c.channels());
        d.build_input_stream(
            c.config(),
            move |data: &[T], info| {
                if data.is_empty() || !data.len().is_multiple_of(channels) {
                    failed.store(true, Ordering::Release);
                    return;
                }
                for frame in data.chunks_exact(channels) {
                    let v = frame[channel].to_sample::<f64>();
                    if !v.is_finite() || v.abs() >= 0.98 || q.push(v).is_err() {
                        failed.store(true, Ordering::Release);
                        return;
                    }
                }
                if blocks
                    .push(Block {
                        frames: data.len() / channels,
                        capture: info.timestamp().capture,
                    })
                    .is_err()
                {
                    failed.store(true, Ordering::Release);
                }
            },
            move |_| error.store(true, Ordering::Release),
            None,
        )
        .map_err(|e| e.to_string())
    }
    match config.sample_format() {
        SampleFormat::F32 => build::<f32>(device, config, channel, queue, blocks, failed),
        SampleFormat::I16 => build::<i16>(device, config, channel, queue, blocks, failed),
        SampleFormat::I32 => build::<i32>(device, config, channel, queue, blocks, failed),
        _ => Err("Unsupported microphone format.".into()),
    }
}
pub(super) fn output(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    channel: usize,
    probe: Arc<Vec<f64>>,
    cancel: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    fn build<T: Sample + SizedSample + FromSample<f64>>(
        d: &cpal::Device,
        c: &cpal::SupportedStreamConfig,
        channel: usize,
        probe: Arc<Vec<f64>>,
        cancel: Arc<AtomicBool>,
        failed: Arc<AtomicBool>,
    ) -> Result<cpal::Stream, String> {
        let channels = usize::from(c.channels());
        let mut frame_index = 0usize;
        d.build_output_stream(
            c.config(),
            move |data: &mut [T], _| {
                for frame in data.chunks_exact_mut(channels) {
                    let gain = if cancel.load(Ordering::Acquire) {
                        0.
                    } else {
                        (frame_index as f64 / 4800.).min(1.)
                            * ((192000_usize.saturating_sub(frame_index)) as f64 / 4800.).min(1.)
                    };
                    let value = probe[frame_index % probe.len()] * gain;
                    for (i, v) in frame.iter_mut().enumerate() {
                        *v = T::from_sample(if i == channel { value } else { 0. });
                    }
                    frame_index = frame_index.saturating_add(1);
                }
            },
            move |_| failed.store(true, Ordering::Release),
            None,
        )
        .map_err(|e| e.to_string())
    }
    match config.sample_format() {
        SampleFormat::F32 => build::<f32>(device, config, channel, probe, cancel, failed),
        SampleFormat::I16 => build::<i16>(device, config, channel, probe, cancel, failed),
        SampleFormat::I32 => build::<i32>(device, config, channel, probe, cancel, failed),
        _ => Err("Unsupported measurement output format.".into()),
    }
}
