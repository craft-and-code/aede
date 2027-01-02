//! Progressive local Symphonia decoding, extracted from FlacCompagnon's preview path.
use std::{
    fmt,
    fs::{self, File},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions},
    errors::Error as SymError,
    formats::{FormatOptions, FormatReader},
    probe::Hint,
};

#[cfg(test)]
use symphonia::core::{io::MediaSourceStream, meta::MetadataOptions};

#[path = "decode_source.rs"]
mod source;
#[path = "decode_vorbis.rs"]
mod vorbis;
pub use source::{FlacAudioSource, FlacProbe};
pub use vorbis::frames as vorbis_chain_frames;
#[path = "decode_alac.rs"]
mod alac;
pub use alac::{AlacConfiguration, declared_pcm_frames, read_alac_configuration};
#[path = "decode_aac_config.rs"]
mod aac_config;
#[cfg(feature = "experimental-ac3")]
#[path = "decode_ac3.rs"]
mod ac3;
#[cfg(feature = "experimental-ac3")]
#[path = "decode_ac3_matroska.rs"]
mod ac3_matroska;
#[cfg(feature = "experimental-ac3")]
#[path = "decode_ac3_mp4.rs"]
mod ac3_mp4;
#[cfg(feature = "experimental-ac3")]
#[path = "decode_film_chapters.rs"]
mod film_chapters;
#[cfg(feature = "experimental-ac3")]
pub use film_chapters::{Chapter, Chapters, film_chapters};

/// Whether retained AC-3 codec parameters identify the enhanced format.
pub fn is_enhanced_ac3(parameters: &symphonia::core::codecs::CodecParameters) -> bool {
    parameters.codec == symphonia::core::codecs::CODEC_TYPE_EAC3
        && parameters
            .extra_data
            .as_deref()
            .and_then(|header| header.get(5))
            .is_some_and(|byte| byte >> 3 > 10)
}
#[path = "decode_adts.rs"]
mod adts;
pub use aac_config::{
    AacConfiguration, AacLcConfiguration, read_aac_configuration, read_aac_lc_configuration,
};
pub use adts::{AdtsProperties, probe_adts_properties, read_adts_properties};
#[path = "decode_aac_mp4.rs"]
mod aac_mp4;
#[path = "decode_aac_native.rs"]
mod aac_native;
#[path = "decode_aac_packets.rs"]
mod aac_packets;
#[path = "decode_aac_trim.rs"]
mod aac_trim;
#[path = "decode_aiff_layout.rs"]
mod aiff_layout;
#[path = "decode_flac_layout.rs"]
mod flac_layout;
#[path = "decode_flac_native.rs"]
pub(crate) mod flac_native;
#[cfg(feature = "dsp")]
#[path = "decode_flac_seek.rs"]
pub(crate) mod flac_seek;
#[path = "decode_guard.rs"]
mod guard;
#[path = "decode_matroska.rs"]
mod matroska;
#[path = "decode_matroska_packets.rs"]
mod matroska_packets;
#[path = "decode_opus.rs"]
mod opus;
#[path = "decode_probe.rs"]
mod probe_file_impl;
#[path = "decode_riff.rs"]
mod riff;
pub use probe_file_impl::{ProbedFile, probe_file};

/// Explicit per-opening decoder policy; analysis defaults remain strict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeOptions {
    /// Infer Apple's standard ALAC roles only when a multichannel cookie omits them.
    pub assume_alac_layout: bool,
}

/// Resolve codec-defined FLAC, ALAC, AAC, Vorbis and PCM properties.
/// Container hints may omit or misstate channels and clocks. FLAC uses its
/// STREAMINFO sample count/timebase; other codecs retain container timing.
/// Source bytes and codec configuration remain unchanged.
/// AAC container timing still requires [`probe_file`]; this inspector alone
/// does not remove encoder delay or validate an MP4 edit.
pub fn codec_parameters(
    parameters: &symphonia::core::codecs::CodecParameters,
) -> Result<symphonia::core::codecs::CodecParameters, SymError> {
    codec_parameters_with_options(parameters, DecodeOptions::default())
}

