use super::super::is_enhanced_ac3;
use super::*;
use crate::decode::PcmStreamDecoder;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/ac3/",
            $name
        ))
        .as_slice()
    };
}

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Temporary(PathBuf);

impl Temporary {
    fn new(data: &[u8], extension: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "aede-ac3-{}-{}.{extension}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, data).unwrap();
        Self(path)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ac3")
}

fn read(decoder: &mut PcmStreamDecoder) -> std::result::Result<Vec<f64>, String> {
    let mut all = Vec::new();
    while let Some(chunk) = decoder.next_chunk_f64().map_err(|error| error.0)? {
        all.extend(chunk);
    }
    Ok(all)
}

/// Signal to difference ratio of one channel, in decibels.
fn agreement(expected: &[f64], actual: &[f64], channels: usize, channel: usize) -> f64 {
    let pairs = expected.iter().zip(actual).skip(channel).step_by(channels);
    let (signal, noise) = pairs.fold((0.0, 0.0), |(signal, noise), (e, a)| {
        (signal + e * e, noise + (e - a) * (e - a))
    });
    10.0 * (signal / noise).log10()
}

/// Amplitude of one frequency over a channel's settled middle part.
fn amplitude(samples: &[f64], channels: usize, channel: usize, hertz: f64) -> f64 {
    let window = samples
        .iter()
        .skip(channel)
        .step_by(channels)
        .skip(1_024)
        .take(4_096);
    let (mut sine, mut cosine, mut count) = (0.0, 0.0, 0.0);
    for (index, sample) in window.enumerate() {
        let angle = std::f64::consts::TAU * hertz * index as f64 / 48_000.0;
        sine += sample * angle.sin();
        cosine += sample * angle.cos();
        count += 1.0;
    }
    2.0 * sine.hypot(cosine) / count
}

#[test]
fn pcm_agrees_with_an_independent_decoder_in_each_container() {
    for (name, reference, mask) in [
        ("stereo.mka", fixture!("stereo.pcm"), 0x3),
        ("surround.mka", fixture!("surround.pcm"), 0x60f),
        ("enhanced.mp4", fixture!("enhanced.pcm"), 0x60f),
        ("enhanced-stereo.mka", fixture!("enhanced-stereo.pcm"), 0x3),
    ] {
        let expected: Vec<f64> = reference
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| f64::from(i16::from_le_bytes(*bytes)) / 32_768.0)
            .collect();
        let mut decoder = PcmStreamDecoder::open(&fixtures().join(name)).unwrap();
        assert_eq!(
            (decoder.sample_rate, decoder.channel_mask),
            (48_000, Some(mask))
        );
        let channels = decoder.channels;
        let actual = read(&mut decoder).unwrap();
        assert_eq!(actual.len(), expected.len(), "{name}");
        for channel in 0..channels {
            let ratio = agreement(&expected, &actual, channels, channel);
            // The noise that replaces omitted coefficients differs by design.
            assert!(ratio > 45.0, "{name} channel {channel}: {ratio:.1} dB");
        }
    }
}

#[test]
fn every_speaker_layout_keeps_its_channels_apart() {
    for (name, mask) in [
        ("mode1.mka", 0x4_u32),
        ("mode3.mka", 0x7),
        ("mode4.mka", 0x103),
        ("mode5.mka", 0x107),
        ("mode6.mka", 0x603),
        ("mode7.mka", 0x607),
    ] {
        let mut decoder = PcmStreamDecoder::open(&fixtures().join(name)).unwrap();
        assert_eq!(decoder.channel_mask, Some(mask), "{name}");
        let channels = mask.count_ones() as usize;
        assert_eq!(decoder.channels, channels, "{name}");
        let samples = read(&mut decoder).unwrap();
        for channel in 0..channels {
            for tone in 0..channels {
                let level = amplitude(&samples, channels, channel, (300 + 170 * tone) as f64);
                let expected = if tone == channel {
                    0.1 * (tone + 1) as f64
                } else {
                    0.0
                };
                assert!(
                    (level - expected).abs() < 0.02,
                    "{name} channel {channel} tone {tone}: {level:.3}"
                );
            }
        }
    }
}

