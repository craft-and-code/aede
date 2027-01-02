//! Reading of metadata and audio properties.
//!
//! Each format has its own submodule. They all converge on [`RawTags`], whose
//! keys are normalised on the Vorbis Comment vocabulary (`title`, `artist`,
//! `albumartist`, `date`…): it is the cleanest common denominator, and the one
//! MusicBrainz uses.
//!
//! The formats a library is actually made of are parsed here, from the
//! specifications: it is what allows the encoder delay, the ALAC magic cookie
//! and the Opus pre-skip to be extracted, none of which a general-purpose
//! library exposes. Anything else falls through to [`foreign`].

mod adts;
pub(crate) mod bytes;
pub mod dsd;
pub mod flac;
pub mod foreign;
pub mod id3;
mod matroska;
pub mod mp3;
pub mod mp4;
pub mod ogg;
pub mod riff;

#[cfg(test)]
#[path = "test_support.rs"]
mod test_support;

use std::collections::BTreeMap;
use std::path::Path;

/// Technical properties of the audio stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioProperties {
    /// Stream codec: `flac`, `mp3`, `alac`, `aac`, `vorbis`, `opus`, `pcm`.
    pub codec: String,
    /// Container: `flac`, `mp3`, `mp4`, `ogg`, `wav`, `aiff`.
    pub container: String,
    /// Sampling frequency in hertz, as declared by the stream header.
    pub sample_rate: Option<u32>,
    /// Bits per sample. Always absent for a lossy codec, which has no such
    /// notion.
    pub bit_depth: Option<u16>,
    /// Number of channels: 1 for mono, 2 for stereo, more for multichannel.
    pub channels: Option<u16>,
    /// Playing time in milliseconds. Absent when the file is truncated or its
    /// header is unusable.
    pub duration_ms: Option<u64>,
    /// Bitrate in kbit/s: measured when the container states it, estimated from
    /// the size of the audio data otherwise.
    pub bitrate_kbps: Option<u32>,
    /// Whether the encoding preserves the original signal. Decides which
    /// quality tier the file lands in.
    pub lossless: bool,
}

impl AudioProperties {
    /// Whether the identified audio encoding is lossless.
    pub fn known_losslessness(&self) -> Option<bool> {
        let codec = self.codec.trim();
        // A WAV extensible descriptor can leave the actual codec unknown.
        if codec.is_empty()
            || (self.container.eq_ignore_ascii_case("wav")
                && codec.eq_ignore_ascii_case("wav_0xfffe"))
        {
            return None;
        }
        // The MP4 reader also preserves unrecognised sample-description codes.
        // Only its positively identified lossy codecs establish lossiness.
        if !self.lossless
            && self.container.eq_ignore_ascii_case("mp4")
            && !["aac", "opus", "ac3", "eac3"]
                .iter()
                .any(|known| codec.eq_ignore_ascii_case(known))
        {
            return None;
        }
        Some(self.lossless)
    }

    /// `true` if the stream goes beyond CD format (44.1 kHz / 16 bits).
    pub fn is_hi_res(&self) -> bool {
        self.lossless
            && (self.sample_rate.unwrap_or(0) > 48_000 || self.bit_depth.unwrap_or(0) > 16)
    }

    /// Readable label: `FLAC 24/96`, `MP3 320`, `AAC`…
    pub fn quality_label(&self) -> String {
        if self.codec == "dsd" {
            return self
                .sample_rate
                .filter(|rate| {
                    let level = rate / 44_100;
                    rate % 44_100 == 0 && level >= 64 && level.is_power_of_two()
                })
                .map_or_else(|| "DSD".into(), |rate| format!("DSD{}", rate / 44_100));
        }
        let codec = self.codec.to_uppercase();
        let depth = self.bit_depth.filter(|&bits| bits > 0);
        let rate = self.sample_rate.filter(|&rate| rate > 0);
        match (self.lossless, depth, rate) {
            (true, Some(bits), Some(rate)) => {
                let khz = rate as f64 / 1000.0;
                if khz.fract() == 0.0 {
                    format!("{codec} {bits}/{}", khz as u32)
                } else {
                    format!("{codec} {bits}/{khz:.1}")
                }
            }
            _ => match self.bitrate_kbps.filter(|&bitrate| bitrate > 0) {
                Some(kbps) => format!("{codec} {kbps}"),
                None => codec,
            },
        }
    }
}

