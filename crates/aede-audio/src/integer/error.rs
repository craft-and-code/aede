//! Catalogue-independent exact-reader errors and evidence.
use std::fmt;
/// A source or buffer cannot satisfy original integer decoding.
#[derive(Debug)]
pub enum Error {
    /// Source I/O, codec or framing failure.
    Decode(String),
    /// Unsupported or inconsistent PCM geometry.
    InvalidFormat,
    /// Empty or non-frame-aligned destination.
    InvalidBuffer,
    /// Truncated source frame.
    IncompleteFrame,
    /// Unknown source speaker association.
    ChannelLayout(String),
    /// Explicit seek cancellation.
    SeekCancelled,
    /// Complete PCM disagrees with original FLAC MD5.
    FlacMd5Mismatch,
    /// A source outside the explicitly admitted integer profile.
    UnsupportedIntegerSource(&'static str),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(s) => write!(f, "audio decode failed: {s}"),
            Self::InvalidFormat => f.write_str("audio file has an invalid PCM format"),
            Self::InvalidBuffer => f.write_str("output buffer must hold complete PCM frames"),
            Self::IncompleteFrame => f.write_str("decoded packet has an incomplete PCM frame"),
            Self::ChannelLayout(s) => write!(f, "cannot identify channel positions: {s}"),
            Self::SeekCancelled => f.write_str("audio seek was cancelled"),
            Self::FlacMd5Mismatch => {
                f.write_str("decoded FLAC audio does not match its STREAMINFO MD5")
            }
            Self::UnsupportedIntegerSource(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Error {}
/// FLAC source PCM verification for this progressive decoding pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlacMd5Status {
    /// No nonzero reference signature.
    NoSignature,
    /// Whole-source verification has not completed (also retained after a direct suffix seek).
    Pending,
    /// Complete original PCM matches its signature.
    Verified,
    /// Complete original PCM disagrees with its signature.
    Mismatch,
}
/// Checked source frames discarded by a progressive seek.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeekResult {
    /// Complete discarded frames.
    pub frames: u64,
    /// Source ended before the requested position.
    pub reached_eof: bool,
}
