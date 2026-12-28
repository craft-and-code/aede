use super::*;
use crate::playback::temporary_source::TemporarySource;
fn source(path: &Path) -> Vec<u8> {
    source_at(path, 48000, 1024)
}
fn source_at(path: &Path, rate: u32, frames: u32) -> Vec<u8> {
    write_float_source(
        path,
        rate,
        std::iter::repeat_n([1.25, -0.25], frames as usize),
    )
}
fn write_float_source(
    path: &Path,
    rate: u32,
    frames: impl ExactSizeIterator<Item = [f64; 2]>,
) -> Vec<u8> {
    let bytes = u32::try_from(frames.len() * 2 * 8).unwrap();
    let mut wave = Vec::new();
    wave.extend(b"RIFF");
    wave.extend((36 + bytes).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(3u16.to_le_bytes());
    wave.extend(2u16.to_le_bytes());
    wave.extend(rate.to_le_bytes());
    wave.extend((rate * 16).to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    wave.extend(64u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(bytes.to_le_bytes());
    wave.extend(frames.flatten().flat_map(f64::to_le_bytes));
    std::fs::write(path, &wave).unwrap();
    wave
}
#[test]
fn finite_float64_overs_saturate_only_their_display_buckets() {
    let source_file = TemporarySource::wav(&[]);
    let path = source_file.path();
    let wide = f64::from(f32::MAX) * 2.;
    let mut frames = [[0.25, -0.5]; 513];
    frames[..256].fill([wide, -0.25]);
    frames[256..512].fill([0.25, -wide]);
    let original = write_float_source(path, 48_000, frames.into_iter());
    let waveform = decode(path, Duration::from_secs(5)).unwrap();
    assert_eq!(waveform.duration_ms, 10);
    assert_eq!(waveform.bucket_frames, 256);
    assert_eq!(waveform.peaks, [1., 1., 0.5]);
    assert_eq!(std::fs::read(path).unwrap(), original);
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

#[test]
fn the_final_pcm_packet_cannot_cross_the_one_day_waveform_limit() {
    // A one-Hz PCM clock makes the real 24-hour boundary cheap to exercise.
    let source_file = TemporarySource::wav(&[]);
    let path = source_file.path();
    source_at(path, 1, 86400);
    assert_eq!(
        decode(path, Duration::from_secs(5)).unwrap().duration_ms,
        86400000
    );
    let original = source_at(path, 1, 86401);
    assert!(decode(path, Duration::from_secs(5)).is_err());
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn a_source_too_slow_for_its_budget_is_abandoned_after_a_short_trial() {
    let seconds = Duration::from_secs;
    let (minute, concert) = (seconds(60), 9_000_000);
    // Seventy times real time finishes a song but not a two-and-a-half-hour concert.
    assert!(within_reach(seconds(3), minute, 210_000, 300_000));
    assert!(!within_reach(seconds(3), minute, 210_000, concert));
    assert!(
        within_reach(seconds(2), minute, 0, concert),
        "no verdict before the trial"
    );
    assert!(
        !within_reach(seconds(4), minute, 0, 1),
        "a stalled source is not in reach"
    );
}