/// Admit source parameters under an explicit caller-selected layout policy.
pub fn codec_parameters_with_options(
    parameters: &symphonia::core::codecs::CodecParameters,
    options: DecodeOptions,
) -> Result<symphonia::core::codecs::CodecParameters, SymError> {
    let parameters = flac_native::parameters(parameters)?;
    let parameters = if options.assume_alac_layout {
        alac::parameters_with_policy(&parameters, true)?
    } else {
        alac::parameters(&parameters)?
    };
    let mut parameters = aac_config::parameters(&parameters)?;
    {
        use symphonia::core::{codecs::*, sample::SampleFormat as F};
        // Container bit depth alone cannot distinguish unsigned PCM or floats.
        parameters.sample_format = match parameters.codec {
            CODEC_TYPE_PCM_U8 => Some(F::U8),
            CODEC_TYPE_PCM_U16LE | CODEC_TYPE_PCM_U16BE => Some(F::U16),
            CODEC_TYPE_PCM_U24LE | CODEC_TYPE_PCM_U24BE => Some(F::U24),
            CODEC_TYPE_PCM_U32LE | CODEC_TYPE_PCM_U32BE => Some(F::U32),
            CODEC_TYPE_PCM_S8 => Some(F::S8),
            CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S16BE => Some(F::S16),
            CODEC_TYPE_PCM_S24LE | CODEC_TYPE_PCM_S24BE => Some(F::S24),
            CODEC_TYPE_PCM_S32LE | CODEC_TYPE_PCM_S32BE => Some(F::S32),
            CODEC_TYPE_PCM_F32LE | CODEC_TYPE_PCM_F32BE => Some(F::F32),
            CODEC_TYPE_PCM_F64LE | CODEC_TYPE_PCM_F64BE => Some(F::F64),
            _ => parameters.sample_format,
        };
    }
    if parameters.codec == symphonia::core::codecs::CODEC_TYPE_VORBIS {
        // Xiph's mapping-zero roles come from the identification header. A
        // Matroska channel count alone can otherwise mislabel centre as LFE.
        let header = parameters
            .extra_data
            .as_deref()
            .filter(|h| h.len() >= 30 && &h[..7] == b"\x01vorbis" && h[7..11] == [0; 4])
            .ok_or(SymError::DecodeError(
                "invalid Vorbis identification header",
            ))?;
        let mask = usize::from(header[11])
            .checked_sub(1)
            .and_then(|i| [4, 3, 7, 0x33, 0x37, 0x3f, 0x70f, 0x63f].get(i).copied())
            .ok_or(SymError::Unsupported(
                "Vorbis requires known mapping-zero speakers",
            ))?;
        let rate = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
        if rate == 0 {
            return Err(SymError::DecodeError("invalid Vorbis clock"));
        }
        parameters.channels = symphonia::core::audio::Channels::from_bits(mask);
        parameters.sample_rate = Some(rate);
    }
    if parameters.channels.is_none() {
        parameters.channels = parameters
            .channel_layout
            .map(|layout| layout.into_channels());
    }
    Ok(parameters)
}

