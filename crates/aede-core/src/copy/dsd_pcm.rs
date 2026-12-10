//! Explicit DSD-to-PCM24 export, using the qualified native listening filter.
use super::transcode::Target;
use aede_audio::dsd::{Decoder, Profile, RawSource};
use std::{
    fs::{File, Metadata, OpenOptions},
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
    time::SystemTime,
};

#[cfg(test)]
const RATE: u32 = aede_audio::dsd::LISTENING_SAMPLE_RATE;
const HEADER: u64 = 68;

/// Exact RIFF/WAVE PCM24 size; large tracks can use FLAC instead.
pub fn sacd_pcm_size(
    selection: crate::sacd::Selection,
    channels: Option<u16>,
) -> Result<u64, String> {
    sacd_pcm_size_with_rate(selection, channels, Default::default())
}
/// Exact PCM24 export size at the selected native listening clock.
pub fn sacd_pcm_size_with_rate(
    selection: crate::sacd::Selection,
    channels: Option<u16>,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<u64, String> {
    let frames = u64::from(selection.frames) * u64::from(rate.hz()) / 75;
    wave_size(
        frames,
        usize::from(channels.ok_or("missing SACD channel count")?),
    )
}

/// Exact WAV output size after admission to the RIFF size limit.
pub fn sacd_wave_size_with_rate(
    selection: crate::sacd::Selection,
    channels: Option<u16>,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<u64, String> {
    let length = sacd_pcm_size_with_rate(selection, channels, rate)?;
    riff_size(length)?;
    Ok(length)
}

fn wave_size(frames: u64, channels: usize) -> Result<u64, String> {
    if frames == 0 || !(1..=6).contains(&channels) {
        return Err("invalid PCM export dimensions".into());
    }
    frames
        .checked_mul(channels as u64)
        .and_then(|n| n.checked_mul(3))
        .and_then(|n| n.checked_add(HEADER + (n & 1)))
        .ok_or_else(|| "PCM export size overflow".into())
}
fn riff_size(length: u64) -> Result<u32, &'static str> {
    u32::try_from(length - 8).map_err(|_| "WAV exceeds the RIFF 4 GiB limit; choose FLAC")
}

fn wave_header(frames: u64, channels: usize, mask: u32, rate: u32) -> Result<Vec<u8>, String> {
    let length = wave_size(frames, channels)?;
    let riff = riff_size(length)?;
    let bytes =
        u32::try_from(frames * channels as u64 * 3).map_err(|_| "WAV payload exceeds RIFF")?;
    let align = channels as u16 * 3;
    let mut out = b"RIFF".to_vec();
    out.extend(riff.to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(40u32.to_le_bytes());
    out.extend(0xfffeu16.to_le_bytes());
    out.extend((channels as u16).to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * u32::from(align)).to_le_bytes());
    out.extend(align.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend(22u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend(mask.to_le_bytes());
    out.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    Ok(out)
}
#[derive(PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64),
}
fn stamp(metadata: Metadata) -> io::Result<Stamp> {
    if !metadata.is_file() {
        return Err(io::Error::other("DSD export requires a regular source"));
    }
    Ok(Stamp {
        bytes: metadata.len(),
        modified: metadata.modified()?,
        #[cfg(unix)]
        identity: {
            use std::os::unix::fs::MetadataExt;
            (metadata.dev(), metadata.ino())
        },
    })
}
struct Source<'a> {
    path: &'a Path,
    retained: File,
    stamp: Stamp,
    decoder: Decoder,
    frames: u64,
}
impl<'a> Source<'a> {
    fn open(
        path: &'a Path,
        selection: Option<crate::sacd::Selection>,
        rate: aede_audio::dsd::ListeningRate,
    ) -> Result<Self, String> {
        super::validate_source(path)?;
        let retained = File::open(path).map_err(|e| e.to_string())?;
        let original =
            stamp(retained.metadata().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let file = retained.try_clone().map_err(|e| e.to_string())?;
        let raw = match selection {
            Some(selection) => RawSource::from_sacd_selection(file, selection.native()),
            None => RawSource::from_file(file),
        }
        .map_err(|e| e.to_string())?;
        let info = raw.info();
        let decoder = Decoder::from_source_with_rate(raw, Profile::Listening, rate)
            .map_err(|e| e.to_string())?;
        let frames = info
            .samples
            .div_ceil(u64::from(info.sample_rate / rate.hz()));
        let value = Self {
            path,
            retained,
            stamp: original,
            decoder,
            frames,
        };
        value.current()?;
        Ok(value)
    }
    fn current(&self) -> Result<(), String> {
        super::validate_source(self.path)?;
        for metadata in [self.retained.metadata(), std::fs::metadata(self.path)] {
            if stamp(metadata.map_err(|e| e.to_string())?).map_err(|e| e.to_string())? != self.stamp
            {
                return Err("DSD source changed during PCM export".into());
            }
        }
        Ok(())
    }
    fn write(&mut self, writer: &mut impl Write) -> Result<u64, String> {
        let channels = self.decoder.info().channels;
        let mut quantizer = aede_dsp::TpdfQuantizer::default();
        let mut frames = 0u64;
        loop {
            self.current()?;
            let block = self
                .decoder
                .next_chunk_f64(|| Ok(()))
                .map_err(|e| e.to_string())?;
            self.current()?;
            let Some(block) = block else { break };
            if !block.len().is_multiple_of(channels) {
                return Err("partial DSD PCM frame".into());
            }
            let mut packed = Vec::with_capacity(block.len() * 3);
            for sample in block {
                if !sample.is_finite() || !(-1.0..=1.0).contains(&sample) {
                    return Err("DSD PCM exceeds the integer range; refusing clipped export".into());
                }
                let scaled = sample * 8_388_608.;
                let value = if scaled.fract() == 0. {
                    scaled.clamp(-8_388_608., 8_388_607.) as i32
                } else {
                    quantizer.i24(sample)
                };
                packed.extend(&value.to_le_bytes()[..3]);
            }
            frames += (packed.len() / 3 / channels) as u64;
            if frames > self.frames {
                return Err("DSD PCM exceeds selected source length".into());
            }
            writer.write_all(&packed).map_err(|e| e.to_string())?;
        }
        if frames != self.frames {
            return Err("incomplete selected DSD PCM".into());
        }
        Ok(frames * channels as u64 * 3)
    }
}
struct Encoder(std::process::Child);
impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Encode a selected ISO or a standalone DSD derivative; callers own atomic publication.
pub fn export_sacd_pcm(
    source: &Path,
    selection: crate::sacd::Selection,
    destination: &Path,
    target: Target,
    ffmpeg: Option<&str>,
) -> Result<(), String> {
    encode(source, Some(selection), destination, target, ffmpeg)
}
/// Export selected original DSD at a chosen native PCM24 listening clock.
pub fn export_sacd_pcm_with_rate(
    source: &Path,
    selection: crate::sacd::Selection,
    destination: &Path,
    target: Target,
    ffmpeg: Option<&str>,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<(), String> {
    encode_with_rate(source, Some(selection), destination, target, ffmpeg, rate)
}
pub(super) fn encode(
    source: &Path,
    selection: Option<crate::sacd::Selection>,
    destination: &Path,
    target: Target,
    ffmpeg: Option<&str>,
) -> Result<(), String> {
    encode_with_rate(
        source,
        selection,
        destination,
        target,
        ffmpeg,
        Default::default(),
    )
}
pub(super) fn encode_with_rate(
    source: &Path,
    selection: Option<crate::sacd::Selection>,
    destination: &Path,
    target: Target,
    ffmpeg: Option<&str>,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<(), String> {
    if !matches!(target, Target::Flac | Target::Wav) {
        return Err("DSD PCM export supports FLAC and WAV only".into());
    }
    let mut source = Source::open(source, selection, rate)?;
    let info = source.decoder.info();
    if target == Target::Wav {
        let header = wave_header(source.frames, info.channels, info.channel_mask, rate.hz())?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(|e| e.to_string())?;
        let mut output = io::BufWriter::new(file);
        output.write_all(&header).map_err(|e| e.to_string())?;
        let bytes = source.write(&mut output)?;
        if bytes & 1 != 0 {
            output.write_all(&[0]).map_err(|e| e.to_string())?;
        }
        output.flush().map_err(|e| e.to_string())?;
        output.get_ref().sync_all().map_err(|e| e.to_string())?;
    } else {
        let ffmpeg = ffmpeg.ok_or_else(super::transcode::missing_ffmpeg)?;
        let mut child = Encoder(
            Command::new(ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-n",
                    "-f",
                    "s24le",
                    "-ar",
                    &rate.hz().to_string(),
                    "-ac",
                    &info.channels.to_string(),
                    "-channel_layout",
                    &format!("0x{:x}", info.channel_mask),
                    "-i",
                    "pipe:0",
                    "-map",
                    "0:a:0",
                    "-c:a",
                    "flac",
                    // Keep a valid nominal block size even when the entire
                    // source is a final partial block shorter than 16 frames.
                    "-frame_size",
                    "4096",
                    "-sample_fmt",
                    "s32",
                    "-bits_per_raw_sample",
                    "24",
                    "-metadata",
                    &format!(
                        "WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x{:x}",
                        info.channel_mask
                    ),
                    "-f",
                    "flac",
                ])
                .arg(destination)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("cannot start FLAC encoder: {e}"))?,
        );
        let stderr = child
            .0
            .stderr
            .take()
            .ok_or("FLAC encoder has no diagnostic pipe")?;
        let diagnostic = std::thread::spawn(move || crate::ffmpeg::diagnostic_tail(stderr));
        let result = match child.0.stdin.take() {
            Some(mut stdin) => source.write(&mut stdin),
            None => Err("FLAC encoder has no input pipe".into()),
        };
        if result.is_err() {
            let _ = child.0.kill();
        }
        let status = child.0.wait();
        let diagnostic = diagnostic
            .join()
            .map_err(|_| "FLAC diagnostic reader failed")?
            .map_err(|e| e.to_string())?;
        result?;
        if !status.map_err(|e| e.to_string())?.success() {
            return Err(format!(
                "FLAC encoding failed: {}",
                String::from_utf8_lossy(&diagnostic)
            ));
        }
    }
    source.current()?;
    let properties = crate::tags::read(destination)
        .map_err(|e| e.to_string())?
        .properties;
    target.validate_encoded_format(&properties)?;
    if properties.sample_rate != Some(rate.hz())
        || properties.bit_depth != Some(24)
        || properties.channels != Some(info.channels as u16)
        || !properties.lossless
    {
        return Err("PCM exporter did not preserve its declared PCM24 profile".into());
    }
    Ok(())
}
#[cfg(test)]
#[path = "dsd_pcm_tests.rs"]
mod tests;
