//! Converting audio on the way out, by driving ffmpeg.
//!
//! **ffmpeg is an external program, not a dependency.** It is looked for, run,
//! and its absence reported in a sentence rather than as a mysterious failure.
//! The rule in `CLAUDE.md` about adding crates is not being bent here: nothing
//! is linked, nothing is vendored, and a build without ffmpeg installed is a
//! build where every other command still works.
//!
//! This is the first thing in the project that **writes audio**, and the line is
//! worth guarding: it writes new files, under a folder the user named, and it
//! never opens a source file for writing. Writing tags into a file produced here
//! is not the tag-rewriting the project refuses — that refusal protects the
//! user's own files, whose modification date, integrity verdict and scan state
//! all depend on not being touched. A file that did not exist a second ago has
//! none of those.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// A format a copy can be converted into.
///
/// Deliberately short. Every entry here is a format a portable player is likely
/// to want, and each one costs a decoder somebody has to have: adding a target
/// nobody asked for is a promise to keep it working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The one every device plays.
    Mp3,
    /// Best quality per byte at low bitrates, and what a modern player wants.
    Opus,
    /// What Apple devices prefer, in an MP4 container.
    Aac,
    /// The free lossy format Ogg carries.
    Vorbis,
    /// Lossless, and much smaller than WAV: the reason to convert a WAV rip.
    Flac,
    /// Uncompressed, for a device that plays nothing else.
    Wav,
}

/// One row per target: how it is typed, what it produces, and how it is asked
/// for on the command line.
///
/// A table rather than a `match` in four places, for the reason the role
/// vocabulary is one: a format added in one place and forgotten in another is
/// a target that half-works.
const TARGETS: &[(&str, Target, &str, &str, bool)] = &[
    // typed, target, extension, ffmpeg codec, lossless
    ("mp3", Target::Mp3, "mp3", "libmp3lame", false),
    ("opus", Target::Opus, "opus", "libopus", false),
    ("aac", Target::Aac, "m4a", "aac", false),
    ("m4a", Target::Aac, "m4a", "aac", false),
    ("vorbis", Target::Vorbis, "ogg", "libvorbis", false),
    ("ogg", Target::Vorbis, "ogg", "libvorbis", false),
    ("flac", Target::Flac, "flac", "flac", true),
    ("wav", Target::Wav, "wav", "pcm", true),
];

impl Target {
    /// The target a typed word names, or `None` for a word that names none.
    pub fn parse(word: &str) -> Option<Target> {
        let wanted = crate::text::normalize(word);
        TARGETS
            .iter()
            .find(|(name, ..)| *name == wanted)
            .map(|(_, target, ..)| *target)
    }

    /// Every spelling accepted, for a message that offers what it refuses.
    pub fn names() -> String {
        let mut names: Vec<&str> = TARGETS.iter().map(|(name, ..)| *name).collect();
        names.dedup();
        names.join(", ")
    }

    /// The targets that have a quality setting at all.
    ///
    /// Read from the same table as everything else, so a format added tomorrow
    /// appears here without anybody remembering to add it — which is the whole
    /// reason the table exists.
    pub fn lossy_names() -> String {
        TARGETS
            .iter()
            .filter(|(_, _, _, _, lossless)| !lossless)
            .map(|(name, ..)| *name)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Accepted quality settings for this encoder, for actionable refusals.
    pub fn quality_forms(self) -> &'static str {
        match self {
            Target::Mp3 => "V0…V9 or a supported MP3 bitrate (8…320k, e.g. 192k)",
            Target::Vorbis => "q0…q10 or a bitrate (32…500k, e.g. 192k)",
            Target::Opus => "a bitrate (8…510k, e.g. 128k)",
            Target::Aac => "a bitrate (8…2048k, e.g. 192k)",
            Target::Flac | Target::Wav => "no quality setting",
        }
    }

    fn row(self) -> (&'static str, &'static str, bool) {
        TARGETS
            .iter()
            .find(|(_, target, ..)| *target == self)
            .map(|(_, _, extension, codec, lossless)| (*extension, *codec, *lossless))
            .unwrap_or(("mp3", "libmp3lame", false))
    }