#[test]
fn a_damaged_frame_stops_decoding_for_good_in_both_syntaxes() {
    for (data, extension) in [
        (fixture!("stereo.mka"), "mka"),
        (fixture!("enhanced.mp4"), "mp4"),
        (fixture!("enhanced-stereo.mka"), "mka"),
    ] {
        let frames: Vec<usize> = data
            .windows(2)
            .enumerate()
            .filter_map(|(at, word)| (word == [0x0b, 0x77]).then_some(at))
            .collect();
        // One flipped bit anywhere past the headers of the third frame.
        for offset in [60, 200, 301] {
            let mut damaged = data.to_vec();
            damaged[frames[2] + offset] ^= 0x10;
            let file = Temporary::new(&damaged, extension);
            let mut decoder = PcmStreamDecoder::open(&file.0).unwrap();
            assert!(read(&mut decoder).is_err(), "{extension} offset {offset}");
            assert!(decoder.next_chunk_f64().is_err(), "failure must be final");
        }
    }
}

#[test]
fn decoding_twice_gives_identical_samples() {
    let path = fixtures().join("surround.mka");
    let decode = || read(&mut PcmStreamDecoder::open(&path).unwrap()).unwrap();
    assert!(decode() == decode());
}

#[test]
fn an_mp4_edit_selects_its_exact_samples_or_is_refused() {
    let data = fixture!("enhanced.mp4");
    let list = data.windows(4).position(|word| word == b"elst").unwrap();
    let edited = |length: u32, start: u32| {
        let mut data = data.to_vec();
        data[list + 12..list + 16].copy_from_slice(&length.to_be_bytes());
        data[list + 16..list + 20].copy_from_slice(&start.to_be_bytes());
        let file = Temporary::new(&data, "mp4");
        PcmStreamDecoder::open(&file.0)
            .map_err(|error| error.0)
            .and_then(|mut decoder| read(&mut decoder))
    };
    // The encoder's own edit: everything after its 256-sample delay.
    let whole = edited(6_144, 256).unwrap();
    assert_eq!(whole.len(), 6_144 * 6);
    assert!(edited(2_400, 256).unwrap() == whole[..2_400 * 6]);
    assert!(edited(2_400, 2_000).unwrap() == whole[1_744 * 6..4_144 * 6]);
    assert!(
        edited(2_400, u32::MAX).is_err(),
        "an empty edit has no start"
    );
}

#[test]
fn matroska_padding_inside_the_track_is_refused() {
    use crate::decode::matroska::{Block, Layout};
    let trim = |padding: &[i64], delay| {
        let block = |&padding| Block {
            offset: 0,
            length: 1,
            padding,
        };
        let mut layout = Layout::default();
        layout.delays.insert(1, delay);
        layout.blocks.insert(1, padding.iter().map(block).collect());
        layout.ac3_trim(1).unwrap()
    };
    assert_eq!(trim(&[0, 0], 0), Trim::None);
    let window = |trim| timeline::Window::new(trim, 1_536, 48_000);
    let edges = window(trim(&[0, 0, 1_000_000], 5_333_333))
        .unwrap()
        .unwrap();
    assert_eq!((edges.start, edges.end), (256, 3 * 1_536 - 48));
    assert!(window(trim(&[0, 1_000_000, 0], 0)).is_err());
    assert!(window(trim(&[0, 0, -1_000_000], 0)).is_err());
}

#[test]
fn separate_mono_programmes_are_not_presented_as_stereo() {
    assert!(layout(0, false).is_none());
}

#[test]
fn the_first_frame_tells_the_two_syntaxes_apart() {
    for (name, enhanced) in [("stereo.mka", false), ("enhanced.mp4", true)] {
        let probed = crate::decode::probe_file(
            fs::File::open(fixtures().join(name)).unwrap(),
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        assert_eq!(is_enhanced_ac3(&probed.params), enhanced, "{name}");
    }
}