/// Raw metadata read from a file, before any entity matching.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawTags {
    /// Ordinary audio members of a data image; never used for SACD.
    pub data_image: Option<crate::data_image::Metadata>,
    /// Native per-track metadata for a physical SACD image.
    pub sacd: Option<crate::sacd::Metadata>,
    /// Normalised fields; a key may carry several values
    /// (several artists, several genres…).
    pub fields: BTreeMap<String, Vec<String>>,
    /// Technical characteristics of the stream, filled in even when the file
    /// carries no tag at all.
    pub properties: AudioProperties,
    /// Is cover art embedded in the file?
    pub has_embedded_art: bool,
}

pub(crate) fn nonblank_text(value: &str) -> Option<&str> {
    let value = value.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!value.is_empty()).then_some(value)
}

/// A retained tag can begin with values the native reader would have skipped.
pub(crate) fn first_text_value(values: &[String]) -> Option<&str> {
    values.iter().find_map(|value| nonblank_text(value))
}

impl RawTags {
    /// Adds a value under `key`, after normalising the key to the Vorbis
    /// Comment vocabulary.
    ///
    /// The value is trimmed of whitespace and of the null bytes that some
    /// taggers leave behind. Paired label and work lists retain empty and
    /// repeated values to keep names aligned with their identifiers.
    pub fn insert(&mut self, key: &str, value: impl Into<String>) {
        let value: String = value.into();
        let value = nonblank_text(&value).unwrap_or_default().to_owned();
        let key = canonical_key(key);
        let positional = matches!(
            key.as_str(),
            "label" | "musicbrainz_labelid" | "grouping" | "musicbrainz_workid"
        );
        if value.is_empty() && !positional {
            return;
        }
        let entry = self.fields.entry(key).or_default();
        if positional || !entry.contains(&value) {
            entry.push(value);
        }
    }

    /// Complete positional lists before appending an independent tag block.
    fn finish_positional_pairs(&mut self) {
        for [name, id] in [
            ["label", "musicbrainz_labelid"],
            ["grouping", "musicbrainz_workid"],
        ] {
            let length = self.all(name).len().max(self.all(id).len());
            if length > 0 {
                for key in [name, id] {
                    self.fields
                        .entry(key.into())
                        .or_default()
                        .resize(length, String::new());
                }
            }
        }
    }

    /// First value of a field.
    pub fn first(&self, key: &str) -> Option<&str> {
        self.fields
            .get(key)
            .and_then(|v| v.first())
            .map(|s| s.as_str())
    }

    /// All values of a field.
    pub fn all(&self, key: &str) -> &[String] {
        self.fields.get(key).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// First value among several candidate keys, in the given order.
    pub fn first_of(&self, keys: &[&str]) -> Option<&str> {
        keys.iter().find_map(|k| self.first(k))
    }

    /// `true` when no textual field was found. The audio properties may still
    /// be filled in: an untagged file is not an unreadable one.
    pub fn is_empty(&self) -> bool {
        self.fields.values().flatten().all(String::is_empty)
    }
}

/// Error while reading an audio file.
#[derive(Debug)]
pub enum TagError {
    /// The file could not be opened or a read failed part-way through; the
    /// content itself is not implicated.
    Io(std::io::Error),
    /// The file does not carry the signature expected for its extension.
    UnrecognizedFormat,
    /// Inconsistent internal structure (truncated or corrupted file).
    Malformed(&'static str),
    /// Structural failure with a diagnostic supplied by an external format reader.
    MalformedDetail(String),
}

impl std::fmt::Display for TagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TagError::Io(e) => write!(f, "input/output error: {e}"),
            TagError::UnrecognizedFormat => write!(f, "unrecognised file signature"),
            TagError::Malformed(what) => write!(f, "malformed file: {what}"),
            TagError::MalformedDetail(what) => write!(f, "malformed file: {what}"),
        }
    }
}

