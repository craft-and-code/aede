//! Callback-side rendering: preallocated queue, atomics and device conversion only.
use super::*;
use crate::queue::PcmConsumer;
use crate::{
    device_samples::DeviceSample,
    dsp::{OutputQuantizer, QuantizationMode},
};
use cpal::{SampleFormat, SupportedStreamConfig};
fn render<T: DeviceSample>(
    data: &mut [T],
    ring: &mut PcmConsumer,
    signals: &Signals,
    gain: &Gain,
    quantizer: &mut OutputQuantizer,
) {
    if signals.paused.load(Ordering::Acquire) || signals.failed.load(Ordering::Acquire) {
        data.fill(T::EQUILIBRIUM);
        signals.level.store(0_f64.to_bits(), Ordering::Relaxed);
        mark_drained(ring, signals);
        return;
    }
    let processed = signals.processed.load(Ordering::Acquire);
    let muted = gain.muted.load(Ordering::Relaxed);
    let volume = if processed {
        // Post-mix volume has already been applied before protection.
        1.
    } else {
        gain.volume()
    };
    quantizer.set_mode(if processed {
        QuantizationMode::Tpdf
    } else {
        QuantizationMode::PreserveExact
    });
    let mut energy = 0_f64;
    ring.render_mapped(data, T::EQUILIBRIUM, |sample| {
        // The queue and DSP retain programme audio so unmuting is immediate.
        if muted {
            return T::EQUILIBRIUM;
        }
        let value = sample * volume;
        energy += value.powi(2);
        T::from_pcm(value, quantizer)
    });
    // This meter includes output silence; clock counts only actual source consumption.
    let level = if data.is_empty() {
        0.
    } else {
        ((energy / data.len() as f64).sqrt() * 4.).min(1.)
    };
    signals.level.store(level.to_bits(), Ordering::Relaxed);
    // The consumer's snapshot is callback-local except for atomic counters.
    signals
        .consumed
        .store(ring.consumed_frames(), Ordering::Release);
    mark_drained(ring, signals);
}
fn mark_drained(ring: &PcmConsumer, signals: &Signals) {
    // The producer may seal an already empty queue after the last audio callback.
    // A paused callback can observe that boundary without consuming a frame.
    if ring.input_closed()
        && ring.available_frames() == 0
        && !ring.has_failed()
        && !signals.failed.load(Ordering::Acquire)
        && !signals.cancel.load(Ordering::Acquire)
    {
        signals.finished.store(true, Ordering::Release);
    }
}
struct CallbackTiming {
    at: std::time::Duration,
    delay: std::time::Duration,
    buffer: std::time::Duration,
}
fn render_callback<T: DeviceSample>(
    data: &mut [T],
    ring: &mut PcmConsumer,
    signals: &Signals,
    gain: &Gain,
    quantizer: &mut OutputQuantizer,
    timing: CallbackTiming,
) {
    let before = ring.consumed_frames();
    render(data, ring, signals, gain, quantizer);
    let drained = signals.finished.load(Ordering::Acquire);
    signals.tail.observe(
        timing.at,
        crate::output_tail::Rendered {
            audio: ring.consumed_frames() != before,
            silent_tail: drained,
        },
        drained,
        timing.delay,
        timing.buffer,
    );
}
fn handle_output_error(kind: cpal::ErrorKind, signals: &Signals) {
    signals.latency.clear();
    if kind == cpal::ErrorKind::Xrun {
        signals.driver_xruns.fetch_add(1, Ordering::Relaxed);
    }
    // CPAL's Xrun reports a missed deadline without invalidating the stream.
    // Retiring the producer here turns one recoverable glitch into a permanent stop.
    if !crate::device_events::recoverable(kind) {
        signals.failed.store(true, Ordering::Release);
    }
}
pub(super) fn build(
    device: &cpal::Device,
    config: SupportedStreamConfig,
    mut ring: PcmConsumer,
    signals: Arc<Signals>,
    gain: Arc<Gain>,
) -> Result<cpal::Stream, String> {
    macro_rules! build {
        ($ty:ty) => {{
            let failed = signals.clone();
            let mut quantizer = OutputQuantizer::default();
            crate::device_events::prepare_pcm_clock(device, config.sample_rate())?;
            device
                .build_output_stream(
                    config.config(),
                    move |data: &mut [$ty], info| {
                        let callback_at = signals.tail.elapsed();
                        let at = info.timestamp();
                        let delay = at.playback.duration_since(at.callback);
                        let frames = data.len() / usize::from(config.channels());
                        signals.callback_frames.store(frames, Ordering::Release);
                        signals.latency.observe(delay, frames);
                        render_callback(
                            data,
                            &mut ring,
                            &signals,
                            &gain,
                            &mut quantizer,
                            CallbackTiming {
                                at: callback_at,
                                delay,
                                buffer: std::time::Duration::from_secs_f64(
                                    frames as f64 / f64::from(config.sample_rate()),
                                ),
                            },
                        );
                    },
                    move |error| handle_output_error(error.kind(), &failed),
                    None,
                )
                .map_err(|e| e.to_string())
        }};
    }
    match config.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::F64 => build!(f64),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I32 => build!(i32),
        SampleFormat::I8 => build!(i8),
        SampleFormat::U8 => build!(u8),
        SampleFormat::I24 => build!(cpal::I24),
        SampleFormat::I64 => build!(i64),
        SampleFormat::U24 => build!(cpal::U24),
        SampleFormat::U16 => build!(u16),
        SampleFormat::U32 => build!(u32),
        SampleFormat::U64 => build!(u64),
        _ => Err("Unsupported audio output sample format.".into()),
    }
}
#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