    /// The file extension a converted file carries, without its dot.
    pub fn extension(self) -> &'static str {
        self.row().0
    }

    /// `true` when the target keeps every sample it was given.
    pub fn lossless(self) -> bool {
        self.row().2
    }

    pub(super) fn validate_encoded_format(
        self,
        properties: &crate::tags::AudioProperties,
    ) -> Result<(), String> {
        let container = properties.container.as_str();
        let codec = properties.codec.as_str();
        if matches!(
            (self, container, codec),
            (Self::Mp3, "mp3", "mp3")
                | (Self::Opus, "ogg", "opus")
                | (Self::Aac, "mp4", "aac")
                | (Self::Vorbis, "ogg", "vorbis")
                | (Self::Flac, "flac", "flac")
                | (Self::Wav, "wav", "pcm" | "pcm_float")
        ) {
            return Ok(());
        }
        Err(format!(
            "encoded output contains {codec:?} in {container:?}, expected .{}",
            self.extension()
        ))
    }

    /// Whether a cover embedded in the source can travel into this target at
    /// all. `false` here is not this code declining to carry it — ffmpeg
    /// itself refuses to mux a picture stream into `wav`, `opus` or `vorbis`
    /// (verified directly: mapping a video stream into any of the three fails
    /// outright and produces no file), so the loss happens at the encoder
    /// whatever is asked of it. [`convert`] reads this same rule, once.
    pub fn keeps_embedded_art(self) -> bool {
        matches!(self, Target::Mp3 | Target::Aac | Target::Flac)
    }

    /// Canonical tag keys known to survive a conversion into this target, or
    /// `None` when every key does.
    ///
    /// Only `wav` has a real answer here. ffmpeg's WAV muxer writes the
    /// legacy RIFF `LIST`/`INFO` chunk, and that chunk's vocabulary is exactly
    /// this short — verified against a real encode carrying ten canonical
    /// tags, of which precisely these six arrived and no others. Every other
    /// target's tag format takes an arbitrary key, so there is nothing here
    /// worth naming.
    fn known_tag_vocabulary(self) -> Option<&'static [&'static str]> {
        match self {
            Target::Wav => Some(&["title", "artist", "album", "genre", "date", "tracknumber"]),
            _ => None,
        }
    }

    /// Canonical tag keys `present` holds that this target is known to drop.
    ///
    /// Empty for every target but `wav`, and empty for `wav` too when nothing
    /// present falls outside its vocabulary — a file tagged with only title,
    /// artist and album loses nothing by becoming a WAV.
    pub fn tags_it_would_drop(self, present: &BTreeMap<String, Vec<String>>) -> Vec<String> {
        let Some(kept) = self.known_tag_vocabulary() else {
            return Vec::new();
        };
        present
            .keys()
            .filter(|key| !kept.contains(&key.as_str()))
            .cloned()
            .collect()
    }

    /// Typical bitrate in kbps, used only to estimate a size before the work is
    /// done. `None` for a lossless target, where the figure would be a fiction.
    fn nominal_kbps(self, quality: Option<Quality>) -> Option<u32> {
        if self.lossless() {
            return None;
        }
        if let Some(Quality::Bitrate(kbps)) = quality {
            return Some(kbps);
        }
        Some(match self {
            // LAME's VBR scale is only a planning estimate, never a fixed rate.
            Target::Mp3 => match quality {
                Some(Quality::Variable(level)) => [245, 225, 190, 175, 165, 130, 115, 100, 85, 65]
                    .get(level as usize)
                    .copied()
                    .unwrap_or(245),
                _ => 245,
            },
            Target::Opus => 128,
            Target::Aac => 192,
            Target::Vorbis => 192,
            _ => 192,
        })
    }
}

