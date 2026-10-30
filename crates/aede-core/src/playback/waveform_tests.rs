use super::*;
use crate::playback::temporary_source::TemporarySource;
fn source(path: &Path) -> Vec<u8> {
    let frames = 1024u32;
    let bytes = frames * 2 * 4;
    let mut wave = Vec::new();
    wave.extend(b"RIFF");
    wave.extend((36 + bytes).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(3u16.to_le_bytes());
    wave.extend(2u16.to_le_bytes());
    wave.extend(48000u32.to_le_bytes());
    wave.extend((48000u32 * 8).to_le_bytes());
    wave.extend(8u16.to_le_bytes());
    wave.extend(32u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(bytes.to_le_bytes());
    for _ in 0..frames {
        wave.extend(1.25f32.to_le_bytes());
        wave.extend((-0.25f32).to_le_bytes());
    }
    std::fs::write(path, &wave).unwrap();
    wave
}
#[test]
fn waveform_projection_keeps_existing_bounds_without_rewriting_the_source() {
    let source_file = TemporarySource::wav(&[]);
    let path = source_file.path().to_path_buf();
    let original = source(&path);
    let wave = decode(&path, Duration::from_secs(5)).unwrap();
    assert_eq!(wave.duration_ms, 21);
    assert_eq!(wave.sample_rate, 48000);
    assert_eq!(wave.bucket_frames, 256);
    assert_eq!(wave.peaks, vec![1.; 4]);
    assert_eq!(std::fs::read(path).unwrap(), original);
}
#[test]
fn expired_waveform_budget_never_publishes_a_partial_envelope() {
    let source_file = TemporarySource::wav(&[]);
    let path = source_file.path().to_path_buf();
    let original = source(&path);
    assert!(decode(&path, Duration::ZERO).is_err());
    assert_eq!(std::fs::read(path).unwrap(), original);
}
