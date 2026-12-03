//! Bounded optional MP3/AAC renditions of completely validated playback PCM.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use aede_core::copy::TemporaryOutput;

use super::ProtocolError;

const MAX_BYTES: u64 = 256 * 1024 * 1024;
const ENCODING_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
enum Format {
    Mp3,
    Aac,
}

/// A requested lossy encoding and upper bitrate preference, in kilobits per second.
#[derive(Clone, Copy)]
pub(super) struct Options {
    format: Format,
    bitrate: u32,
    cap: Option<u32>,
}

impl Options {
    pub(super) fn new(format: &str, max_bit_rate: u32) -> Result<Self, ProtocolError> {
        let format = match format {
            "mp3" => Format::Mp3,
            "aac" => Format::Aac,
            _ => {
                return Err(ProtocolError::new(
                    10,
                    "compressed audio format must be mp3 or aac",
                ));
            }
        };
        if max_bit_rate != 0 && max_bit_rate < 8 {
            return Err(ProtocolError::new(
                10,
                "audio bitrate cap must be at least 8 kbps or zero",
            ));
        }
        Ok(Self {
            format,
            bitrate: if max_bit_rate == 0 {
                192
            } else {
                max_bit_rate.min(192)
            },
            cap: (max_bit_rate != 0).then_some(max_bit_rate),
        })
    }

    pub(super) fn content_type(self) -> &'static str {
        match self.format {
            Format::Mp3 => "audio/mpeg",
            Format::Aac => "audio/aac",
        }
    }

    pub(super) fn suffix(self) -> &'static str {
        match self.format {
            Format::Mp3 => "mp3",
            Format::Aac => "aac",
        }
    }

    fn bitrate(self, rate: u32) -> Result<u32, String> {
        match self.format {
            Format::Mp3 => {
                if ![8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000].contains(&rate) {
                    return Err(
                        "MP3 does not support this PCM clock; no implicit resampling is performed"
                            .into(),
                    );
                }
                let bitrates: &[u32] = if rate >= 32_000 {
                    &[
                        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
                    ]
                } else {
                    &[8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
                };
                bitrates
                    .iter()
                    .rev()
                    .copied()
                    .find(|bitrate| *bitrate <= self.bitrate)
                    .ok_or_else(|| "MP3 bitrate cap is incompatible with this PCM clock".into())
            }
            Format::Aac => {
                if ![
                    7350, 8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000,
                    88200, 96000,
                ]
                .contains(&rate)
                {
                    return Err(
                        "AAC does not support this PCM clock; no implicit resampling is performed"
                            .into(),
                    );
                }
                Ok(self.cap.map_or(self.bitrate, |cap| {
                    self.bitrate.min((u64::from(cap) * 9 / 10) as u32)
                }))
            }
        }
    }
}

/// The completed encoded file owns its private directory through HTTP consumption.
pub(super) struct Encoded {
    output: TemporaryOutput,
    pub(super) len: u64,
    pub(super) options: Options,
    pub(super) observation: serde_json::Value,
}