/// How hard the encoder should try, as the user asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// A variable-quality setting, `V0`–`V9` for MP3 or `q0`–`q10` for Vorbis:
    /// lower is better for MP3, higher is better for Vorbis, which is the
    /// encoders' own convention and not something to paper over.
    Variable(u32),
    /// A constant bitrate in kbps, written `192k`.
    Bitrate(u32),
}

impl Quality {
    /// Reads `V0`, `q6` or `192k`, and nothing else.
    ///
    /// A value that parses as none of the three is refused rather than quietly
    /// replaced by the default: an encoder silently running at the wrong
    /// setting produces files that are wrong in a way nobody notices until the
    /// card is full.
    pub fn parse(word: &str) -> Option<Quality> {
        let word = word.trim();
        if let Some(digits) = word
            .strip_prefix(['V', 'v', 'Q', 'q'])
            .and_then(|rest| rest.parse::<u32>().ok())
            && digits <= 10
        {
            return Some(Quality::Variable(digits));
        }
        let bitrate = word.strip_suffix(['k', 'K']).unwrap_or(word);
        bitrate
            .parse::<u32>()
            .ok()
            .filter(|kbps| (8..=2048).contains(kbps))
            .map(Quality::Bitrate)
    }

    /// Reads and validates a quality setting for one encoder.
    ///
    /// MP3 accepts only its V scale and supported constant bitrates; Vorbis
    /// accepts its q scale or a bitrate. Opus and AAC have bitrate settings.
    pub fn parse_for(target: Target, word: &str) -> Option<Quality> {
        let word = word.trim();
        let quality = Self::parse(word)?;
        let valid = match quality {
            Quality::Variable(level) => match target {
                Target::Mp3 => word.starts_with(['V', 'v']) && level <= 9,
                Target::Vorbis => word.starts_with(['Q', 'q']) && level <= 10,
                _ => false,
            },
            Quality::Bitrate(kbps) => match target {
                Target::Mp3 => [
                    8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 192, 224, 256, 320,
                ]
                .contains(&kbps),
                Target::Opus => (8..=510).contains(&kbps),
                Target::Aac => (8..=2048).contains(&kbps),
                Target::Vorbis => (32..=500).contains(&kbps),
                _ => false,
            },
        };
        valid.then_some(quality)
    }

    /// How the setting is written, for a message that repeats what was typed.
    pub const FORMS: &'static str = "V0…V9 for MP3, q0…q10 for Vorbis, or a bitrate like 192k";
}

/// What ffmpeg should be told about quality, given the target.
fn quality_arguments(target: Target, quality: Option<Quality>) -> Vec<String> {
    match (target, quality) {
        // A lossless target has no quality knob worth exposing: FLAC's
        // compression level trades encoding time for a few percent, and PCM
        // has none at all.
        (t, _) if t.lossless() => Vec::new(),
        (_, Some(Quality::Bitrate(kbps))) => vec!["-b:a".into(), format!("{kbps}k")],
        (_, Some(Quality::Variable(level))) => vec!["-q:a".into(), level.to_string()],
        // The defaults are the ones each encoder is actually good at, not a
        // single number applied to all of them.
        (Target::Mp3, None) => vec!["-q:a".into(), "0".into()],
        (Target::Vorbis, None) => vec!["-q:a".into(), "6".into()],
        (Target::Opus, None) => vec!["-b:a".into(), "128k".into()],
        (Target::Aac, None) => vec!["-b:a".into(), "192k".into()],
        (_, None) => Vec::new(),
    }
}