impl std::error::Error for TagError {}

impl From<std::io::Error> for TagError {
    fn from(e: std::io::Error) -> Self {
        TagError::Io(e)
    }
}

/// Extensions treated as audio tracks.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "iso", // Parsed here.
    #[cfg(feature = "experimental-ac3")]
    "m4v",
    "flac",
    "mp3",
    "m4a",
    "m4b",
    "mp4",
    "alac",
    "ogg",
    "oga",
    "opus",
    "wav",
    "wave",
    "aif",
    "aiff",
    "aifc", // Handed to `lofty`.
    "dsf",
    "dff",
    "aac",
    "ape",
    "wv",
    "mpc",
    "mp+",
    "mpp",
    "mka",
    "mkv",
    "webm",
    "weba",
];

/// `true` if the path extension is one of the supported audio formats.
pub fn is_audio_path(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => {
            let ext = ext.to_ascii_lowercase();
            AUDIO_EXTENSIONS.contains(&ext.as_str())
        }
        None => false,
    }
}

/// Reads the tags and properties of an audio file.
///
/// Dispatch is driven first by the **actual signature** of the file, and only
/// then by the extension: a real library always contains a few `.mp3` files
/// that are in fact FLAC.
pub fn read(path: &Path) -> Result<RawTags, TagError> {
    // A playlist only means something beside the clips it names.
    if crate::bluray::is_playlist(path)
        && path.parent().is_some_and(crate::bluray::is_playlist_folder)
    {
        return crate::bluray::inspect(path);
    }
    let mut file = bytes::open_regular(path)?;
    let tags = read_opened(&mut file, true)?;
    if tags.data_image.as_ref().is_some_and(|image| {
        image
            .entries
            .iter()
            .any(|e| crate::data_image::key(&path.to_string_lossy(), &e.path).len() > 16384)
    }) {
        return Err(TagError::Malformed(
            "data-image track reference exceeds its budget",
        ));
    }
    Ok(tags)
}

pub(crate) fn read_audio_member(path: &Path) -> Result<RawTags, TagError> {
    let mut file = bytes::open_regular(path)?;
    read_opened(&mut file, false)
}

/// Read metadata from an already opened regular file without reopening a path.
///
/// The descriptor is rewound first; native and fallback parsers inspect that
/// same descriptor by signature. This lets callers retain their source identity
/// checks across path replacement. It does not acquire or validate a filesystem
/// identity for the caller. Subsequent descriptor reads need their own seek.
pub fn read_from_file(file: &mut std::fs::File) -> Result<RawTags, TagError> {
    use std::io::{Seek, SeekFrom};
    if !file.metadata()?.is_file() {
        return Err(TagError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "metadata descriptor must be a regular file",
        )));
    }
    file.seek(SeekFrom::Start(0))?;
    read_opened(file, true)
}

