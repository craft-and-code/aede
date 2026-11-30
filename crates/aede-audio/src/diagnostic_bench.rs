//! Explicit silent decode → float64 DSP → queue → device-word conversion benchmark.
//! No device is opened. Results are software timings, never acoustic latency or CPU utilisation.
use crate::{
    decode::PcmStreamDecoder,
    device_samples::DeviceSample,
    dsp::{ChannelLayout, OutputQuantizer, PcmFormat, QuantizationMode},
    playback::{PlaybackProfile, PlaybackSession, SourceGain},
    queue::{PcmConsumer, PcmProducer, pcm_queue},
};
use cpal::SampleFormat;
use serde_json::{Value, json};
use std::{path::Path, time::Instant};
mod synthetic;
pub use synthetic::run_synthetic;

/// Explicit output of the experiment; no device negotiation or automatic downmix occurs.
#[derive(Clone)]
pub struct Settings {
    pub profile: PlaybackProfile,
    pub volume: f64,
    pub rate: Option<u32>,
    pub layout: Option<ChannelLayout>,
    pub sample_format: SampleFormat,
    pub quantization: QuantizationMode,
    /// Bound work on a deliberately selected file. Reaching it is a partial decode, not EOF.
    pub maximum_frames: u64,
}
trait Sink {
    fn push(&mut self, pcm: &[f64]) -> Result<(), String>;
}
struct Output<T> {
    producer: PcmProducer,
    consumer: PcmConsumer,
    buffer: Vec<T>,
    quantizer: OutputQuantizer,
    mono: bool,
}
impl<T: DeviceSample> Sink for Output<T> {
    fn push(&mut self, pcm: &[f64]) -> Result<(), String> {
        for block in pcm.chunks(self.buffer.len()) {
            if self
                .producer
                .write_samples(block)
                .map_err(|e| e.to_string())?
                != block.len()
            {
                return Err("benchmark queue did not retain a complete block".into());
            }
            if self.mono {
                let mut frame = [0.; 2];
                for target in &mut self.buffer[..block.len() / 2] {
                    if !self
                        .consumer
                        .try_read_frame(&mut frame)
                        .map_err(|e| format!("benchmark mono queue: {e:?}"))?
                    {
                        return Err("missing benchmark mono frame".into());
                    }
                    *target = T::from_pcm((frame[0] + frame[1]) * 0.5, &mut self.quantizer);
                }
            } else {
                self.consumer.render_mapped(
                    &mut self.buffer[..block.len()],
                    T::EQUILIBRIUM,
                    |sample| T::from_pcm(sample, &mut self.quantizer),
                );
            }
            std::hint::black_box(&self.buffer[..block.len()]);
        }
        Ok(())
    }
}
fn sink(
    format: SampleFormat,
    channels: usize,
    mode: QuantizationMode,
    mono: bool,
) -> Result<Box<dyn Sink>, String> {
    fn make<T: DeviceSample + 'static>(
        channels: usize,
        mode: QuantizationMode,
        mono: bool,
    ) -> Result<Box<dyn Sink>, String> {
        let (producer, consumer) = pcm_queue(channels, 512, true).map_err(|e| e.to_string())?;
        Ok(Box::new(Output {
            producer,
            consumer,
            buffer: vec![T::EQUILIBRIUM; 256 * channels],
            quantizer: OutputQuantizer::new(mode),
            mono,
        }))
    }
    match format {
        SampleFormat::I8 => make::<i8>(channels, mode, mono),
        SampleFormat::I16 => make::<i16>(channels, mode, mono),
        SampleFormat::I24 => make::<cpal::I24>(channels, mode, mono),
        SampleFormat::I32 => make::<i32>(channels, mode, mono),
        SampleFormat::I64 => make::<i64>(channels, mode, mono),
        SampleFormat::U8 => make::<u8>(channels, mode, mono),
        SampleFormat::U16 => make::<u16>(channels, mode, mono),
        SampleFormat::U24 => make::<cpal::U24>(channels, mode, mono),
        SampleFormat::U32 => make::<u32>(channels, mode, mono),
        SampleFormat::U64 => make::<u64>(channels, mode, mono),
        SampleFormat::F32 => make::<f32>(channels, mode, mono),
        SampleFormat::F64 => make::<f64>(channels, mode, mono),
        _ => Err("unsupported benchmark output word format".into()),
    }
}
/// Read a caller-selected regular source without writing it, running the same decoder/session/
/// device converter as playback. Caller admission/cancellation is checked between packets.
pub fn run(
    path: &Path,
    settings: &Settings,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Value, String> {
    current()?;
    if settings.maximum_frames == 0 || settings.maximum_frames > 384_000 * 60 {
        return Err(
            "benchmark needs a bounded frame limit of at most 60 seconds at 384 kHz".into(),
        );
    }
    let begin = Instant::now();
    let mut decoder = PcmStreamDecoder::open_for_playback(path).map_err(|e| e.to_string())?;
    let input = PcmFormat::with_layout(
        decoder.sample_rate,
        ChannelLayout::from_mask(decoder.channel_mask.ok_or("unknown source speakers")?)
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let output_rate = settings.rate.unwrap_or(input.sample_rate());
    let output_layout = settings.layout.unwrap_or(input.layout());
    let mut session = PlaybackSession::with_output_layout(
        input,
        output_rate,
        if output_layout == ChannelLayout::MONO {
            ChannelLayout::STEREO
        } else {
            output_layout
        },
        settings.profile.clone(),
        settings.volume,
    )?;
    session.begin_track(0, SourceGain::AlreadyApplied { peak: None })?;
    let processed_channels = usize::from(session.output_format().channels());
    let output = PcmFormat::with_layout(output_rate, output_layout).map_err(|e| e.to_string())?;
    let channels = usize::from(input.channels());
    let mut sink = sink(
        settings.sample_format,
        processed_channels,
        settings.quantization,
        output_layout == ChannelLayout::MONO,
    )?;
    let setup_ms = begin.elapsed().as_secs_f64() * 1000.;
    let mut decoded = 0u64;
    let mut produced = 0u64;
    let mut decode_ms = 0.;
    let mut dsp_ms = 0.;
    let mut sink_ms = 0.;
    let mut times = Vec::new();
    let mut complete = false;
    while decoded < settings.maximum_frames {
        current()?;
        let before = Instant::now();
        let chunk = decoder.next_chunk_f64().map_err(|e| e.to_string())?;
        decode_ms += before.elapsed().as_secs_f64() * 1000.;
        let Some(chunk) = chunk else {
            complete = true;
            break;
        };
        let frames = (chunk.len() / channels).min((settings.maximum_frames - decoded) as usize);
        for part in chunk[..frames * channels].chunks(256 * channels) {
            current()?;
            let before = Instant::now();
            let pcm = session.push_source(part, settings.volume)?;
            dsp_ms += before.elapsed().as_secs_f64() * 1000.;
            produced += (pcm.samples.len() / processed_channels) as u64;
            let at = Instant::now();
            sink.push(pcm.samples)?;
            sink_ms += at.elapsed().as_secs_f64() * 1000.;
            times.push(before.elapsed().as_secs_f64() * 1000.);
        }
        decoded += frames as u64;
    }
    let before = Instant::now();
    for pcm in [
        session.end_track(settings.volume)?.samples.to_vec(),
        session.finish(settings.volume)?.samples.to_vec(),
    ] {
        produced += (pcm.len() / processed_channels) as u64;
        sink.push(&pcm)?;
    }
    let finish_ms = before.elapsed().as_secs_f64() * 1000.;
    current()?;
    if decoded == 0 {
        return Err("benchmark source has no PCM frames".into());
    }
    times.sort_by(f64::total_cmp);
    let quantile = |percent: usize| times[(times.len() * percent).div_ceil(100).saturating_sub(1)];
    Ok(
        json!({"version":1,"scope":"decode_dsp_queue_conversion","input":{"rate":input.sample_rate(),"channels":input.channels(),"mask":input.layout().mask()},"output":{"rate":output.sample_rate(),"channels":output.channels(),"mask":output.layout().mask(),"sampleFormat":settings.sample_format.to_string()},"inputFrames":decoded,"outputFrames":produced,"complete":complete,"setupMs":setup_ms,"decodeMs":decode_ms,"dspMs":dsp_ms,"queueConversionMs":sink_ms,"finishMs":finish_ms,"wallMs":begin.elapsed().as_secs_f64()*1000.,"audioMs":decoded as f64*1000./f64::from(input.sample_rate()),"blocks":times.len(),"medianBlockMs":quantile(50),"p95BlockMs":quantile(95),"p99BlockMs":quantile(99),"maximumBlockMs":times.last(),"timingScope":"block_times_exclude_packet_decode","outputBufferBytes":256*processed_channels*settings.sample_format.sample_size()}),
    )
}
#[cfg(test)]
#[path = "diagnostic_bench_tests.rs"]
mod tests;