/// Roughly what a converted file will weigh, for a report given before the work.
///
/// An estimate, and said to be one wherever it is shown. The alternative is to
/// answer "unknown" to "will this fit on my card", which is the one question
/// somebody filling a card is asking.
pub fn estimated_size(
    target: Target,
    quality: Option<Quality>,
    duration_ms: u64,
    source: u64,
) -> u64 {
    match target.nominal_kbps(quality) {
        // The metadata can omit a duration or round it down to zero. Use the
        // known input size as a fallback estimate for a nonempty conversion.
        Some(_) if duration_ms == 0 => source,
        // kbps is kilobits per second, so a millisecond holds kbps/8 bytes:
        // ms × kbps ÷ 8. Dividing by 8000 instead — seconds and bits confused
        // in one step — made every estimate a thousand times too small, and a
        // card that could "obviously" hold the whole library. A test caught it.
        Some(kbps) => {
            let bytes = u128::from(duration_ms) * u128::from(kbps) / 8;
            u64::try_from(bytes).unwrap_or(u64::MAX)
        }
        // Lossless from lossless: FLAC lands around 60 % of PCM on real music,
        // and PCM from FLAC around the inverse.
        None if target == Target::Flac => (u128::from(source) * 3 / 5) as u64,
        None => source.saturating_mul(2),
    }
}

/// Where ffmpeg is, or `None` when it is not installed.
///
/// Kept as a name here, and answered in [`crate::ffmpeg`]: `spectrum` drives
/// the same program for another purpose, and two searches that could disagree
/// about which ffmpeg is "the" ffmpeg is one too many.
pub fn find_ffmpeg() -> Option<String> {
    crate::ffmpeg::find()
}

/// What to tell somebody who has no ffmpeg, worded so they can act on it.
///
/// One wording for every feature that needs it: see [`crate::ffmpeg::missing`].
pub fn missing_ffmpeg() -> String {
    crate::ffmpeg::missing("--compress")
}

/// Refuses lossless conversions that cannot represent the source samples.
///
/// FLAC stores integer PCM; arbitrary floating-point PCM must remain in a
/// floating-capable container such as WAV rather than being quantized silently.
/// Unknown source precision cannot establish a lossless conversion either.
pub fn validate_conversion(
    properties: &crate::tags::AudioProperties,
    target: Target,
) -> Result<(), String> {
    if target == Target::Flac && floating_pcm(properties) {
        return Err("FLAC cannot preserve arbitrary floating-point PCM; use WAV or copy the source unchanged".into());
    }
    if target.lossless() && properties.bit_depth.is_none_or(|bits| bits == 0) {
        return Err(
            "cannot preserve unknown source PCM precision in a lossless conversion; copy the source unchanged or choose an explicit lossy target".into(),
        );
    }
    if target == Target::Wav && properties.codec != "dsd" {
        wav_encoding(properties)?;
    }
    Ok(())
}

