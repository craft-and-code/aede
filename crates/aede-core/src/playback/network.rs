//! Private, bounded network renditions; originals and exact-word transports stay untouched.
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

pub use aede_audio::playback::PlaybackProfile;
use aede_audio::playback::{Normalization, PlaybackSession, SourceGain};
use aede_dsp::{ChannelLayout, OutputQuantizer, PcmFormat, QuantizationMode};

use super::{decoder::FileDecoder, normalization};
use crate::copy::TemporaryOutput;
use crate::user::PlaybackSource;

/// Includes the WAV header; each caller also bounds its aggregate retained renditions.
pub const MAX_RENDITION_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Encoding {
    Pcm24,
    Pcm32,
    Float64,
}
impl Encoding {
    fn bits(self) -> u16 {
        match self {
            Self::Pcm24 => 24,
            Self::Pcm32 => 32,
            Self::Float64 => 64,
        }
    }
}

/// Completed known-speaker WAV in a private temporary directory, removed when its last owner drops.
pub struct Rendition {
    output: TemporaryOutput,
    header_bytes: u64,
    /// Actual submitted network clock, after explicitly requested rate conversion.
    pub sample_rate: u32,
    /// Exact rendered frame count, including causal DSP tails.
    pub frames: u64,
    /// Admitted network speakers; known multichannel positions remain in the WAV header.
    pub channels: u16,
    /// Submitted word width; integer32 and floating sources are never narrowed to PCM24.
    pub bit_depth: u16,
    /// Whether the WAV carries IEEE float64 instead of signed integer PCM.
    pub floating_point: bool,
    /// Producer measurements of this completed rendition, not receiver/DAC measurements.
    pub observation: serde_json::Value,
}
impl Rendition {
    /// Path of the private derived WAV, valid only while this owner lives.
    pub fn path(&self) -> &Path {
        self.output.path()
    }
    /// Exact HTTP payload size, including the completed WAV header.
    pub fn len(&self) -> u64 {
        let data = self.frames * u64::from(self.channels) * u64::from(self.bit_depth / 8);
        self.header_bytes + data + data % 2
    }
    /// Whether the decoded programme and its tail produced no frames.
    pub fn is_empty(&self) -> bool {
        self.frames == 0
    }
}