/// Construct a shared native codec, including Opus families zero and one (1–8 channels).
/// Containers retain packet ownership; this applies no application DSP or volume.
/// Opus callers use gapless demuxing and require `finalize().verify_ok == Some(true)`.
/// Callers reject `finalize().verify_ok == Some(false)` at EOF. ALAC covers known
/// media ticks independently of PCM-clock rounding; PCM checks known exact sample
/// counts. These are completion checks, not source checksums.
/// AAC callers obtain container packets from [`probe_file`] in gapless mode;
/// the codec applies those packets' trim fields while retaining decoder pre-roll.
/// Random seeks require reopening and progressively decoding source pre-roll.
/// Unexpected native-codec unwinding retires the returned codec permanently;
/// packet calls then return `ResetRequired`, with no stale decoded output.
pub fn make_decoder(
    parameters: &symphonia::core::codecs::CodecParameters,
    options: &DecoderOptions,
) -> Result<Box<dyn Decoder>, SymError> {
    let inner: Box<dyn Decoder> = catch_unwind(AssertUnwindSafe(
        || -> Result<Box<dyn Decoder>, SymError> {
            #[cfg(feature = "experimental-ac3")]
            if parameters.codec == symphonia::core::codecs::CODEC_TYPE_EAC3 {
                return Ok(Box::new(ac3::Ac3Decoder::try_new(parameters, options)?));
            }
            if parameters.codec == symphonia::core::codecs::CODEC_TYPE_OPUS {
                Ok(Box::new(opus::OpusDecoder::try_new(parameters, options)?) as Box<dyn Decoder>)
            } else if parameters.codec == symphonia::core::codecs::CODEC_TYPE_FLAC {
                Ok(
                    Box::new(flac_native::ReferenceDecoder::try_new(parameters, options)?)
                        as Box<dyn Decoder>,
                )
            } else if parameters.codec == symphonia::core::codecs::CODEC_TYPE_VORBIS {
                Ok(Box::new(symphonia_codec_vorbis::VorbisDecoder::try_new(
                    &codec_parameters(parameters)?,
                    options,
                )?) as Box<dyn Decoder>)
            } else if parameters.codec == symphonia::core::codecs::CODEC_TYPE_AAC {
                let inner = Box::new(aac_native::NativeDecoder::try_new(parameters, options)?);
                Ok(Box::new(aac_trim::TrimDecoder::new(inner)) as Box<dyn Decoder>)
            } else {
                symphonia::default::get_codecs().make(&codec_parameters(parameters)?, options)
            }
        },
    ))
    .map_err(|_| SymError::DecodeError("audio codec construction panicked"))??;
    Ok(Box::new(guard::GuardedDecoder::new(inner)?))
}

/// A local decode failure, independent of any application's analysis errors.
#[derive(Debug)]
pub struct DecodeError(pub String);
impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for DecodeError {}