/// Converts one file, and reports what went wrong in words rather than in an
/// exit status.
///
/// The metadata travels from the input's global and first audio-stream tags, and the
/// embedded cover is copied as a picture stream where the container takes one.
/// Neither is perfect — no two tag formats hold quite the same fields, and a
/// Vorbis comment with three values for one field cannot be an ID3 frame that
/// holds one — but losing the artist and the title on the way to a player is
/// not a trade anybody would accept. Explicit ffmpeg mappings preserve these
/// common fields in the converted output.
///
/// Sources must resolve to ordinary local files. Output is encoded in an
/// isolated temporary directory, then atomically replaces an ordinary target;
/// final symlinks and the source itself are refused. A different hard-link
/// alias is replaced without writing through to the original source inode.
pub fn convert(
    ffmpeg: &str,
    source: &Path,
    destination: &Path,
    target: Target,
    quality: Option<Quality>,
) -> Result<(), String> {
    convert_with_dsd_rate(
        ffmpeg,
        source,
        destination,
        target,
        quality,
        Default::default(),
    )
}
/// Convert while selecting the native listening clock for DSD FLAC/WAV only.
pub fn convert_with_dsd_rate(
    ffmpeg: &str,
    source: &Path,
    destination: &Path,
    target: Target,
    quality: Option<Quality>,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<(), String> {
    if let Some(quality) = quality {
        let valid = match quality {
            Quality::Variable(level) => {
                matches!(target, Target::Mp3) && level <= 9
                    || matches!(target, Target::Vorbis) && level <= 10
            }
            Quality::Bitrate(kbps) => Quality::parse_for(target, &format!("{kbps}k")).is_some(),
        };
        if !valid {
            return Err("quality is not supported by the selected encoder".into());
        }
    }
    // Absolute input prevents a literal filename such as `pipe:123` from
    // becoming an ffmpeg protocol, and keeps local conversion local.
    let admitted = source.canonicalize().map_err(|error| error.to_string())?;
    let source_snapshot = super::output::regular_source(&admitted)?;
    if destination
        .canonicalize()
        .is_ok_and(|path| path == admitted)
    {
        return Err("source and destination are the same file".into());
    }
    let temporary = super::TemporaryOutput::new(destination)?;
    encode(ffmpeg, &admitted, temporary.path(), target, quality, rate)?;
    super::output::validate_source_snapshot(source, &source_snapshot)?;
    temporary.publish()
}

fn encode(
    ffmpeg: &str,
    source: &Path,
    destination: &Path,
    target: Target,
    quality: Option<Quality>,
    rate: aede_audio::dsd::ListeningRate,
) -> Result<(), String> {
    if matches!(target, Target::Flac | Target::Wav)
        && crate::tags::read(source)
            .map_err(|e| e.to_string())?
            .properties
            .codec
            == "dsd"
    {
        return super::dsd_pcm::encode_with_rate(
            source,
            None,
            destination,
            target,
            Some(ffmpeg),
            rate,
        );
    }
    let high_precision_flac = if target == Target::Flac {
        let properties = crate::tags::read(source)
            .map_err(|error| format!("cannot determine source PCM representation: {error}"))?
            .properties;
        validate_conversion(&properties, target)?;
        properties.bit_depth.is_some_and(|bits| bits > 24)
    } else {
        false
    };
    let (_, default_codec, _) = target.row();
    let codec = if target == Target::Wav {
        wav_codec(source)?
    } else {
        default_codec
    };
    let mut command = Command::new(ffmpeg);
    command
        // Without this a run in a terminal can stop dead waiting for an answer
        // to a question nobody saw, in the middle of nine hundred files.
        .arg("-nostdin")
        // A decoder error can otherwise leave a partial output with the expected format.
        .args(["-loglevel", "error", "-xerror"])
        .arg("-y")
        .arg("-i")
        .arg(source)
        .args(["-map", "0:a"]);

    // Map optional covers without copying ordinary video streams into audio.
    if target.keeps_embedded_art() {
        command.args([
            "-map",
            "0:v?",
            "-map",
            "-0:V?",
            "-c:v",
            "copy",
            "-disposition:v:0",
            "attached_pic",
        ]);
    }
    if high_precision_flac {
        // FFmpeg otherwise quantizes s32 input to 24 bits. Versions with
        // 32-bit FLAC support require this explicit experimental opt-in;
        // older versions must fail instead of publishing lower precision.
        command.args([
            "-sample_fmt",
            "s32",
            "-strict",
            "experimental",
            "-bits_per_raw_sample",
            "32",
        ]);
    }
    command
        .args(["-map_metadata", "0"])
        // Ogg FLAC keeps tags on the audio stream rather than globally. Merge
        // those missing values while retaining the global metadata already copied.
        .args(["-map_metadata", "0:s:a:0"])
        .args(["-c:a", codec])
        .args(quality_arguments(target, quality))
        .arg(destination);

    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg could not be run: {e}"))?;
    let Some(stderr) = child.stderr.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("ffmpeg did not open its error pipe".into());
    };
    // Only stderr is piped, so draining before wait cannot block on stdout.
    let diagnostic = crate::ffmpeg::diagnostic_tail(stderr);
    if diagnostic.is_err() {
        let _ = child.kill();
    }
    let status = child
        .wait()
        .map_err(|error| format!("ffmpeg could not be reaped: {error}"))?;
    let diagnostic = diagnostic.map_err(|error| format!("cannot read ffmpeg errors: {error}"))?;
    if status.success() {
        if super::output::regular_destination(destination)?.is_none_or(|file| file.len() == 0) {
            return Err("ffmpeg finished without producing a nonempty output".into());
        }
        let written = crate::tags::read(destination)
            .map_err(|error| format!("cannot read encoded output: {error}"))?
            .properties;
        target.validate_encoded_format(&written)?;
        if target.lossless() {
            let source = crate::tags::read(source)
                .map_err(|error| format!("cannot read source precision: {error}"))?
                .properties;
            verify_lossless_properties(&source, &written)?;
        }
        return Ok(());
    }
    // ffmpeg's own words, trimmed to the last few lines: the first ones are
    // usually the banner, and the reason is at the end.
    let said = String::from_utf8_lossy(&diagnostic);
    let reason: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = reason
        .iter()
        .rev()
        .take(2)
        .rev()
        .copied()
        .collect::<Vec<_>>()
        .join("; ");
    Err(match tail.is_empty() {
        true => "ffmpeg failed without saying why".to_string(),
        false => format!("ffmpeg: {tail}"),
    })
}