/// Render through the same complete float64 session as native playback.
///
/// A finished seekable rendition avoids invented WAV lengths and restarting DSP
/// filters at HTTP byte seeks. Work is cancellable between decoder/DSP blocks;
/// the caller retains authorization and its worker permit until this returns.
pub fn render(
    path: &Path,
    expected: &PlaybackSource,
    profile: PlaybackProfile,
    byte_limit: u64,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Rendition, String> {
    profile.validate()?;
    let check = || -> Result<(), String> {
        crate::copy::validate_source(path)?;
        if !expected.matches_metadata(&std::fs::metadata(path).map_err(|e| e.to_string())?) {
            return Err("network DSP source changed; rescan the library".into());
        }
        Ok(())
    };
    current()?;
    check()?;
    let tags = crate::tags::read(path).map_err(|e| e.to_string())?;
    // Compressed float APE/WavPack deliberately have no integer precision in
    // shared tags. Keep their decoded words wide instead of guessing PCM24.
    // DSD bit depth belongs to its one-bit carrier, not to the decoded PCM words.
    let decoded_dsd = tags.properties.codec == "dsd";
    let encoding = if decoded_dsd
        || matches!(
            tags.properties.codec.as_str(),
            "pcm_float" | "fl32" | "fl64"
        )
        || (tags.properties.lossless && tags.properties.bit_depth.is_none())
    {
        Encoding::Float64
    } else if tags.properties.bit_depth.is_some_and(|bits| bits > 32) {
        return Err(
            "Network DSP cannot preserve this integer precision; request original audio.".into(),
        );
    } else if tags.properties.bit_depth.is_some_and(|bits| bits > 24) {
        Encoding::Pcm32
    } else {
        Encoding::Pcm24
    };
    let mode = match profile.normalize {
        Normalization::Off => normalization::Mode::Off,
        Normalization::Track => normalization::Mode::Track,
        Normalization::Album => normalization::Mode::Album,
    };
    let gain = normalization::select_raw(&tags, mode, profile.render.target_lufs)
        .map_err(|e| e.to_string())?;
    let mut decoder = FileDecoder::open(path).map_err(|e| e.to_string())?;
    let input = PcmFormat::with_layout(decoder.sample_rate(), decoder.channel_layout())
        .map_err(|e| e.to_string())?;
    let rate = profile.render.output_rate.unwrap_or(input.sample_rate());
    if input.channels() <= 2 && !matches!(input.layout().mask(), Some(0x1 | 0x3 | 0x4)) {
        return Err("Network DSP requires conventional mono/stereo speaker positions.".into());
    }
    let layout = if input.channels() > 2 {
        input.layout()
    } else {
        ChannelLayout::STEREO
    };
    let mut session = PlaybackSession::with_output_layout(input, rate, layout, profile, 1.)?;
    let channels = layout.channels();
    let bits = encoding.bits();
    let floating_point = matches!(encoding, Encoding::Float64);
    let extensible = channels > 2 || floating_point;
    let frame_bytes = u64::from(channels) * u64::from(bits / 8);
    let header_bytes = if extensible { 68 } else { 44 } + if floating_point { 12 } else { 0 };
    session.begin_track(
        0,
        SourceGain::Unprocessed {
            gain_db: gain.map_or(0., |g| g.gain_db),
            peak: gain.and_then(|g| g.source_peak),
        },
    )?;
    let output = TemporaryOutput::new(&std::env::temp_dir().join("aede-network.wav"))?;
    let mut file = File::create(output.path()).map_err(|e| e.to_string())?;
    file.write_all(&[0; 80][..header_bytes as usize])
        .map_err(|e| e.to_string())?;
    let mut frames = 0u64;
    let limit = byte_limit.min(MAX_RENDITION_BYTES);
    let mut quantizer = OutputQuantizer::new(QuantizationMode::PreserveExact);
    let mut write = |samples: &[f64]| -> Result<(), String> {
        if !samples.len().is_multiple_of(usize::from(channels))
            || samples.iter().any(|s| !s.is_finite())
        {
            return Err("invalid rendered network PCM".into());
        }
        frames = frames
            .checked_add(samples.len() as u64 / u64::from(channels))
            .ok_or("network DSP length overflow")?;
        let data_bytes = frames * frame_bytes;
        if header_bytes + data_bytes + data_bytes % 2 > limit {
            return Err("network DSP rendition exceeds its temporary byte budget".into());
        }
        let mut bytes = Vec::with_capacity(samples.len() * usize::from(bits / 8));
        for sample in samples {
            match encoding {
                Encoding::Pcm24 => {
                    bytes.extend_from_slice(&quantizer.i24(*sample).to_le_bytes()[..3])
                }
                Encoding::Pcm32 => bytes.extend_from_slice(&quantizer.i32(*sample).to_le_bytes()),
                Encoding::Float64 => bytes.extend_from_slice(&sample.to_le_bytes()),
            }
        }
        file.write_all(&bytes).map_err(|e| e.to_string())
    };
    let mut samples = vec![0.; 4096 * usize::from(input.channels())];
    let mut path_checked = std::time::Instant::now();
    let mut decoded_audio = false;
    loop {
        current()?;
        if path_checked.elapsed() >= std::time::Duration::from_secs(1) {
            check()?;
            path_checked = std::time::Instant::now();
        }
        let count = decoder
            .read_frames(&mut samples)
            .map_err(|e| e.to_string())?;
        if count == 0 {
            if !decoded_audio {
                return Err("network DSP source contains no audio frames".into());
            }
            break;
        }
        decoded_audio = true;
        write(
            session
                .push_source(&samples[..count * usize::from(input.channels())], 1.)?
                .samples,
        )?;
    }
    write(session.end_track(1.)?.samples)?;
    current()?;
    write(session.finish(1.)?.samples)?;
    current()?;
    check()?;
    let size = frames
        .checked_mul(frame_bytes)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("network WAV is too large")?;
    let padding = size % 2;
    if padding != 0 {
        file.write_all(&[0]).map_err(|e| e.to_string())?;
    }
    let byte_rate = rate
        .checked_mul(frame_bytes as u32)
        .ok_or("invalid network PCM clock")?;
    let mut header = Vec::with_capacity(header_bytes as usize);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(size + padding + header_bytes as u32 - 8).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&(if extensible { 40u32 } else { 16 }).to_le_bytes());
    header.extend_from_slice(&(if extensible { 0xfffeu16 } else { 1 }).to_le_bytes());
    header.extend_from_slice(&channels.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&byte_rate.to_le_bytes());
    header.extend_from_slice(&(frame_bytes as u16).to_le_bytes());
    header.extend_from_slice(&bits.to_le_bytes());
    if extensible {
        header.extend_from_slice(&22u16.to_le_bytes());
        header.extend_from_slice(&bits.to_le_bytes());
        header.extend_from_slice(
            &layout
                .mask()
                .ok_or("network PCM requires known speaker positions")?
                .to_le_bytes(),
        );
        header.extend_from_slice(&(if floating_point { 3u32 } else { 1 }).to_le_bytes());
        header.extend_from_slice(&[0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    }
    if floating_point {
        header.extend_from_slice(b"fact");
        header.extend_from_slice(&4u32.to_le_bytes());
        header.extend_from_slice(&(frames as u32).to_le_bytes());
    }
    header.extend_from_slice(b"data");
    header.extend_from_slice(&size.to_le_bytes());
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    file.write_all(&header).map_err(|e| e.to_string())?;
    let diagnostics = session.diagnostics();
    let profile = session.active_profile();
    let mut effects = Vec::new();
    for (enabled, name) in [
        (profile.bass != 0. || profile.treble != 0., "tone"),
        (
            profile.preamp != 0. || diagnostics.source_gain_db.is_some_and(|db| db != 0.),
            "gain",
        ),
        (profile.effects.equalizer.active(), "equalizer"),
        (profile.effects.impulse.is_some(), "convolution"),
        (profile.effects.crossfeed != 0., "crossfeed"),
        (profile.effects.ceiling_db.is_some(), "limiter"),
        (
            profile.pre_downmix.as_ref().is_some_and(|p| p.enabled),
            "source_channels",
        ),
        (input.sample_rate() != rate, "resampling"),
        (input.layout() != layout, "channel_mapping"),
    ] {
        if enabled {
            effects.push(name);
        }
    }
    let source_float = matches!(
        tags.properties.codec.as_str(),
        "pcm_float" | "fl32" | "fl64"
    );
    let source_bits = tags
        .properties
        .bit_depth
        .filter(|_| !decoded_dsd)
        .map(|bits| {
            if source_float {
                match bits {
                    32 => 24,
                    64 => 53,
                    _ => bits,
                }
            } else {
                bits
            }
        });
    let mut observation = serde_json::json!({
        "version":1,"route":"network","destination":"network",
        "scope":"prepared_pcm","policy":"dsp","precision":64,"effects":effects,
        "input":{"rate":input.sample_rate(),"channels":input.channels(),"mask":input.layout().mask(),"bits":source_bits},
        "output":{"rate":rate,"channels":channels,"mask":layout.mask(),"bits":if floating_point {53} else {bits},"storageBits":bits},
        "renderedFrames":frames,"health":null,"consumedFrames":null,
        "diagnostics":aede_audio::playback::diagnostics_json(&diagnostics)
    });
    if decoded_dsd {
        observation["source"] = serde_json::json!({"codec":"dsd","rate":tags.properties.sample_rate,"bits":1,"channels":tags.properties.channels});
    }
    Ok(Rendition {
        output,
        header_bytes,
        sample_rate: rate,
        frames,
        channels,
        bit_depth: bits,
        floating_point,
        observation,
    })
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
