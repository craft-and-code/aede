//! Guard native codec state and exact ALAC/PCM coverage without copying samples.
use std::panic::{AssertUnwindSafe, catch_unwind};
use symphonia::core::{
    audio::{AsAudioBufferRef, AudioBuffer, AudioBufferRef, Channels, Signal, SignalSpec},
    codecs::{CodecDescriptor, CodecParameters, Decoder, DecoderOptions, FinalizeResult},
    errors::{Error, Result},
    formats::Packet,
};

pub(super) struct GuardedDecoder {
    inner: Box<dyn Decoder>,
    failed: bool,
    empty: AudioBuffer<f32>,
    alac_timeline: Option<super::alac::PacketTimeline>,
    pcm_count: Option<PcmFrameCount>,
}

struct PcmFrameCount {
    expected: u64,
    decoded: u64,
}
impl PcmFrameCount {
    fn from_parameters(params: &CodecParameters) -> Option<Self> {
        use symphonia::core::{codecs::*, units::TimeBase};
        if !matches!(
            params.codec,
            CODEC_TYPE_PCM_S32LE
                | CODEC_TYPE_PCM_S32BE
                | CODEC_TYPE_PCM_S24LE
                | CODEC_TYPE_PCM_S24BE
                | CODEC_TYPE_PCM_S16LE
                | CODEC_TYPE_PCM_S16BE
                | CODEC_TYPE_PCM_S8
                | CODEC_TYPE_PCM_U32LE
                | CODEC_TYPE_PCM_U32BE
                | CODEC_TYPE_PCM_U24LE
                | CODEC_TYPE_PCM_U24BE
                | CODEC_TYPE_PCM_U16LE
                | CODEC_TYPE_PCM_U16BE
                | CODEC_TYPE_PCM_U8
                | CODEC_TYPE_PCM_F32LE
                | CODEC_TYPE_PCM_F32BE
                | CODEC_TYPE_PCM_F64LE
                | CODEC_TYPE_PCM_F64BE
                | CODEC_TYPE_PCM_ALAW
                | CODEC_TYPE_PCM_MULAW
        ) {
            return None;
        }
        let rate = params.sample_rate.filter(|n| *n != 0)?;
        // RIFF/AIFF/CAF expose an exact sample clock. Matroska's rounded
        // duration ticks must never be interpreted as a PCM frame count.
        if params.time_base != Some(TimeBase::new(1, rate)) {
            return None;
        }
        Some(Self {
            expected: params.n_frames?,
            decoded: 0,
        })
    }
}

pub(super) fn exact_pcm_frames(params: &CodecParameters) -> Option<u64> {
    PcmFrameCount::from_parameters(params).map(|count| count.expected)
}
impl GuardedDecoder {
    pub(super) fn new(inner: Box<dyn Decoder>) -> Result<Self> {
        let params = inner.codec_params();
        let alac_timeline = super::alac::PacketTimeline::from_parameters(params)?;
        let pcm_count = PcmFrameCount::from_parameters(params);
        let rate = params.sample_rate.filter(|n| *n > 0).unwrap_or(48000);
        let channels = params
            .channels
            .filter(|c| c.count() > 0)
            .unwrap_or(Channels::FRONT_LEFT);
        let mut empty = AudioBuffer::new(1, SignalSpec::new(rate, channels));
        empty.clear();
        Ok(Self {
            inner,
            failed: false,
            empty,
            alac_timeline,
            pcm_count,
        })
    }
}

impl Decoder for GuardedDecoder {
    fn try_new(_: &CodecParameters, _: &DecoderOptions) -> Result<Self> {
        Err(Error::Unsupported("use the shared codec factory"))
    }
    fn supported_codecs() -> &'static [CodecDescriptor] {
        &[]
    }
    fn codec_params(&self) -> &CodecParameters {
        self.inner.codec_params()
    }
    fn reset(&mut self) {
        if self.failed {
            return;
        }
        if catch_unwind(AssertUnwindSafe(|| self.inner.reset())).is_err() {
            self.failed = true;
        } else {
            if let Some(timeline) = &mut self.alac_timeline {
                timeline.reset();
            }
            if let Some(count) = &mut self.pcm_count {
                count.decoded = 0;
            }
        }
    }
    fn decode(&mut self, packet: &Packet) -> Result<AudioBufferRef<'_>> {
        if self.failed {
            return Err(Error::ResetRequired);
        }
        if let Some(timeline) = &mut self.alac_timeline
            && let Err(error) = timeline.admit(packet)
        {
            self.failed = true;
            return Err(error);
        }
        let failed = &mut self.failed;
        let timeline = &self.alac_timeline;
        let pcm_count = &mut self.pcm_count;
        let inner = self.inner.as_mut();
        match catch_unwind(AssertUnwindSafe(move || {
            let active = inner;
            active.decode(packet)
        })) {
            Ok(Ok(decoded)) => {
                if let Some(timeline) = timeline
                    && let Err(error) = timeline.check_pcm_duration(packet, decoded.frames() as u64)
                {
                    *failed = true;
                    return Err(error);
                }
                if let Some(count) = pcm_count {
                    match count.decoded.checked_add(decoded.frames() as u64) {
                        Some(n) if n <= count.expected => count.decoded = n,
                        _ => {
                            *failed = true;
                            return Err(Error::DecodeError("PCM exceeds its declared frame count"));
                        }
                    }
                }
                Ok(decoded)
            }
            Ok(Err(error)) => {
                *failed = true;
                Err(error)
            }
            Err(_) => {
                *failed = true;
                Err(Error::ResetRequired)
            }
        }
    }
    fn finalize(&mut self) -> FinalizeResult {
        if self.failed
            || self.alac_timeline.as_ref().is_some_and(|t| !t.complete())
            || self
                .pcm_count
                .as_ref()
                .is_some_and(|n| n.decoded != n.expected)
        {
            self.failed = true;
            return FinalizeResult {
                verify_ok: Some(false),
            };
        }
        match catch_unwind(AssertUnwindSafe(|| self.inner.finalize())) {
            Ok(mut result) => {
                if (self.alac_timeline.is_some() || self.pcm_count.is_some())
                    && result.verify_ok.is_none()
                {
                    result.verify_ok = Some(true);
                }
                result
            }
            Err(_) => {
                self.failed = true;
                FinalizeResult {
                    verify_ok: Some(false),
                }
            }
        }
    }
    fn last_decoded(&self) -> AudioBufferRef<'_> {
        if self.failed {
            self.empty.as_audio_buffer_ref()
        } else {
            self.inner.last_decoded()
        }
    }
}