/// A successful encoder must still retain the source's PCM representation.
fn verify_lossless_properties(
    source: &crate::tags::AudioProperties,
    written: &crate::tags::AudioProperties,
) -> Result<(), String> {
    if !written.lossless
        || source
            .bit_depth
            .is_some_and(|bits| written.bit_depth.is_none_or(|output| output < bits))
        || source
            .sample_rate
            .is_some_and(|rate| written.sample_rate != Some(rate))
        || source
            .channels
            .is_some_and(|channels| written.channels != Some(channels))
    {
        return Err(
            "lossless encoder cannot preserve the source precision, sample rate or channel count"
                .into(),
        );
    }
    if floating_pcm(source) != floating_pcm(written) {
        return Err("lossless encoder changed the PCM sample representation".into());
    }
    Ok(())
}

fn floating_pcm(properties: &crate::tags::AudioProperties) -> bool {
    matches!(properties.codec.as_str(), "pcm_float" | "fl32" | "fl64")
}

/// Uses enough PCM precision for the source rather than forcing CD precision.
/// Unsupported/unknown precision is refused instead of silently quantized.
fn wav_codec(source: &Path) -> Result<&'static str, String> {
    let properties = crate::tags::read(source)
        .map_err(|error| format!("cannot determine source PCM precision: {error}"))?
        .properties;
    wav_encoding(&properties).map(|(codec, _)| codec)
}

fn wav_encoding(properties: &crate::tags::AudioProperties) -> Result<(&'static str, u8), String> {
    if floating_pcm(properties) {
        return match properties.bit_depth {
            Some(32) => Ok(("pcm_f32le", 4)),
            Some(64) => Ok(("pcm_f64le", 8)),
            _ => Err("cannot preserve unsupported floating-point WAV precision".into()),
        };
    }
    match properties.bit_depth {
        Some(1..=16) => Ok(("pcm_s16le", 2)),
        Some(17..=24) => Ok(("pcm_s24le", 3)),
        Some(25..=32) => Ok(("pcm_s32le", 4)),
        _ => Err("cannot preserve unknown or unsupported source PCM precision in WAV".into()),
    }
}

pub(super) fn estimated_wave_size(
    properties: &crate::tags::AudioProperties,
    encoded_size: u64,
) -> Option<u64> {
    let rate = properties.sample_rate.filter(|&rate| rate > 0)?;
    let channels = properties.channels.filter(|&channels| channels > 0)?;
    let (_, bytes_per_sample) = wav_encoding(properties).ok()?;
    let duration = if let Some(duration) = properties.duration_ms {
        u128::from(duration)
    } else {
        let bitrate = properties.bitrate_kbps.filter(|&bitrate| bitrate > 0)?;
        (u128::from(encoded_size) * 8).div_ceil(u128::from(bitrate))
    };
    // The catalogue can round down to whole milliseconds. WAV still needs
    // every output sample slot regardless of how well the source compresses.
    let frames = ((duration + 1) * u128::from(rate)).div_ceil(1000);
    let bytes = frames * u128::from(channels) * u128::from(bytes_per_sample) + 44;
    let bytes = if properties.duration_ms.is_some() {
        bytes
    } else {
        // The bitrate can be nominal. Keep the generic WAV estimate as a floor.
        bytes.max(u128::from(encoded_size) * 2)
    };
    Some(u64::try_from(bytes).unwrap_or(u64::MAX))
}

