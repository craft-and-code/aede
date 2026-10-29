//! Scalar Rust AAC reconstruction; container trimming stays in the shared adapter.
use rusty_aac::{AacDecoder, AudioSpecificConfig};
use symphonia::core::{
    audio::{AsAudioBufferRef, AudioBuffer, AudioBufferRef, Signal, SignalSpec},
    codecs::{
        CODEC_TYPE_AAC, CodecDescriptor, CodecParameters, Decoder, DecoderOptions, FinalizeResult,
    },
    errors::{Error, Result},
    formats::Packet,
};

pub(super) struct NativeDecoder {
    params: CodecParameters,
    decoder: AacDecoder,
    output: AudioBuffer<f32>,
    failed: bool,
    front_wide: bool,
}
fn construct(params: &CodecParameters) -> Result<AacDecoder> {
    if let Some(bytes) = params.extra_data.as_deref() {
        AacDecoder::with_config_bytes(bytes)
            .map_err(|_| Error::Unsupported("unsupported native AAC configuration"))
    } else {
        let count = params
            .channels
            .ok_or(Error::DecodeError("missing AAC channels"))?
            .count();
        let configuration = match count {
            1..=6 => count as u16,
            8 => 7,
            _ => return Err(Error::Unsupported("AAC channel configuration is unknown")),
        };
        Ok(AacDecoder::with_config(AudioSpecificConfig {
            object_type: 2,
            sample_rate: params
                .sample_rate
                .ok_or(Error::DecodeError("missing AAC rate"))?,
            channels: configuration,
        }))
    }
}
impl Decoder for NativeDecoder {
    fn try_new(input: &CodecParameters, _: &DecoderOptions) -> Result<Self> {
        if input.codec != CODEC_TYPE_AAC {
            return Err(Error::Unsupported("native AAC requires AAC"));
        }
        let params = super::aac_config::parameters(input)?;
        let channels = params
            .channels
            .ok_or(Error::DecodeError("missing AAC channels"))?;
        let rate = params
            .sample_rate
            .ok_or(Error::DecodeError("missing AAC rate"))?;
        let decoder = construct(&params)?;
        let front_wide = if let Some(data) = params.extra_data.as_deref() {
            rusty_aac::config::parse(data)
                .map_err(|_| Error::DecodeError("invalid AAC channel configuration"))?
                .channel_config
                == 7
        } else {
            channels.bits() == 0xff // Preserve a headerless caller's explicitly selected roles.
        };
        Ok(Self {
            params,
            decoder,
            output: AudioBuffer::new(1, SignalSpec::new(rate, channels)),
            failed: false,
            front_wide,
        })
    }
    fn supported_codecs() -> &'static [CodecDescriptor] {
        &[]
    }
    fn codec_params(&self) -> &CodecParameters {
        &self.params
    }
    fn reset(&mut self) {
        if !self.failed {
            match construct(&self.params) {
                Ok(value) => self.decoder = value,
                Err(_) => self.failed = true,
            }
            self.output.clear();
        }
    }
    fn decode(&mut self, packet: &Packet) -> Result<AudioBufferRef<'_>> {
        if self.failed {
            return Err(Error::ResetRequired);
        }
        self.output.clear();
        if packet.data.is_empty() || packet.data.len() > 65536 {
            self.failed = true;
            return Err(Error::DecodeError("AAC packet exceeds its budget"));
        }
        let decoded = match self.decoder.decode(&packet.data, None) {
            Ok(value) => value,
            Err(_) => {
                self.failed = true;
                return Err(Error::DecodeError("native AAC packet failed"));
            }
        };
        let spec = *self.output.spec();
        let channels = spec.channels.count();
        if decoded.sample_rate != spec.rate
            || usize::from(decoded.channels) != channels
            || !decoded.samples.len().is_multiple_of(channels)
            || decoded.samples.len() > 1_048_576
            || decoded.samples.iter().any(|value| !value.is_finite())
        {
            self.failed = true;
            return Err(Error::DecodeError("AAC decoded properties changed"));
        }
        let frames = decoded.samples.len() / channels;
        if frames > self.output.capacity() {
            self.output = AudioBuffer::new(frames as u64, spec);
        }
        self.output.render_reserved(Some(frames));
        for (index, frame) in decoded.samples.chunks_exact(channels).enumerate() {
            for channel in 0..channels {
                // rusty_aac follows FFmpeg's non-strict 7.1 compatibility order.
                // Indexed configuration 7 instead names the front-wide pair.
                let source = if self.front_wide {
                    [6, 7, 2, 3, 4, 5, 0, 1][channel]
                } else {
                    channel
                };
                self.output.chan_mut(channel)[index] = frame[source];
            }
        }
        Ok(self.output.as_audio_buffer_ref())
    }
    fn finalize(&mut self) -> FinalizeResult {
        FinalizeResult {
            verify_ok: self.failed.then_some(false),
        }
    }
    fn last_decoded(&self) -> AudioBufferRef<'_> {
        self.output.as_audio_buffer_ref()
    }
}
