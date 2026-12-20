//! Reference FLAC packets, retaining original integer PCM and complete-stream MD5.
use symphonia::core::{
    audio::{AsAudioBufferRef, AudioBuffer, AudioBufferRef, Channels, Signal, SignalSpec},
    checksum::Md5,
    codecs::{
        CODEC_TYPE_FLAC, CodecDescriptor, CodecParameters, Decoder, DecoderOptions, FinalizeResult,
    },
    errors::{Error, Result},
    formats::Packet,
    io::Monitor,
    units::TimeBase,
};

unsafe extern "C" {
    fn aede_flac_frame(
        info: *const u8,
        packet: *const u8,
        bytes: usize,
        rate: u32,
        channels: u32,
        bits: u32,
        output: *mut i32,
        capacity: usize,
    ) -> i32;
}

pub(crate) struct ReferenceDecoder {
    params: CodecParameters,
    streaminfo: [u8; 34],
    output: AudioBuffer<i32>,
    raw: Vec<i32>,
    hash: Option<Md5>,
    expected: Option<[u8; 16]>,
    failed: bool,
}

impl ReferenceDecoder {
    #[cfg(feature = "dsp")]
    pub(crate) fn enable_md5(&mut self) {
        self.hash.get_or_insert_with(Md5::default);
    }

    pub(crate) fn decoded_md5(&self) -> Option<[u8; 16]> {
        self.hash.as_ref().map(Md5::md5)
    }
}

pub(super) fn parameters(input: &CodecParameters) -> Result<CodecParameters> {
    if input.codec != CODEC_TYPE_FLAC {
        return Ok(input.clone());
    }
    let streaminfo = input
        .extra_data
        .as_deref()
        .filter(|b| b.len() == 34)
        .ok_or(Error::DecodeError("invalid FLAC STREAMINFO"))?;
    let packed = u64::from_be_bytes(
        streaminfo[10..18]
            .try_into()
            .map_err(|_| Error::DecodeError("invalid FLAC properties"))?,
    );
    let rate = (packed >> 44) as u32;
    let count = ((packed >> 41) & 7) as usize + 1;
    let bits = ((packed >> 36) & 31) as u32 + 1;
    let maximum = u16::from_be_bytes([streaminfo[2], streaminfo[3]]);
    let channels =
        Channels::from_bits_truncate([1, 3, 7, 0x33, 0x37, 0x3f, 0x70f, 0x63f][count - 1]);
    if rate == 0 || bits < 4 || maximum == 0 {
        return Err(Error::DecodeError("invalid FLAC source properties"));
    }
    let mut params = input.clone();
    params
        .with_sample_rate(rate)
        .with_channels(channels)
        .with_bits_per_sample(bits)
        .with_max_frames_per_packet(maximum as u64)
        .with_time_base(TimeBase::new(1, rate));
    let frames = packed & ((1u64 << 36) - 1);
    params.n_frames = (frames != 0).then_some(frames);
    Ok(params)
}

impl Decoder for ReferenceDecoder {
    fn try_new(input: &CodecParameters, options: &DecoderOptions) -> Result<Self> {
        if input.codec != CODEC_TYPE_FLAC {
            return Err(Error::Unsupported("reference decoder requires FLAC"));
        }
        let streaminfo: [u8; 34] = input
            .extra_data
            .as_deref()
            .ok_or(Error::DecodeError("missing FLAC STREAMINFO"))?
            .try_into()
            .map_err(|_| Error::DecodeError("invalid FLAC STREAMINFO length"))?;
        let packed = u64::from_be_bytes(
            streaminfo[10..18]
                .try_into()
                .map_err(|_| Error::DecodeError("invalid FLAC properties"))?,
        );
        let rate = (packed >> 44) as u32;
        let count = ((packed >> 41) & 7) as u32 + 1;
        let bits = ((packed >> 36) & 31) as u32 + 1;
        let maximum = u16::from_be_bytes([streaminfo[2], streaminfo[3]]) as usize;
        let mut params = parameters(input)?;
        // The shared probe qualifies explicit RFC channel masks after normalizing
        // container hints. Packet decoding retains that admitted speaker order.
        if let Some(channels) = input.channels.filter(|m| m.count() == count as usize) {
            params.channels = Some(channels);
        }
        let channels = params
            .channels
            .ok_or(Error::DecodeError("invalid FLAC channel layout"))?;
        if rate == 0 || bits < 4 || maximum == 0 || maximum * count as usize > 1_048_576 {
            return Err(Error::DecodeError("invalid FLAC source properties"));
        }
        let digest: [u8; 16] = streaminfo[18..34]
            .try_into()
            .map_err(|_| Error::DecodeError("invalid FLAC MD5"))?;
        let expected = (options.verify && digest != [0; 16]).then_some(digest);
        Ok(Self {
            params,
            streaminfo,
            output: AudioBuffer::new(maximum as u64, SignalSpec::new(rate, channels)),
            raw: vec![0; maximum * count as usize],
            hash: expected.map(|_| Md5::default()),
            expected,
            failed: false,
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
            self.output.clear();
            if let Some(hash) = &mut self.hash {
                *hash = Md5::default();
            }
        }
    }
    fn decode(&mut self, packet: &Packet) -> Result<AudioBufferRef<'_>> {
        if self.failed {
            return Err(Error::ResetRequired);
        }
        self.output.clear();
        let spec = *self.output.spec();
        let bits = self
            .params
            .bits_per_sample
            .ok_or(Error::DecodeError("missing FLAC precision"))?;
        // SAFETY: the synchronous bridge retains no pointer; STREAMINFO is exactly
        // 34 bytes and raw owns the advertised capacity. C bounds its write callback.
        let frames = unsafe {
            aede_flac_frame(
                self.streaminfo.as_ptr(),
                packet.data.as_ptr(),
                packet.data.len(),
                spec.rate,
                spec.channels.count() as u32,
                bits,
                self.raw.as_mut_ptr(),
                self.raw.len(),
            )
        };
        let frames = match usize::try_from(frames) {
            Ok(n) if n > 0 && n <= self.output.capacity() => n,
            _ => {
                self.failed = true;
                return Err(Error::DecodeError("reference FLAC frame or CRC failed"));
            }
        };
        self.output.render_reserved(Some(frames));
        let channels = spec.channels.count();
        let width = bits.div_ceil(8) as usize;
        for (i, frame) in self.raw[..frames * channels]
            .chunks_exact(channels)
            .enumerate()
        {
            for (channel, sample) in frame.iter().enumerate() {
                if let Some(hash) = &mut self.hash {
                    hash.process_buf_bytes(&sample.to_le_bytes()[..width]);
                }
                self.output.chan_mut(channel)[i] = sample.wrapping_shl(32 - bits);
            }
        }
        Ok(self.output.as_audio_buffer_ref())
    }
    fn finalize(&mut self) -> FinalizeResult {
        FinalizeResult {
            verify_ok: if self.failed {
                Some(false)
            } else {
                self.expected
                    .zip(self.decoded_md5())
                    .map(|(expected, actual)| actual == expected)
            },
        }
    }
    fn last_decoded(&self) -> AudioBufferRef<'_> {
        self.output.as_audio_buffer_ref()
    }
}

#[cfg(test)]
#[path = "decode_flac_native_tests.rs"]
mod tests;