/// Maximum allowance for encoder delay, padding or differing duration estimates.
const DURATION_TOLERANCE_MS: u64 = 2_000;
/// Retain a modest allowance for trimming on tracks shorter than a second.
const SHORT_TRACK_MIN_TRIM_TOLERANCE_MS: u64 = 250;

/// Checks a converted file the only way a converted file can be checked.
///
/// Comparing checksums is meaningless here: the bytes are different by
/// construction, which is the whole point. What can be checked is that the
/// result is a file this program can read, that it holds audio, and that the
/// audio lasts as long as what went in — which is what catches the failure that
/// actually happens, an encode cut short by a full disk or a killed process.
///
/// It reads the output with Aède's own parsers rather than asking ffmpeg again:
/// a verification that trusts the tool being verified is not one.
pub fn verify(destination: &Path, expected_ms: Option<u64>) -> Result<(), String> {
    let tags = crate::tags::read(destination)
        .map_err(|e| format!("what was written cannot be read back: {e}"))?;
    let Some(written) = tags.properties.duration_ms else {
        return Err("what was written has no readable duration".into());
    };
    if written == 0 {
        if !matches!(tags.properties.codec.as_str(), "pcm" | "pcm_float" | "flac") {
            return Err("what was written holds no audio".into());
        }
        if let Some(expected) = expected_ms.filter(|ms| *ms > 1) {
            return Err(format!(
                "encoded audio lasts less than 1 ms, outside the tolerance for a source of {expected} ms"
            ));
        }
        verify_pcm_audio(destination, true)?;
    } else if tags.properties.container == "flac" {
        // STREAMINFO can still advertise the full duration when the last
        // frames are missing. Reach EOF so the decoder verifies the stream.
        verify_pcm_audio(destination, false)?;
    } else if tags.properties.container == "wav"
        && matches!(tags.properties.codec.as_str(), "pcm" | "pcm_float")
    {
        // The metadata duration can round an incomplete final frame away.
        // Native opening validates chunk extents and frame alignment.
        aede_audio::decode::PcmStreamDecoder::open(destination)
            .map_err(|error| format!("what was written cannot be decoded: {error}"))?;
    }
    // Zero can be a measured duration rounded down from real samples.
    let Some(expected) = expected_ms else {
        return Ok(());
    };
    // Applying the full two-second shortfall to short tracks could accept
    // an output containing only one frame of the original programme.
    let trim_tolerance = expected
        .div_ceil(2)
        .clamp(SHORT_TRACK_MIN_TRIM_TOLERANCE_MS, DURATION_TOLERANCE_MS);
    if expected.saturating_sub(written) > trim_tolerance
        || written.saturating_sub(expected) > DURATION_TOLERANCE_MS
    {
        return Err(format!(
            "encoded audio lasts {written} ms, outside the tolerance for a source of {expected} ms"
        ));
    }
    Ok(())
}

// Drain the decoder so late corruption and incomplete declared streams are detected.
// A file claiming a submillisecond duration may contain only that much PCM.
fn verify_pcm_audio(destination: &Path, submillisecond: bool) -> Result<(), String> {
    let mut decoder = aede_audio::decode::PcmStreamDecoder::open(destination)
        .map_err(|e| format!("what was written cannot be decoded: {e}"))?;
    let limit = u64::from(decoder.sample_rate).div_ceil(1000);
    let mut frames = 0u64;
    while let Some(block) = decoder.next_chunk_f64().map_err(|e| e.to_string())? {
        frames += (block.len() / decoder.channels) as u64;
        if submillisecond && frames >= limit {
            return Err("written PCM disagrees with its submillisecond duration".into());
        }
    }
    if frames == 0 {
        return Err("what was written holds no audio".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "transcode_tests.rs"]
mod tests;