impl Encoded {
    pub(super) fn path(&self) -> &Path {
        self.output.path()
    }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Encode only complete, source-verified PCM; no original input reaches FFmpeg.
/// The caller retains its worker/transfer permit and current-source checks.
pub(super) fn encode(
    pcm: &aede_core::playback::network::Rendition,
    options: Options,
    current: impl FnMut() -> Result<(), String>,
) -> Result<Encoded, String> {
    encode_with_program(pcm, options, Path::new("ffmpeg"), current)
}

fn encode_with_program(
    pcm: &aede_core::playback::network::Rendition,
    options: Options,
    program: &Path,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Encoded, String> {
    current()?;
    if matches!(options.format, Format::Mp3) && pcm.channels > 2 {
        return Err(
            "MP3 transcoding requires mono/stereo; no automatic downmix is performed".into(),
        );
    }
    let bitrate = options.bitrate(pcm.sample_rate)?;
    let output = TemporaryOutput::new(
        &std::env::temp_dir().join(format!("aede-subsonic.{}", options.suffix())),
    )
    .map_err(|_| "private audio encoding storage is unavailable")?;
    let mut command = Command::new(program);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-xerror"])
        .args(["-protocol_whitelist", "file,pipe", "-i"])
        .arg(pcm.path())
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-map_metadata", "-1"])
        .args(["-threads", "1", "-filter_threads", "1"])
        .args([
            "-c:a",
            match options.format {
                Format::Mp3 => "libmp3lame",
                Format::Aac => "aac",
            },
        ])
        .args(["-b:a", &format!("{bitrate}k")])
        .args(["-ar", &pcm.sample_rate.to_string()])
        .args([
            "-f",
            match options.format {
                Format::Mp3 => "mp3",
                Format::Aac => "adts",
            },
        ])
        .arg("-y")
        .arg(output.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut process = Process(command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "MP3/AAC transcoding requires FFmpeg installed on PATH".to_owned()
        } else {
            "FFmpeg audio encoder could not be started".to_owned()
        }
    })?);
    let started = Instant::now();
    loop {
        current()?;
        if started.elapsed() >= ENCODING_TIMEOUT {
            return Err("FFmpeg audio transcoding timed out".into());
        }
        if std::fs::metadata(output.path()).is_ok_and(|metadata| metadata.len() >= MAX_BYTES) {
            return Err("compressed audio exceeds its temporary byte budget".into());
        }
        match process.0.try_wait().map_err(|_| "FFmpeg audio encoder status failed")? {
            Some(status) if status.success() => break,
            Some(_) => return Err("FFmpeg audio encoding failed; the requested encoder or source layout is unavailable".into()),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    current()?;
    let metadata = std::fs::metadata(output.path()).map_err(|_| "encoded audio is unavailable")?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() >= MAX_BYTES {
        return Err("encoded audio is empty or exceeds its temporary byte budget".into());
    }
    if matches!(options.format, Format::Aac) {
        let mut encoded =
            std::fs::File::open(output.path()).map_err(|_| "encoded AAC is unavailable")?;
        let properties = aede_audio::decode::read_adts_properties(&mut encoded)
            .map_err(|_| "encoded AAC framing is invalid")?
            .ok_or("encoded AAC has an unsupported speaker layout")?;
        let frames = properties
            .parameters
            .n_frames
            .filter(|frames| *frames > 0)
            .ok_or("encoded AAC contains no audio")?;
        let rate = properties
            .parameters
            .sample_rate
            .ok_or("encoded AAC has no sample clock")?;
        let source = aede_core::playback::decoder::FileDecoder::open_native(pcm.path())
            .map_err(|_| "prepared PCM format could not be confirmed")?;
        if rate != pcm.sample_rate
            || properties
                .parameters
                .channels
                .map(|channels| channels.bits())
                != source.channel_layout().mask()
        {
            return Err("AAC changed the prepared PCM clock or speaker layout".into());
        }
        if options.cap.is_some_and(|cap| {
            u128::from(properties.encoded_bytes) * 8 * u128::from(rate)
                > u128::from(cap) * 1000 * u128::from(frames)
        }) {
            return Err(
                "encoded AAC average bitrate exceeds maxBitRate; choose a different cap or format"
                    .into(),
            );
        }
    }
    let observation = serde_json::json!({
        "version":1,"scope":"prepared_transcode","encoding":options.content_type(),
        "requestedBitrateKbps":bitrate,"lossy":true,"receiverOutputMeasured":false,
        "maxBitrateKbps":options.cap,"sampleRate":pcm.sample_rate,
        "pcm":pcm.observation,
    });
    Ok(Encoded {
        output,
        len: metadata.len(),
        options,
        observation,
    })
}

#[cfg(test)]
#[path = "transcode_tests.rs"]
mod tests;
