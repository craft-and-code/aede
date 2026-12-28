//! AC-3 and E-AC-3 (ETSI TS 102 366) over openjoc's scalar frame decoder.
//!
//! openjoc checks the checksums of AC-3 frames but not of E-AC-3 ones, so this
//! adapter does: a damaged frame must stop playback, not sound plausible.
use openjoc_eac3::{
    AudioPcmSynthesizer, BitstreamInformation, StreamType, decode_audio_frame_pcm,
    index_syncframes, parse_bsi,
};
use symphonia::core::{
    audio::{AsAudioBufferRef, AudioBuffer, AudioBufferRef, Channels, Signal, SignalSpec},
    codecs::{
        CODEC_TYPE_EAC3, CodecDescriptor, CodecParameters, Decoder, DecoderOptions, FinalizeResult,
    },
    errors::{Error, Result},
    formats::Packet,
};

#[path = "decode_ac3_timeline.rs"]
mod timeline;
pub(super) use timeline::{Trim, admit, describe};

const INVALID: Error = Error::DecodeError("damaged AC-3 or E-AC-3 frame");
/// Six blocks of 256 samples; a packet may group a few such frames.
const FRAME: usize = 1_536;
const MAX_FRAMES: usize = 8 * FRAME;
/// More than one frame can use: six blocks of six 253-bin channels.
const DITHER: usize = 16_384;
/// Retained from the first frame to identify its syntax.
const HEADER: usize = 8;

/// Whether parameters admitted by this decoder describe E-AC-3 rather than AC-3.
pub fn is_enhanced_ac3(parameters: &CodecParameters) -> bool {
    parameters.codec == CODEC_TYPE_EAC3
        && parameters
            .extra_data
            .as_deref()
            .and_then(|header| header.get(5))
            .is_some_and(|byte| byte >> 3 > 10)
}

/// Speaker roles of a coded frame and, per output channel, its coded position.
/// The LFE channel, when present, is coded after every other channel.
fn layout(mode: u8, lfe: bool) -> Option<(Channels, Vec<usize>)> {
    let (mask, mut order): (u32, Vec<usize>) = match mode {
        1 => (0x4, vec![0]),
        2 => (0x3, vec![0, 1]),
        3 => (0x7, vec![0, 2, 1]),
        4 => (0x103, vec![0, 1, 2]),
        5 => (0x107, vec![0, 2, 1, 3]),
        6 => (0x603, vec![0, 1, 2, 3]),
        7 => (0x607, vec![0, 2, 1, 3, 4]),
        // Mode zero carries two unrelated programmes, not a stereo pair.
        _ => return None,
    };
    let mut channels = Channels::from_bits(mask)?;
    if lfe {
        let fronts = (mask & 0x7).count_ones() as usize;
        order.insert(fronts, order.len());
        channels |= Channels::LFE1;
    }
    Some((channels, order))
}

fn inspect(frame: &[u8]) -> Result<(BitstreamInformation, Channels, Vec<usize>)> {
    let info = parse_bsi(frame).map_err(|_| INVALID)?;
    if info.header.stream_type == StreamType::Dependent || info.header.substream_id != 0 {
        return Err(Error::Unsupported(
            "E-AC-3 with additional substreams is not supported",
        ));
    }
    let (channels, order) = layout(info.audio_coding_mode, info.lfe_on).ok_or(
        Error::Unsupported("AC-3 with two independent mono programmes is not supported"),
    )?;
    Ok((info, channels, order))
}

/// CRC-16 with polynomial `x^16 + x^15 + x^2 + 1`; zero over an intact frame.
fn crc(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| {
            (crc << 1) ^ if crc & 0x8000 == 0 { 0 } else { 0x8005 }
        })
    })
}

/// Fill the coefficients a stream leaves out with noise, as clause 6.3.4 asks.
/// The seed depends on the frame alone, so reaching it by seeking changes nothing.
fn noise(frame: &[u8], values: &mut [f64]) {
    let mut state = frame.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    }) | 1;
    for value in values {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let unit = (state >> 11) as f64 / (1_u64 << 53) as f64;
        *value = (unit * 2.0 - 1.0) * std::f64::consts::FRAC_1_SQRT_2;
    }
}

pub(super) struct Ac3Decoder {
    params: CodecParameters,
    channels: Channels,
    rate: u32,
    synthesizer: AudioPcmSynthesizer,
    dither: Vec<f64>,
    output: AudioBuffer<f32>,
}

impl Ac3Decoder {
    fn decode_packet(&mut self, data: &[u8]) -> Result<()> {
        for entry in index_syncframes(data).map_err(|_| INVALID)? {
            let frame = data
                .get(entry.offset..entry.offset + entry.header.frame_size)
                .ok_or(INVALID)?;
            // The sync word itself is outside the checksum.
            if crc(frame.get(2..).ok_or(INVALID)?) != 0 {
                return Err(INVALID);
            }
            let (info, channels, order) = inspect(frame)?;
            if channels != self.channels || info.header.sample_rate != self.rate {
                return Err(Error::DecodeError("AC-3 format changes within the stream"));
            }
            noise(frame, &mut self.dither);
            let pcm = decode_audio_frame_pcm(frame, &self.dither, &mut self.synthesizer)
                .map_err(|_| INVALID)?;
            let mut coded = pcm.channels;
            coded.extend(pcm.lfe);
            let start = self.output.frames();
            let frames = usize::from(info.header.samples);
            if start + frames > MAX_FRAMES {
                return Err(Error::DecodeError("AC-3 packet exceeds its PCM budget"));
            }
            self.output.render_reserved(Some(frames));
            for (channel, &position) in order.iter().enumerate() {
                let samples = coded
                    .get(position)
                    .filter(|samples| samples.len() == frames)
                    .ok_or(INVALID)?;
                let output = &mut self.output.chan_mut(channel)[start..];
                for (output, sample) in output.iter_mut().zip(samples) {
                    *output = *sample as f32;
                }
            }
        }
        Ok(())
    }
}

impl Decoder for Ac3Decoder {
    fn try_new(params: &CodecParameters, _: &DecoderOptions) -> Result<Self> {
        let (Some(channels), Some(rate)) = (params.channels, params.sample_rate) else {
            return Err(Error::Unsupported("AC-3 requires an inspected first frame"));
        };
        Ok(Self {
            params: params.clone(),
            channels,
            rate,
            synthesizer: AudioPcmSynthesizer::new(),
            dither: vec![0.0; DITHER],
            output: AudioBuffer::new(MAX_FRAMES as u64, SignalSpec::new(rate, channels)),
        })
    }
    fn supported_codecs() -> &'static [CodecDescriptor] {
        &[]
    }
    fn codec_params(&self) -> &CodecParameters {
        &self.params
    }
    fn reset(&mut self) {
        self.synthesizer.reset();
        self.output.clear();
    }
    fn decode(&mut self, packet: &Packet) -> Result<AudioBufferRef<'_>> {
        self.output.clear();
        if let Err(error) = self.decode_packet(&packet.data) {
            self.output.clear();
            return Err(error);
        }
        self.output
            .trim(packet.trim_start() as usize, packet.trim_end() as usize);
        Ok(self.output.as_audio_buffer_ref())
    }
    fn finalize(&mut self) -> FinalizeResult {
        FinalizeResult::default()
    }
    fn last_decoded(&self) -> AudioBufferRef<'_> {
        self.output.as_audio_buffer_ref()
    }
}

#[cfg(test)]
#[path = "decode_ac3_tests.rs"]
mod tests;