/// Packet-at-a-time PCM reader. DSD uses the wideband measurement profile;
/// device callers should use [`Self::open_for_playback`] for ultrasonic filtering.
pub struct PcmStreamDecoder {
    progress: integrity::Progress,
    source: StreamSource,
    /// Derived PCM frames per second (not the original DSD bit clock).
    pub sample_rate: u32,
    /// Interleaved channels per frame.
    pub channels: usize,
    /// Speaker positions when established by the source.
    pub channel_mask: Option<u32>,
}
enum StreamSource {
    Pcm(SymphoniaDecoder),
    Vorbis(Box<vorbis::Chain>),
    Dsd(Box<crate::dsd::Decoder>),
    Native(Box<crate::native::Decoder>),
}
impl PcmStreamDecoder {
    /// Open a regular source, preserving the wideband DSD measurement profile.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        Self::open_profile(
            path,
            crate::dsd::Profile::Measurement,
            None,
            DecodeOptions::default(),
            crate::dsd::ListeningRate::default(),
        )
    }
    /// Open with the DSD listening low-pass. PCM sources remain unchanged.
    pub fn open_for_playback(path: &Path) -> Result<Self, DecodeError> {
        Self::open_for_playback_with_options(path, DecodeOptions::default())
    }
    /// Open native listening PCM with an explicit decoder policy.
    pub fn open_for_playback_with_options(
        path: &Path,
        options: DecodeOptions,
    ) -> Result<Self, DecodeError> {
        Self::open_for_playback_with_rate(path, options, crate::dsd::ListeningRate::default())
    }
    /// Select the native DSD listening clock; ordinary PCM is unchanged.
    pub fn open_for_playback_with_rate(
        path: &Path,
        options: DecodeOptions,
        rate: crate::dsd::ListeningRate,
    ) -> Result<Self, DecodeError> {
        Self::open_profile(path, crate::dsd::Profile::Listening, None, options, rate)
    }
    /// Decode a deliberately selected WavPack base/correction pair. Callers
    /// retain both source identities in their caches; ordinary single-source
    /// opening never discovers an undeclared neighboring dependency.
    pub fn open_with_wavpack_correction(
        path: &Path,
        correction: &Path,
    ) -> Result<Self, DecodeError> {
        Self::open_profile(
            path,
            crate::dsd::Profile::Measurement,
            Some(correction),
            DecodeOptions::default(),
            crate::dsd::ListeningRate::default(),
        )
    }
    /// Read an explicitly selected SACD track, with zero-based area/track indexes.
    pub fn open_sacd_track(
        path: &Path,
        area: usize,
        track: usize,
        profile: crate::dsd::Profile,
    ) -> Result<Self, DecodeError> {
        if !fs::metadata(path)
            .map_err(|e| DecodeError(e.to_string()))?
            .is_file()
        {
            return Err(DecodeError("SACD source is not a regular file".into()));
        }
        let file = File::open(path).map_err(|e| DecodeError(e.to_string()))?;
        let source = crate::dsd::RawSource::from_sacd_track(file, area, track)
            .map_err(|e| DecodeError(e.to_string()))?;
        let dsd = crate::dsd::Decoder::from_source(source, profile)
            .map_err(|e| DecodeError(e.to_string()))?;
        Ok(Self {
            progress: Default::default(),
            sample_rate: dsd.sample_rate(),
            channels: dsd.info().channels,
            channel_mask: Some(dsd.info().channel_mask),
            source: StreamSource::Dsd(Box::new(dsd)),
        })
    }
    /// Decode a cached SACD track after validating its exact source boundaries.
    pub fn open_sacd_selection(
        path: &Path,
        selection: crate::dsd::sacd::Selection,
        profile: crate::dsd::Profile,
    ) -> Result<Self, DecodeError> {
        Self::open_sacd_selection_with_rate(
            path,
            selection,
            profile,
            crate::dsd::ListeningRate::default(),
        )
    }
    /// Decode a selected SACD track at an explicit listening clock.
    pub fn open_sacd_selection_with_rate(
        path: &Path,
        selection: crate::dsd::sacd::Selection,
        profile: crate::dsd::Profile,
        rate: crate::dsd::ListeningRate,
    ) -> Result<Self, DecodeError> {
        if !fs::metadata(path)
            .map_err(|e| DecodeError(e.to_string()))?
            .is_file()
        {
            return Err(DecodeError("SACD source is not a regular file".into()));
        }
        let file = File::open(path).map_err(|e| DecodeError(e.to_string()))?;
        let source = crate::dsd::RawSource::from_sacd_selection(file, selection)
            .map_err(|e| DecodeError(e.to_string()))?;
        let dsd = crate::dsd::Decoder::from_source_with_rate(source, profile, rate)
            .map_err(|e| DecodeError(e.to_string()))?;
        Ok(Self {
            progress: Default::default(),
            sample_rate: dsd.sample_rate(),
            channels: dsd.info().channels,
            channel_mask: Some(dsd.info().channel_mask),
            source: StreamSource::Dsd(Box::new(dsd)),
        })
    }
    fn open_profile(
        path: &Path,
        profile: crate::dsd::Profile,
        selected_correction: Option<&Path>,
        options: DecodeOptions,
        rate: crate::dsd::ListeningRate,
    ) -> Result<Self, DecodeError> {
        use std::io::{Read, Seek, SeekFrom};
        if !fs::metadata(path)
            .map_err(|e| DecodeError(e.to_string()))?
            .is_file()
        {
            return Err(DecodeError("audio source is not a regular file".into()));
        }
        let mut file = File::open(path).map_err(|e| DecodeError(e.to_string()))?;
        if !file
            .metadata()
            .map_err(|e| DecodeError(e.to_string()))?
            .is_file()
        {
            return Err(DecodeError("audio source is not a regular file".into()));
        }
        let mut magic = [0; 4];
        let has_magic = match file.read_exact(&mut magic) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => false,
            Err(error) => return Err(DecodeError(error.to_string())),
        };
        if selected_correction.is_some() && (!has_magic || &magic != b"wvpk") {
            return Err(DecodeError(
                "a correction file requires a WavPack base".into(),
            ));
        }
        if (has_magic && (&magic == b"DSD " || &magic == b"FRM8"))
            || crate::dsd::sacd::has_signature(&mut file).map_err(|e| DecodeError(e.to_string()))?
        {
            let dsd = crate::dsd::Decoder::from_file_with_rate(file, profile, rate)
                .map_err(|e| DecodeError(e.to_string()))?;
            let info = dsd.info();
            return Ok(Self {
                progress: Default::default(),
                sample_rate: dsd.sample_rate(),
                channels: info.channels,
                channel_mask: Some(info.channel_mask),
                source: StreamSource::Dsd(Box::new(dsd)),
            });
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|e| DecodeError(e.to_string()))?;
        let correction = selected_correction
            .map(|path| {
                if &magic != b"wvpk"
                    || !fs::metadata(path)
                        .map_err(|e| DecodeError(e.to_string()))?
                        .is_file()
                {
                    return Err(DecodeError(
                        "correction selection requires regular WavPack sources".into(),
                    ));
                }
                let file = File::open(path).map_err(|e| DecodeError(e.to_string()))?;
                if !file
                    .metadata()
                    .map_err(|e| DecodeError(e.to_string()))?
                    .is_file()
                {
                    return Err(DecodeError(
                        "WavPack correction is not a regular file".into(),
                    ));
                }
                Ok(file)
            })
            .transpose()?;
        let mut file = match crate::native::Decoder::from_file_with_correction(file, correction)? {
            crate::native::Probe::Native(native) => {
                let info = native.info();
                return Ok(Self {
                    progress: Default::default(),
                    sample_rate: info.sample_rate,
                    channels: info.channels,
                    channel_mask: info.channel_mask,
                    source: StreamSource::Native(Box::new(native)),
                });
            }
            crate::native::Probe::Other(file) => file,
        };
        if let Some(chain) = vorbis::Chain::open(&file)? {
            return Ok(Self {
                progress: Default::default(),
                sample_rate: chain.sample_rate(),
                channels: chain.channels(),
                channel_mask: Some(chain.mask()),
                source: StreamSource::Vorbis(Box::new(chain)),
            });
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|e| DecodeError(e.to_string()))?;
        let pcm = SymphoniaDecoder::from_file_with_options(
            path,
            file,
            options,
            has_magic && &magic == b"fLaC",
        )?;
        Ok(Self {
            progress: Default::default(),
            sample_rate: pcm.sample_rate,
            channels: pcm.channels,
            channel_mask: pcm.channel_mask,
            source: StreamSource::Pcm(pcm),
        })
    }
    /// Yield one finite complete PCM block.
    pub fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, DecodeError> {
        self.next_chunk_admitted(|| Ok(()))
    }
    /// Decode without narrowing integer or double-precision PCM to float32.
    pub fn next_chunk_f64(&mut self) -> Result<Option<Vec<f64>>, DecodeError> {
        self.next_chunk_f64_admitted(|| Ok(()))
    }
    /// Float32 adapter retained for analysis clients that explicitly consume float32.
    pub fn next_chunk_admitted(
        &mut self,
        current: impl FnMut() -> Result<(), DecodeError>,
    ) -> Result<Option<Vec<f32>>, DecodeError> {
        let Some(samples) = self.next_chunk_f64_admitted(current)? else {
            return Ok(None);
        };
        let narrowed: Vec<_> = samples.into_iter().map(|sample| sample as f32).collect();
        if narrowed.iter().any(|sample| !sample.is_finite()) {
            // The source packet was consumed; continuing would silently skip it.
            self.progress.failed = true;
            return Err(DecodeError(
                "PCM sample exceeds the finite float32 range".into(),
            ));
        }
        Ok(Some(narrowed))
    }
    /// Recheck caller ownership during progressive reads, including DSD filtering.
    pub fn next_chunk_f64_admitted(
        &mut self,
        mut current: impl FnMut() -> Result<(), DecodeError>,
    ) -> Result<Option<Vec<f64>>, DecodeError> {
        if self.progress.failed {
            return Err(DecodeError(
                "audio decoder cannot continue after a failure".into(),
            ));
        }
        if self.progress.completed {
            // The final packet and codec state were already validated at EOF.
            current()?;
            return Ok(None);
        }
        let interrupted = std::cell::Cell::new(false);
        let mut admitted = || {
            let result = current();
            if result.is_err() {
                interrupted.set(true);
            }
            result
        };
        let result = match &mut self.source {
            StreamSource::Vorbis(chain) => chain
                .next(&mut admitted)
                .map(|v| v.map(|s| s.into_iter().map(f64::from).collect())),
            StreamSource::Pcm(pcm) => {
                let result = pcm.next_chunk_admitted(&mut admitted);
                if pcm.strict_codec.is_some() && result.is_err() {
                    pcm.failed = true;
                }
                result
            }
            StreamSource::Dsd(dsd) => dsd
                .next_chunk_f64(|| admitted().map_err(|e| crate::dsd::DsdError(e.0)))
                .map_err(|e| DecodeError(e.to_string())),
            StreamSource::Native(native) => native.next_chunk_f64_admitted(&mut admitted),
        };
        match &result {
            Ok(Some(samples)) => {
                self.progress.frames = self
                    .progress
                    .frames
                    .saturating_add((samples.len() / self.channels) as u64)
            }
            Ok(None) => self.progress.completed = true,
            Err(_) => {
                if interrupted.get() {
                    self.progress.interrupted = true;
                } else {
                    self.progress.failed = true
                }
            }
        }
        result
    }
}

