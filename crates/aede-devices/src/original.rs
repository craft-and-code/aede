//! Shared policy for unchanged encoded originals, independent of Subsonic.

use aede_core::tags::AudioProperties;
pub use aede_http_range::{ByteRange, requested_range};

/// The MIME type of original audio, independent of its private filesystem path.
pub fn content_type(properties: &AudioProperties) -> &'static str {
    match suffix(properties) {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "aiff" => "audio/aiff",
        "m4a" => "audio/mp4",
        "mka" => "audio/x-matroska",
        "aac" => "audio/aac",
        "wv" => "audio/wavpack",
        _ => "application/octet-stream",
    }
}

/// A conservative filename suffix for the original encoded container.
pub fn suffix(properties: &AudioProperties) -> &'static str {
    let container = if properties.container.is_empty() {
        properties.codec.as_str()
    } else {
        properties.container.as_str()
    };
    match container {
        "flac" => "flac",
        "mp3" => "mp3",
        "ogg" => "ogg",
        "opus" => "opus",
        "wav" | "wave" => "wav",
        "aiff" | "aif" => "aiff",
        "mp4" | "m4a" | "m4b" => "m4a",
        "aac" | "adts" => "aac",
        "matroska" | "mka" | "mkv" | "webm" | "weba" => "mka",
        "wavpack" | "wv" => "wv",
        "ape" => "ape",
        "dsf" => "dsf",
        "dff" => "dff",
        _ => "bin",
    }
}

#[cfg(test)]
#[path = "original_tests.rs"]
mod tests;
