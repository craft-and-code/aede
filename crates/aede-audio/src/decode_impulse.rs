//! Read a bounded WAV/FLAC filter through one retained handle, preserving its coefficients.
use super::{DecodeError, SymphoniaDecoder};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};
/// Maximum encoded IR document size, independent of a false declared frame count.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// Decode finite mono/stereo coefficients, preserving gain and leading silence.
pub fn read(path: &Path) -> Result<Arc<aede_dsp::effects::Impulse>, DecodeError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| DecodeError(e.to_string()))?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(DecodeError(
            "impulse must be a regular WAV or FLAC of at most 1 MiB".into(),
        ));
    }
    let mut file = File::open(path).map_err(|e| DecodeError(e.to_string()))?;
    let metadata = file.metadata().map_err(|e| DecodeError(e.to_string()))?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(DecodeError("impulse source changed".into()));
    }
    let mut header = [0; 12];
    file.read_exact(&mut header)
        .map_err(|e| DecodeError(e.to_string()))?;
    let flac = &header[..4] == b"fLaC";
    if !flac {
        validate_wave(&mut file, &header, metadata.len())?;
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| DecodeError(e.to_string()))?;
    let observer = file.try_clone().map_err(|e| DecodeError(e.to_string()))?;
    let mut decoder = SymphoniaDecoder::from_file(path, file)?;
    use symphonia::core::codecs::{
        CODEC_TYPE_FLAC, CODEC_TYPE_PCM_F32LE, CODEC_TYPE_PCM_F64LE, CODEC_TYPE_PCM_S16LE,
        CODEC_TYPE_PCM_S24LE, CODEC_TYPE_PCM_S32LE, CODEC_TYPE_PCM_U8,
    };
    let codec = decoder
        .format
        .tracks()
        .iter()
        .find(|t| t.id == decoder.track_id)
        .map(|t| t.codec_params.codec);
    let accepted = if flac {
        codec == Some(CODEC_TYPE_FLAC)
    } else {
        matches!(
            codec,
            Some(
                CODEC_TYPE_PCM_F32LE
                    | CODEC_TYPE_PCM_F64LE
                    | CODEC_TYPE_PCM_S16LE
                    | CODEC_TYPE_PCM_S24LE
                    | CODEC_TYPE_PCM_S32LE
                    | CODEC_TYPE_PCM_U8
            )
        )
    };
    if !accepted {
        return Err(DecodeError(
            "impulse must contain native FLAC or uncompressed WAV PCM".into(),
        ));
    }
    if !(1..=2).contains(&decoder.channels) {
        return Err(DecodeError("impulse must be mono or stereo".into()));
    }
    let mut samples = Vec::new();
    while let Some(block) = decoder.next_chunk_admitted(|| Ok(()))? {
        if samples.len() + block.len() > 65536 * decoder.channels {
            return Err(DecodeError("impulse exceeds 65536 taps per channel".into()));
        }
        samples.extend(block);
    }
    let after = observer
        .metadata()
        .map_err(|e| DecodeError(e.to_string()))?;
    if after.len() != metadata.len() || after.modified().ok() != metadata.modified().ok() {
        return Err(DecodeError("impulse source changed while reading".into()));
    }
    aede_dsp::effects::Impulse::new(decoder.sample_rate, decoder.channels, &samples)
        .map(Arc::new)
        .map_err(|e| DecodeError(e.to_string()))
}

fn validate_wave(file: &mut File, header: &[u8; 12], length: u64) -> Result<(), DecodeError> {
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err(DecodeError(
            "impulse must be a RIFF WAVE or native FLAC document".into(),
        ));
    }
    let declared = u64::from(u32::from_le_bytes(
        header[4..8]
            .try_into()
            .map_err(|_| DecodeError("invalid RIFF size".into()))?,
    )) + 8;
    if declared != length {
        return Err(DecodeError(
            "truncated or trailing impulse RIFF data".into(),
        ));
    }
    let mut offset = 12_u64;
    let mut format = false;
    let mut data = false;
    while offset < declared {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)
            .map_err(|e| DecodeError(e.to_string()))?;
        let size = u64::from(u32::from_le_bytes(
            chunk[4..]
                .try_into()
                .map_err(|_| DecodeError("invalid WAV chunk".into()))?,
        ));
        if &chunk[..4] == b"fmt " {
            if format {
                return Err(DecodeError("duplicate WAV format".into()));
            }
            format = true;
        }
        if &chunk[..4] == b"data" {
            if data || !format || size == 0 {
                return Err(DecodeError("invalid WAV impulse data".into()));
            }
            data = true;
        }
        offset = offset
            .checked_add(8 + size + (size & 1))
            .filter(|v| *v <= declared)
            .ok_or_else(|| DecodeError("truncated WAV impulse chunk".into()))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| DecodeError(e.to_string()))?;
    }
    if !format || !data {
        return Err(DecodeError("missing WAV impulse data".into()));
    }
    Ok(())
}
#[cfg(test)]
#[path = "decode_impulse_tests.rs"]
mod tests;