/// Packet-at-a-time PCM reader. No device, analyzer or complete-track allocation.
struct SymphoniaDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    scratch: Option<SampleBuffer<f64>>,
    capacity: u64,
    failed: bool,
    strict_codec: Option<&'static str>,
    native_flac: bool,
    seek_origin: Option<u64>,
    #[cfg(feature = "experimental-ac3")]
    direct_ac3: bool,
    expected_frames: Option<u64>,
    digest_reference: Option<[u8; 16]>,
    decoder_eof: bool,
    digest_verdict: crate::integrity::Verdict,
    decoded_frames: u64,
    /// Source frames per second.
    pub sample_rate: u32,
    /// Interleaved samples per frame.
    pub channels: usize,
    /// Speaker mask from the same probed header, when available.
    pub channel_mask: Option<u32>,
}
impl SymphoniaDecoder {
    /// Open a local regular file and probe its default audio track with gapless trimming.
    #[cfg(any(test, feature = "dsp"))]
    fn from_file(path: &Path, file: File) -> Result<Self, DecodeError> {
        Self::from_file_with_options(path, file, DecodeOptions::default(), false)
    }
    fn from_file_with_options(
        path: &Path,
        file: File,
        options: DecodeOptions,
        native_flac: bool,
    ) -> Result<Self, DecodeError> {
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|s| s.to_str()) {
            hint.with_extension(extension);
        }
        let ProbedFile {
            format,
            track_id,
            params: parameters,
            #[cfg(feature = "experimental-ac3")]
            direct_ac3,
            ..
        } = probe_file_impl::probe_file_with_options(
            file,
            &hint,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            options,
        )?;
        let sample_rate = parameters
            .sample_rate
            .filter(|v| *v > 0)
            .ok_or_else(|| DecodeError("missing sample rate".into()))?;
        let channels = parameters
            .channels
            .map(|v| v.count())
            .filter(|v| *v > 0 && *v <= 32)
            .ok_or_else(|| DecodeError("missing or unsupported channels".into()))?;
        let channel_mask = parameters.channels.map(|v| v.bits());
        let strict_codec = match parameters.codec {
            symphonia::core::codecs::CODEC_TYPE_OPUS => Some("Opus"),
            symphonia::core::codecs::CODEC_TYPE_FLAC => Some("FLAC"),
            symphonia::core::codecs::CODEC_TYPE_ALAC => Some("ALAC"),
            symphonia::core::codecs::CODEC_TYPE_AAC => Some("AAC"),
            symphonia::core::codecs::CODEC_TYPE_EAC3 => Some("AC-3"),
            _ => None,
        };
        let expected_frames = if strict_codec == Some("ALAC") {
            declared_pcm_frames(&parameters).map_err(|e| DecodeError(e.to_string()))?
        } else if matches!(strict_codec, Some("FLAC" | "AAC"))
            // Without a declared trim, container timing is only approximate.
            || strict_codec == Some("AC-3")
                && parameters.time_base
                    == Some(symphonia::core::units::TimeBase::new(1, sample_rate))
        {
            parameters.n_frames
        } else {
            guard::exact_pcm_frames(&parameters)
        };
        let digest_reference = if strict_codec == Some("FLAC") {
            parameters
                .extra_data
                .as_deref()
                .and_then(|v| v.get(18..34))
                .and_then(|v| <[u8; 16]>::try_from(v).ok())
                .filter(|v| *v != [0; 16])
        } else {
            None
        };
        let decoder = catch_unwind(AssertUnwindSafe(|| {
            make_decoder(&parameters, &DecoderOptions { verify: true })
        }))
        .map_err(|_| DecodeError("audio decoder construction panicked".into()))?
        .map_err(|e| DecodeError(format!("no decoder: {e}")))?;
        Ok(Self {
            format,
            decoder,
            track_id,
            scratch: None,
            capacity: 0,
            failed: false,
            strict_codec,
            native_flac: native_flac && strict_codec == Some("FLAC"),
            seek_origin: None,
            #[cfg(feature = "experimental-ac3")]
            direct_ac3,
            digest_reference,
            decoder_eof: false,
            digest_verdict: crate::integrity::Verdict::Pending,
            expected_frames,
            decoded_frames: 0,
            sample_rate,
            channels,
            channel_mask,
        })
    }
    /// Recheck ownership between packet I/O stages; retire failed media/codec state.
    /// An already running regular-file read is not forcibly interrupted.
    pub fn next_chunk_admitted(
        &mut self,
        mut current: impl FnMut() -> Result<(), DecodeError>,
    ) -> Result<Option<Vec<f64>>, DecodeError> {
        if self.failed {
            return Err(DecodeError(
                "audio decoder cannot continue after a failure".into(),
            ));
        }
        loop {
            current()?;
            // A panicked reader or codec may have mutated its internal state. Retire it
            // permanently rather than retrying or publishing a misleading EOF.
            let packet = match catch_unwind(AssertUnwindSafe(|| self.format.next_packet())) {
                Ok(result) => result,
                Err(_) => {
                    self.failed = true;
                    return Err(DecodeError("audio packet reader panicked".into()));
                }
            };
            let packet = match packet {
                Ok(packet) => packet,
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    current()?;
                    self.decoder_eof = true;
                    let verification = self.decoder.finalize().verify_ok;
                    if self.strict_codec == Some("Opus") && verification != Some(true) {
                        self.failed = true;
                        return Err(DecodeError("incomplete Opus stream".into()));
                    }
                    if self.digest_reference.is_some()
                        && self.digest_verdict != crate::integrity::Verdict::Partial
                    {
                        self.digest_verdict = match verification {
                            Some(true) => crate::integrity::Verdict::Verified,
                            Some(false) => crate::integrity::Verdict::Failed,
                            None => crate::integrity::Verdict::Unsupported,
                        };
                    }
                    if verification == Some(false) {
                        self.failed = true;
                        return Err(DecodeError("incomplete native audio stream".into()));
                    }
                    if self
                        .expected_frames
                        .is_some_and(|n| n != self.decoded_frames)
                    {
                        self.failed = true;
                        return Err(DecodeError("incomplete native audio stream".into()));
                    }
                    return Ok(None);
                }
                Err(e) => {
                    self.failed = true;
                    return Err(DecodeError(format!("packet error: {e}")));
                }
            };
            if let Err(error) = current() {
                self.failed = true;
                return Err(error);
            }
            if packet.track_id() != self.track_id {
                continue;
            }
            if self.native_flac
                && let Some(origin) = self.seek_origin
                && origin.checked_add(self.decoded_frames) != Some(packet.ts)
            {
                self.failed = true;
                return Err(DecodeError(
                    "FLAC frames are missing, repeated or out of order".into(),
                ));
            }
            let decoder = self.decoder.as_mut();
            let decoded = match catch_unwind(AssertUnwindSafe(move || {
                // Consume the borrowed codec so its decoded buffer can leave this closure.
                let active_decoder = decoder;
                active_decoder.decode(&packet)
            })) {
                Ok(result) => result,
                Err(_) => {
                    self.failed = true;
                    return Err(DecodeError("audio codec panicked".into()));
                }
            };
            match decoded {
                Ok(decoded) => {
                    if let Err(error) = current() {
                        self.failed = true;
                        return Err(error);
                    }
                    if decoded.spec().rate != self.sample_rate
                        || decoded.spec().channels.count() != self.channels
                    {
                        self.failed = true;
                        return Err(DecodeError("stream changed during decoding".into()));
                    }
                    let capacity = decoded.capacity() as u64;
                    if capacity > 1_048_576 / self.channels as u64 {
                        self.failed = true;
                        return Err(DecodeError("decoded packet exceeds PCM budget".into()));
                    }
                    if self.scratch.is_none() || capacity > self.capacity {
                        self.scratch = Some(SampleBuffer::new(capacity, *decoded.spec()));
                        self.capacity = capacity;
                    }
                    let scratch = self
                        .scratch
                        .as_mut()
                        .ok_or_else(|| DecodeError("missing PCM scratch".into()))?;
                    scratch.copy_interleaved_ref(decoded);
                    let samples = scratch.samples();
                    if !samples.len().is_multiple_of(self.channels)
                        || samples.iter().any(|v| !v.is_finite())
                    {
                        self.failed = true;
                        return Err(DecodeError("incomplete or non-finite PCM sample".into()));
                    }
                    if self.strict_codec.is_some() && samples.is_empty() {
                        continue;
                    }
                    if self.strict_codec.is_some() || self.expected_frames.is_some() {
                        self.decoded_frames = self
                            .decoded_frames
                            .checked_add((samples.len() / self.channels) as u64)
                            .ok_or_else(|| DecodeError("audio frame count overflow".into()))?;
                        if self
                            .expected_frames
                            .is_some_and(|n| self.decoded_frames > n)
                        {
                            self.failed = true;
                            return Err(DecodeError(
                                "native audio exceeds declared PCM frame count".into(),
                            ));
                        }
                    }
                    return Ok(Some(samples.to_vec()));
                }
                Err(SymError::ResetRequired) => {
                    self.failed = true;
                    return Err(DecodeError(
                        "audio codec requires a new decoder after reset or panic".into(),
                    ));
                }
                Err(error) => {
                    self.failed = true;
                    return Err(DecodeError(format!(
                        "{} packet error: {error}",
                        self.strict_codec.unwrap_or("audio codec")
                    )));
                }
            }
        }
    }
}
#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "decode_guard_tests.rs"]
mod guard_tests;

#[cfg(test)]
#[path = "decode_aac_tests.rs"]
mod aac_tests;

#[cfg(test)]
#[path = "decode_aiff_tests.rs"]
mod aiff_tests;

#[cfg(test)]
#[path = "decode_test_fixtures.rs"]
mod fixtures;

/// Bounded user-supplied WAV impulse responses for the shared DSP.
#[cfg(feature = "dsp")]
#[path = "decode_impulse.rs"]
pub mod impulse;

#[cfg(test)]
#[path = "ogg_flac_tests.rs"]
mod ogg_flac_tests;

#[path = "decode_integrity.rs"]
mod integrity;

#[cfg(test)]
#[path = "decode_precision_tests.rs"]
mod precision_tests;