fn read_opened(file: &mut std::fs::File, allow_images: bool) -> Result<RawTags, TagError> {
    let size = file.metadata()?.len();
    let magic = read_magic(file)?;

    // Exact coded ADTS timing and properties come from the shared header walk.
    // Unqualified profiles retain the metadata fallback independently of playback.
    if let Some(properties) =
        aede_audio::decode::probe_adts_properties(file).map_err(|error| match error {
            symphonia::core::errors::Error::IoError(error) => TagError::Io(error),
            _ => TagError::Malformed("invalid ADTS structure"),
        })?
    {
        return adts::read(file, size, &properties);
    }

    let native = match detect(&magic) {
        Some(Container::Dsd) => dsd::read(file),
        Some(Container::Flac) => flac::read(file, size),
        Some(Container::Ogg) => ogg::read(file, size),
        Some(Container::Mp4) => mp4::read(file, size),
        Some(Container::Riff) => riff::read_wav(file, size),
        Some(Container::Aiff) => riff::read_aiff(file, size),
        Some(Container::Mp3) => mp3::read(file, size),
        Some(Container::Matroska) => matroska::read(file),
        None if aede_audio::dsd::sacd::has_signature(file)? => {
            if !allow_images {
                return Err(TagError::Malformed(
                    "nested optical images are not audio members",
                ));
            }
            dsd::read(file)
        }
        None if crate::data_image::has_signature(file)? => {
            if !allow_images {
                return Err(TagError::Malformed(
                    "nested optical images are not audio members",
                ));
            }
            let metadata = crate::data_image::inspect_from_file(file)?;
            Ok(RawTags {
                data_image: Some(metadata),
                properties: AudioProperties {
                    container: "iso".into(),
                    codec: "data-image".into(),
                    ..AudioProperties::default()
                },
                ..RawTags::default()
            })
        }
        None => Err(TagError::UnrecognizedFormat),
    };

    // A signature none of the parsers claims is not necessarily an unreadable
    // file: it may simply be one of the formats left to `lofty`. A parser that
    // recognised the file and then failed keeps its own diagnosis, which is
    // more precise than anything the fallback would say.
    let mut tags = match native {
        Err(TagError::UnrecognizedFormat) => foreign::read_from_file(file)?,
        other => other?,
    };

    // Bitrate approximated from the total size, for the formats that do not
    // announce it themselves.
    if tags.properties.bitrate_kbps.is_none() && tags.properties.codec != "dsd" {
        tags.properties.bitrate_kbps = tags
            .properties
            .duration_ms
            .and_then(|ms| bytes::bitrate_kbps(size, ms));
    }
    Ok(tags)
}

enum Container {
    Matroska,
    Dsd,
    Flac,
    Ogg,
    Mp4,
    Riff,
    Aiff,
    Mp3,
}

fn detect(magic: &[u8; 16]) -> Option<Container> {
    if magic[..4] == [0x1a, 0x45, 0xdf, 0xa3] {
        return Some(Container::Matroska);
    }
    if &magic[..4] == b"DSD " || &magic[..4] == b"FRM8" {
        return Some(Container::Dsd);
    }
    if &magic[0..4] == b"fLaC" {
        return Some(Container::Flac);
    }
    if &magic[0..4] == b"OggS" {
        return Some(Container::Ogg);
    }
    if &magic[4..8] == b"ftyp" {
        return Some(Container::Mp4);
    }
    if &magic[0..4] == b"RIFF" && &magic[8..12] == b"WAVE" {
        return Some(Container::Riff);
    }
    if &magic[0..4] == b"FORM" && (&magic[8..12] == b"AIFF" || &magic[8..12] == b"AIFC") {
        return Some(Container::Aiff);
    }
    // A leading ID3v2 tag may precede MP3 as well as FLAC; mp3::read handles
    // both cases by resynchronising after the tag.
    if &magic[0..3] == b"ID3" {
        return Some(Container::Mp3);
    }
    // An MPEG frame and an ADTS frame share the same eleven-bit sync word and
    // are told apart by the layer field, which ADTS leaves at zero — a value
    // MPEG reserves. Without this, raw AAC would be handed to the MP3 parser.
    if magic[0] == 0xFF && (magic[1] & 0xE0) == 0xE0 && (magic[1] & 0x06) != 0 {
        return Some(Container::Mp3);
    }
    None
}

