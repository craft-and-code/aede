//! Complete original integer PCM identities, independent of tags, DSP and device output.
use crate::{format::IntegerPcmFormat, integer::IntegerFileDecoder, integrity::TransportDigest};
use std::path::Path;

/// A complete ordered source PCM observation, not a perceptual match or disc certificate.
#[derive(Clone, Debug)]
pub struct PcmIdentity {
    /// Original rate, valid precision and canonical channel association.
    pub format: IntegerPcmFormat,
    /// Complete frame count, including leading/trailing silence.
    pub frames: u64,
    /// SHA-256 of unscaled source integers in interleaved little-endian i32 containers.
    pub sha256: String,
}
/// No partial or unsupported decode may publish an exact PCM identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The original integer decoder cannot admit this format.
    Unsupported,
    /// Work was explicitly retired before complete coverage.
    Cancelled,
    /// Source decoding failed; no exact identity was published.
    Decode,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "unsupported original integer source",
            Self::Cancelled => "PCM inspection cancelled",
            Self::Decode => "original PCM decoding failed",
        })
    }
}
impl std::error::Error for Error {}
/// Read through the existing source-depth decoder. Successful EOF is required, without playback.
pub fn inspect(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<PcmIdentity, Error> {
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let map = |e| match e {
        crate::integer::Error::UnsupportedIntegerSource(_)
        | crate::integer::Error::InvalidFormat => Error::Unsupported,
        _ => Error::Decode,
    };
    let mut decoder = IntegerFileDecoder::open(path).map_err(map)?;
    let format = decoder.format();
    let channels = usize::from(format.channels());
    let mut digest = TransportDigest::new(0, channels * 4).map_err(|_| Error::Decode)?;
    let mut samples = vec![0; 4096 * channels];
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    loop {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let frames = decoder.read_frames(&mut samples).map_err(map)?;
        if frames == 0 {
            break;
        }
        bytes.clear();
        for sample in &samples[..frames * channels] {
            bytes.extend(sample.to_le_bytes());
        }
        digest.push(0, &bytes).map_err(|_| Error::Decode)?;
    }
    if cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(PcmIdentity {
        format,
        frames: digest.frames(),
        sha256: digest.digest(),
    })
}

#[cfg(test)]
#[path = "integrity_pcm_tests.rs"]
mod tests;
