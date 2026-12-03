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
    /// Return time spent on the checksum, excluded from processing timings.
    fn push(&mut self, pcm: &[f64]) -> Result<f64, String>;
    fn fingerprint(&self) -> u64;
    fn words(&self) -> u64;
}
// Preserve every final word bit, including float mantissas and wide integer low bits.
trait Word: DeviceSample {
    fn bits(self) -> u64;
}
macro_rules! integer_words {
    ($($ty:ty),+) => { $(impl Word for $ty { fn bits(self) -> u64 { self as u64 } })+ };
}
integer_words!(i8, i16, i32, i64, u8, u16, u32, u64);
impl Word for f32 {
    fn bits(self) -> u64 {
        u64::from(self.to_bits())
    }
}
impl Word for f64 {
    fn bits(self) -> u64 {
        self.to_bits()
    }
}
impl Word for cpal::I24 {
    fn bits(self) -> u64 {
        self.inner() as u64
    }
}
impl Word for cpal::U24 {
    fn bits(self) -> u64 {
        self.inner() as u64
    }
}
const FINGERPRINT_SEED: u64 = 0xcbf29ce484222325;
struct Output<T> {
    producer: PcmProducer,
    consumer: PcmConsumer,
    buffer: Vec<T>,
    quantizer: OutputQuantizer,
    mono: bool,
    fingerprint: u64,
    words: u64,
}
impl<T: Word> Sink for Output<T> {
    fn fingerprint(&self) -> u64 {
        self.fingerprint
    }
    fn words(&self) -> u64 {
        self.words
    }
    fn push(&mut self, pcm: &[f64]) -> Result<f64, String> {
        let mut checksum_ms = 0.;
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
            let count = if self.mono {
                block.len() / 2
            } else {
                block.len()
            };
            let before = Instant::now();
            // Repeatability check only, not a cryptographic integrity assertion.
            for word in &self.buffer[..count] {
                self.fingerprint = (self.fingerprint ^ word.bits()).wrapping_mul(0x100000001b3);
            }
            self.words += count as u64;
            checksum_ms += before.elapsed().as_secs_f64() * 1000.;
            std::hint::black_box(&self.buffer[..count]);
        }
        Ok(checksum_ms)
    }
}
fn sink(
    format: SampleFormat,
    channels: usize,
    mode: QuantizationMode,
    mono: bool,
) -> Result<Box<dyn Sink>, String> {
    fn make<T: Word + 'static>(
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
            fingerprint: FINGERPRINT_SEED,
            words: 0,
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
            let checksum_ms = sink.push(pcm.samples)?;
            sink_ms += (at.elapsed().as_secs_f64() * 1000. - checksum_ms).max(0.);
            times.push((before.elapsed().as_secs_f64() * 1000. - checksum_ms).max(0.));
        }
        decoded += frames as u64;
    }
    let before = Instant::now();
    let tails = [
        session.end_track(settings.volume)?.samples.to_vec(),
        session.finish(settings.volume)?.samples.to_vec(),
    ];
    let mut checksum_ms = 0.;
    for pcm in &tails {
        produced += (pcm.len() / processed_channels) as u64;
        checksum_ms += sink.push(pcm)?;
    }
    let finish_ms = (before.elapsed().as_secs_f64() * 1000. - checksum_ms).max(0.);
    let written = sink.words();
    if !written.is_multiple_of(u64::from(output.channels()))
        || written / u64::from(output.channels()) != produced
    {
        return Err("benchmark sink lost or duplicated output frames".into());
    }
    let fingerprint = sink.fingerprint();
    current()?;
    if decoded == 0 {
        return Err("benchmark source has no PCM frames".into());
    }
    times.sort_by(f64::total_cmp);
    let quantile = |percent: usize| times[(times.len() * percent).div_ceil(100).saturating_sub(1)];
    Ok(
        json!({"version":1,"scope":"decode_dsp_queue_conversion","pcmFingerprint":format!("{fingerprint:016x}"),"fingerprintScope":"final_device_words","diagnostics":crate::playback::diagnostics_json(&session.diagnostics()),"input":{"rate":input.sample_rate(),"channels":input.channels(),"mask":input.layout().mask()},"output":{"rate":output.sample_rate(),"channels":output.channels(),"mask":output.layout().mask(),"sampleFormat":settings.sample_format.to_string()},"inputFrames":decoded,"outputFrames":written/u64::from(output.channels()),"complete":complete,"setupMs":setup_ms,"decodeMs":decode_ms,"dspMs":dsp_ms,"queueConversionMs":sink_ms,"finishMs":finish_ms,"wallMs":begin.elapsed().as_secs_f64()*1000.,"audioMs":decoded as f64*1000./f64::from(input.sample_rate()),"blocks":times.len(),"medianBlockMs":quantile(50),"p95BlockMs":quantile(95),"p99BlockMs":quantile(99),"maximumBlockMs":times.last(),"timingScope":"block_times_exclude_packet_decode","outputBufferBytes":256*processed_channels*settings.sample_format.sample_size()}),
    )
}
#[cfg(test)]
#[path = "diagnostic_bench_tests.rs"]
mod tests;