fn read_magic(file: &mut std::fs::File) -> Result<[u8; 16], TagError> {
    use std::io::{Read, Seek, SeekFrom};
    let mut magic = [0u8; 16];
    let read = read_up_to(file, &mut magic)?;
    if read < 12 {
        return Err(TagError::UnrecognizedFormat);
    }
    file.seek(SeekFrom::Start(0))?;
    return Ok(magic);

    fn read_up_to(file: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut total = 0;
        while total < buf.len() {
            match file.read(&mut buf[total..])? {
                0 => break,
                n => total += n,
            }
        }
        Ok(total)
    }
}

/// Maps the field names specific to each format onto a single vocabulary.
pub fn canonical_key(key: &str) -> String {
    let lower = key.trim().to_ascii_lowercase();
    let mapped = match lower.as_str() {
        // Vorbis / FLAC
        "tracknumber" | "track" => "tracknumber",
        "totaltracks" | "tracktotal" => "tracktotal",
        "discnumber" | "disc" => "discnumber",
        "totaldiscs" | "disctotal" => "disctotal",
        "album artist" | "album_artist" | "albumartist" => "albumartist",
        "albumartistsort" | "album artist sort" => "albumartistsort",
        "artistsort" | "artist sort" => "artistsort",
        "organization" | "publisher" | "label" => "label",
        "catalognumber" | "catalog" | "catalogid" => "catalognumber",
        "originaldate" | "originalyear" | "original_year" => "originaldate",
        "releasedate" | "date" | "year" => "date",
        "unsyncedlyrics" | "unsynced lyrics" | "lyrics" => "lyrics",
        "musicbrainz_trackid" | "musicbrainz track id" => "musicbrainz_recordingid",
        "musicbrainz_releasetrackid" => "musicbrainz_trackid",
        "musicbrainz_albumid" | "musicbrainz album id" => "musicbrainz_albumid",
        "musicbrainz_artistid" | "musicbrainz artist id" => "musicbrainz_artistid",
        "musicbrainz_albumartistid" => "musicbrainz_albumartistid",
        "musicbrainz_releasegroupid" => "musicbrainz_releasegroupid",
        "musicbrainz release group id" => "musicbrainz_releasegroupid",
        "musicbrainz_workid" | "musicbrainz work id" => "musicbrainz_workid",
        "musicbrainz_labelid" | "musicbrainz label id" => "musicbrainz_labelid",
        "acoustid_id" | "acoustid id" => "acoustid_id",
        "acoustid_fingerprint" => "acoustid_fingerprint",
        "replaygain_track_gain" => "replaygain_track_gain",
        "replaygain_album_gain" => "replaygain_album_gain",
        "compilation" | "itunescompilation" => "compilation",
        "media" | "mediatype" => "media",
        "grouping" | "contentgroup" | "work" => "grouping",
        "movement name" | "movementname" => "movement",
        "movement number" | "movement no" | "movement_no" | "movement_number" => "movementnumber",
        "total movements" | "movement count" | "movement_count" => "movementtotal",
        "soloists" => "soloist",
        "mastering engineer" | "masteringengineer" | "mastering_engineer" => "mastering_engineer",
        "dj mixer" | "dj_mixer" | "djmixer" => "djmixer",
        "executive producer" | "executiveproducer" => "executive_producer",
        "co producer" | "co-producer" | "coproducer" => "co_producer",
        "mixing engineer" | "mixingengineer" => "mixing_engineer",
        "recording engineer" | "recordingengineer" => "recording_engineer",
        "assistant engineer" | "assistantengineer" => "assistant_engineer",
        "sound engineer" | "soundengineer" => "sound_engineer",
        "background vocals" | "backgroundvocals" => "background_vocals",
        "album producer" | "album_producer" | "albumproducer" => "albumproducer",
        "album engineer" | "album_engineer" | "albumengineer" => "albumengineer",
        "album mixer" | "album_mixer" | "albummixer" => "albummixer",
        "album arranger" | "album_arranger" | "albumarranger" => "albumarranger",
        "album mastering engineer" | "album_mastering_engineer" | "albummasteringengineer" => {
            "albummasteringengineer"
        }
        other => other,
    };
    mapped.to_string()
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
