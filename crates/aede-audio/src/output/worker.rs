//! Bounded background decode and existing aede-dsp format adaptation.
use super::*;
use crate::{
    dsp::{ChannelLayout, PcmFormat, RateConverter, StereoDownmixer},
    queue::PcmProducer,
};
/// Adapt only channels and rate required by the device, without loudness/EQ.
pub(super) struct Converter {
    input_channels: usize,
    output_channels: usize,
    downmix: Option<StereoDownmixer>,
    rate: Option<RateConverter>,
    scratch: Vec<f64>,
    session: Option<crate::playback::PlaybackSession>,
    programme: u64,
}
impl Converter {
    pub fn dsp_channels(&self) -> usize {
        self.session
            .as_ref()
            .map_or(self.output_channels, |session| {
                usize::from(session.output_format().channels())
            })
    }

    pub fn new(
        decoder: &PcmStreamDecoder,
        rate: u32,
        channels: u16,
        volume: f64,
    ) -> Result<Self, String> {
        if channels > 2 {
            return Self::profiled(
                decoder,
                rate,
                channels,
                crate::playback::PlaybackProfile::neutral(),
                crate::playback::SourceGain::Unprocessed {
                    gain_db: 0.,
                    peak: None,
                },
                volume,
            );
        }
        let downmix = if decoder.channels > 2 && channels <= 2 {
            let layout =
                ChannelLayout::from_mask(decoder.channel_mask.ok_or("Missing speaker positions.")?)
                    .map_err(|e| e.to_string())?;
            Some(StereoDownmixer::new(layout).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let input = PcmFormat::new(decoder.sample_rate, channels).map_err(|e| e.to_string())?;
        let rate = if rate != decoder.sample_rate {
            Some(RateConverter::new(input, rate).map_err(|e| e.to_string())?)
        } else {
            None
        };
        Ok(Self {
            input_channels: decoder.channels,
            output_channels: channels as usize,
            downmix,
            rate,
            scratch: Vec::new(),
            session: None,
            programme: 0,
        })
    }
    pub fn profiled(
        decoder: &PcmStreamDecoder,
        rate: u32,
        channels: u16,
        profile: crate::playback::PlaybackProfile,
        gain: crate::playback::SourceGain,
        volume: f64,
    ) -> Result<Self, String> {
        if !(1..=8).contains(&channels) {
            return Err("Unsupported native output channel count.".into());
        }
        let input = match decoder.channel_mask {
            Some(mask) => PcmFormat::with_layout(
                decoder.sample_rate,
                ChannelLayout::from_mask(mask).map_err(|e| e.to_string())?,
            ),
            None if decoder.channels <= 2 => {
                PcmFormat::new(decoder.sample_rate, decoder.channels as u16)
            }
            None => return Err("Missing speaker positions.".into()),
        }
        .map_err(|e| e.to_string())?;
        if usize::from(input.channels()) != decoder.channels {
            return Err("Source speaker positions disagree with the decoder.".into());
        }
        // A stereo source remains a stereo DSP programme even on a wide-only interface.
        // Padding to the physical channel count happens after its final filters/protector.
        let output_layout = if channels > 2 && input.channels() > 2 {
            if channels == input.channels() {
                input.layout()
            } else if channels == 8 {
                ChannelLayout::Mask(0x63f)
            } else {
                return Err("Incompatible native speaker count.".into());
            }
        } else {
            ChannelLayout::STEREO
        };
        let mut session = crate::playback::PlaybackSession::with_output_layout(
            input,
            rate,
            output_layout,
            profile,
            volume,
        )?;
        session.begin_track(0, gain)?;
        Ok(Self {
            input_channels: decoder.channels,
            output_channels: usize::from(channels),
            downmix: None,
            rate: None,
            scratch: Vec::new(),
            session: Some(session),
            programme: 0,
        })
    }
    fn adapt_profile(&mut self, input: &[f64], last: bool, volume: f64) -> Result<&[f64], String> {
        let session = self
            .session
            .as_mut()
            .ok_or("Playback session unavailable.")?;
        self.scratch.clear();
        let output_channels = usize::from(session.output_format().channels());
        let mut collect = |block: crate::playback::PlaybackBlock<'_>| {
            self.programme +=
                (block.samples.len() - block.tail_samples.len()) as u64 / output_channels as u64;
            for frame in block.samples.chunks_exact(output_channels) {
                if self.output_channels == 1 {
                    self.scratch.push((frame[0] + frame[1]) * 0.5);
                } else {
                    self.scratch.extend_from_slice(frame);
                    self.scratch.resize(
                        self.scratch.len() + self.output_channels - output_channels,
                        0.,
                    );
                }
            }
        };
        if last {
            collect(session.end_track(volume)?);
            collect(session.finish(volume)?);
        } else {
            collect(session.push_source(input, volume)?);
        }
        Ok(&self.scratch)
    }
    fn emit(
        &mut self,
        producer: &mut PcmProducer,
        input: &[f64],
        last: bool,
        volume: f64,
        signals: &Signals,
    ) -> Result<(), String> {
        if self.session.is_some() {
            let effects = signals
                .effects
                .lock()
                .map_err(|_| "DSP update unavailable.")?
                .take(last);
            if let (Some(effects), Some(session)) = (effects, self.session.as_mut()) {
                session.transition_filters(effects)?;
            }
            self.adapt_profile(input, last, volume)?;
            *signals
                .diagnostics
                .lock()
                .map_err(|_| "DSP diagnostics unavailable.")? =
                self.session.as_ref().map(|s| s.diagnostics());
            // Publish the source-time ceiling before a consumer can hear the causal tail.
            signals
                .programme_frames
                .store(self.programme, Ordering::Release);
            publish(producer, &self.scratch, signals)
        } else {
            publish(producer, self.adapt(input, last)?, signals)
        }
    }
    #[cfg(test)]
    fn adapt_volume(&mut self, input: &[f64], last: bool, volume: f64) -> Result<&[f64], String> {
        if self.session.is_some() {
            self.adapt_profile(input, last, volume)
        } else {
            self.adapt(input, last)
        }
    }
    fn adapt(&mut self, input: &[f64], last: bool) -> Result<&[f64], String> {
        self.scratch.clear();
        let frames = input.len() / self.input_channels;
        if let Some(downmix) = &self.downmix {
            self.scratch.resize(frames * 2, 0.);
            downmix
                .process(input, &mut self.scratch)
                .map_err(|e| e.to_string())?;
            if self.output_channels == 1 {
                for i in 0..frames {
                    self.scratch[i] = (self.scratch[2 * i] + self.scratch[2 * i + 1]) * 0.5;
                }
                self.scratch.truncate(frames);
            }
        } else {
            for frame in input.chunks_exact(self.input_channels) {
                match (self.input_channels, self.output_channels) {
                    (1, 2) => self.scratch.extend_from_slice(&[frame[0], frame[0]]),
                    (2, 1) => self.scratch.push((frame[0] + frame[1]) * 0.5),
                    _ => self.scratch.extend_from_slice(frame),
                }
            }
        }
        let samples = if let Some(rate) = &mut self.rate {
            rate.push(&self.scratch, last).map_err(|e| e.to_string())?
        } else {
            &mut self.scratch
        };
        // The shared bounded queue accepts guarded device PCM, never NaN/overflow.
        crate::dsp::protect_output(samples).map_err(|e| e.to_string())?;
        Ok(samples)
    }
}
fn publish(
    producer: &mut PcmProducer,
    mut samples: &[f64],
    signals: &Signals,
) -> Result<(), String> {
    while !samples.is_empty() {
        if signals.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        if signals.failed.load(Ordering::Acquire) {
            return Err("Audio device failed.".into());
        }
        match producer.write_samples(samples) {
            Ok(written) => samples = &samples[written..],
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(2))
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
pub(super) fn produce_with_gain(
    mut decoder: PcmStreamDecoder,
    mut converter: Converter,
    mut producer: PcmProducer,
    seek: PlaybackSeek,
    signals: &Signals,
    gain: &Gain,
) -> Result<(), String> {
    let current = || {
        if signals.cancel.load(Ordering::Acquire) || signals.failed.load(Ordering::Acquire) {
            Err(crate::decode::DecodeError("Audio decoding retired.".into()))
        } else {
            Ok(())
        }
    };
    let may_drain_empty = seek.target_frames != 0;
    let mut discard_frames = seek.discard_frames;
    let mut frames = 0_u64;
    while !signals.cancel.load(Ordering::Acquire) {
        let next = decoder
            .next_chunk_f64_admitted(current)
            .map_err(|e| e.to_string());
        *signals
            .source
            .lock()
            .map_err(|_| "Source integrity unavailable.")? = Some(decoder.integrity());
        let Some(packet) = next? else {
            break;
        };
        let count = packet.len() / decoder.channels;
        let discarded = discard_frames.min(count as u64) as usize;
        discard_frames -= discarded as u64;
        let input = &packet[discarded * decoder.channels..];
        frames += (input.len() / decoder.channels) as u64;
        if input.is_empty() {
            continue;
        }
        converter.emit(&mut producer, input, false, gain.volume(), signals)?;
    }
    if signals.cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    // Seek at/past EOF naturally drains; an empty original file remains a failure.
    if frames == 0 && !may_drain_empty {
        return Err("No audio data decoded.".into());
    }
    let source_offset = seek.target_frames - discard_frames;
    let source_end = source_offset
        .checked_add(frames)
        .ok_or("Audio source frame count overflow.")?;
    if discard_frames > 0 {
        signals
            .source_offset_frames
            .store(source_offset, Ordering::Release);
    }
    // Publish the exact source end before allowing the rounded converter tail to drain.
    signals
        .source_end_frames
        .store(source_end, Ordering::Release);
    converter.emit(&mut producer, &[], true, gain.volume(), signals)?;
    producer.close_input();
    Ok(())
}

#[cfg(test)]
pub(super) fn produce(
    decoder: PcmStreamDecoder,
    converter: Converter,
    producer: PcmProducer,
    offset: f64,
    signals: &Signals,
) -> Result<(), String> {
    let target_frames = (offset * f64::from(decoder.sample_rate)) as u64;
    produce_with_gain(
        decoder,
        converter,
        producer,
        PlaybackSeek {
            target_frames,
            discard_frames: target_frames,
        },
        signals,
        &Gain::default(),
    )
}
#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
