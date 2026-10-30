use std::path::{Path, PathBuf};

use super::FileDecoder;

use crate::vorbis_test_fixtures as fixtures;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/playback_fixtures")
        .join(name)
}

fn decode(path: &Path, buffer_frames: usize) -> Vec<f32> {
    let mut decoder = FileDecoder::open(path).expect("Vorbis fixture opens");
    let channels = usize::from(decoder.channels());
    let mut buffer = vec![0.0; buffer_frames * channels];
    let mut samples = Vec::new();
    loop {
        let frames = decoder.read_frames(&mut buffer).expect("Vorbis decodes");
        if frames == 0 {
            break;
        }
        samples.extend_from_slice(&buffer[..frames * channels]);
    }
    assert_eq!(decoder.read_frames(&mut buffer).expect("stable EOF"), 0);
    samples
}

#[test]
fn vorbis_single_page_and_multiple_page_streams_keep_exact_playable_frames() {
    for (name, channels, expected_frames) in [
        ("vorbis-mono-101.ogg", 1, 101),
        ("vorbis-stereo-3200.ogg", 2, 3_200),
        ("vorbis-stereo-10001.ogg", 2, 10_001),
        ("vorbis-stereo-300013.ogg", 2, 300_013),
    ] {
        let path = fixture(name);
        let decoder = FileDecoder::open(&path).expect("fixture format");
        assert_eq!(decoder.sample_rate(), 48_000);
        assert_eq!(usize::from(decoder.channels()), channels);
        let samples = decode(&path, 127);
        assert_eq!(samples.len(), expected_frames * channels, "{name}");
        assert!(samples.iter().all(|sample| sample.is_finite()), "{name}");
    }
}

#[test]
fn vorbis_end_trimming_is_independent_of_caller_buffer_size() {
    for name in ["vorbis-mono-101.ogg", "vorbis-stereo-10001.ogg"] {
        let path = fixture(name);
        assert_eq!(decode(&path, 1), decode(&path, 4_096), "{name}");
    }
}

#[test]
fn vorbis_start_and_end_samples_match_the_independent_xiph_reference() {
    let reference = crate::json::parse(include_str!(
        "../../tests/playback_fixtures/vorbis-reference.json"
    ))
    .expect("checked-in Xiph reference");
    for case in reference
        .get("fixtures")
        .and_then(crate::json::Json::as_arr)
        .expect("reference cases")
    {
        let name = case
            .get("filename")
            .and_then(crate::json::Json::as_str)
            .expect("fixture filename");
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(case.field_str("directory").expect("fixture directory"))
            .join(name);
        assert_xiph_reference(&path, name, case);
    }
    let cropped = fixtures::TempVorbis::new(&fixtures::repaged(-100));
    let case = reference
        .get("derived_cases")
        .and_then(crate::json::Json::as_arr)
        .expect("derived reference cases")
        .first()
        .expect("cropped reference");
    assert_xiph_reference(cropped.path(), "cropped-start-100", case);
}

fn assert_xiph_reference(path: &Path, name: &str, case: &crate::json::Json) {
    let decoder = FileDecoder::open(path).expect("reference fixture format");
    assert_eq!(
        u64::from(decoder.sample_rate()),
        case.field_u64("sample_rate").expect("rate")
    );
    let channels = decoder.channels();
    assert_eq!(
        u64::from(channels),
        case.field_u64("channels").expect("channels")
    );
    let actual = decode(path, 127);
    assert_eq!(
        actual.len() / usize::from(channels),
        case.field_u64("frames").expect("frames") as usize
    );
    for (key, tail) in [("first_16_frames", false), ("last_16_frames", true)] {
        let expected = case
            .get(key)
            .and_then(crate::json::Json::as_arr)
            .expect("reference samples");
        assert_eq!(expected.len(), usize::from(channels) * 16);
        let offset = if tail {
            actual.len() - expected.len()
        } else {
            0
        };
        for (index, expected) in expected.iter().enumerate() {
            let expected = expected.as_f64().expect("finite reference PCM");
            let error = (f64::from(actual[offset + index]) - expected).abs();
            assert!(error <= 2e-6, "{name} {key} sample {index}: error {error}");
        }
    }
}

#[test]
fn vorbis_prefix_crop_discards_the_beginning_instead_of_the_ending() {
    let normal = fixtures::TempVorbis::new(&fixtures::repaged(0));
    let cropped = fixtures::TempVorbis::new(&fixtures::repaged(-100));
    let reference = decode(normal.path(), 127);
    let actual = decode(cropped.path(), 1);
    assert_eq!(reference.len(), 44_100);
    assert_eq!(actual, reference[100..]);
}

#[test]
fn vorbis_positive_granule_origin_does_not_add_silence_or_remove_samples() {
    let normal = fixtures::TempVorbis::new(&fixtures::repaged(0));
    let shifted = fixtures::TempVorbis::new(&fixtures::repaged(10_000));
    assert_eq!(decode(normal.path(), 4096), decode(shifted.path(), 127));
}

#[test]
fn vorbis_without_a_known_final_granule_is_an_error() {
    for (granule, eos) in [(44_100, false), (u64::MAX, true), (0, true)] {
        let file = fixtures::TempVorbis::new(&fixtures::final_page(granule, eos));
        assert!(
            FileDecoder::open(file.path()).is_err(),
            "granule={granule}, eos={eos}"
        );
    }
}

#[test]
fn vorbis_rejects_a_chain_that_reuses_the_same_logical_serial() {
    let source = fixtures::original();
    let file = fixtures::TempVorbis::new(&[source.as_slice(), source.as_slice()].concat());
    assert!(FileDecoder::open(file.path()).is_err());
}

#[test]
fn vorbis_does_not_silently_discard_more_than_the_last_packets_tail() {
    let file = fixtures::TempVorbis::new(&fixtures::final_page(1_000, true));
    assert_decode_error(file.path());
}

#[test]
fn vorbis_rejects_a_truncated_initial_audio_page_or_a_corrupt_header_checksum() {
    let mut source = fixtures::original();
    source.truncate(source.len() - 25);
    let truncated = fixtures::TempVorbis::new(&source);
    assert!(FileDecoder::open(truncated.path()).is_err());
    let mut source = fixtures::original();
    source[22] ^= 1;
    let corrupt = fixtures::TempVorbis::new(&source);
    assert!(FileDecoder::open(corrupt.path()).is_err());
}

#[test]
fn seeking_does_not_hide_a_malformed_vorbis_tail_as_clamped_eof() {
    let file = fixtures::TempVorbis::new(&fixtures::final_page(1_000, true));
    let mut decoder = FileDecoder::open(file.path()).expect("header has a known granule");
    assert!(matches!(
        decoder.skip_frames(u64::MAX, || false),
        Err(super::Error::Decode(_))
    ));
}

fn assert_decode_error(path: &Path) {
    let mut decoder = FileDecoder::open(path).expect("header has a known granule");
    let mut buffer = vec![0.0; usize::from(decoder.channels()) * 127];
    loop {
        match decoder.read_frames(&mut buffer) {
            Err(_) => break,
            Ok(0) => panic!("invalid Vorbis stream must not become successful EOF"),
            Ok(_) => {}
        }
    }
}

#[test]
fn sequential_vorbis_links_preserve_each_links_pcm_and_relative_seek() {
    let first = std::fs::read(fixture("vorbis-stereo-3200.ogg")).unwrap();
    let second = fixtures::serial(
        &std::fs::read(fixture("vorbis-stereo-10001.ogg")).unwrap(),
        0x12345678,
    );
    let chain = fixtures::TempVorbis::new(&[first, second].concat());
    let expected = [
        decode(&fixture("vorbis-stereo-3200.ogg"), 127),
        decode(&fixture("vorbis-stereo-10001.ogg"), 127),
    ]
    .concat();
    assert_eq!(decode(chain.path(), 19), expected);
    let mut decoder = FileDecoder::open(chain.path()).unwrap();
    assert_eq!(decoder.skip_frames(3300, || false).unwrap().frames, 3300);
    let mut block = vec![0.; 74];
    assert_eq!(decoder.read_frames(&mut block).unwrap(), 37);
    assert_eq!(block, expected[6600..6674]);
    let tags = crate::tags::read(chain.path()).unwrap();
    assert_eq!(tags.properties.duration_ms, Some(13201 * 1000 / 48000));
}

#[test]
fn vorbis_chain_refuses_layout_changes_truncated_links_and_unvalidated_trailing_pages() {
    let first = std::fs::read(fixture("vorbis-stereo-3200.ogg")).unwrap();
    let second = fixtures::serial(
        &std::fs::read(fixture("vorbis-stereo-10001.ogg")).unwrap(),
        0x23456789,
    );
    let mono = fixtures::serial(
        &std::fs::read(fixture("vorbis-mono-101.ogg")).unwrap(),
        0x23456789,
    );
    let mut corrupted = second.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 1;
    for invalid in [
        mono,
        second[..second.len() - 1].to_vec(),
        corrupted,
        b"unframed trailing bytes".to_vec(),
    ] {
        let file = fixtures::TempVorbis::new(&[first.as_slice(), invalid.as_slice()].concat());
        assert!(FileDecoder::open(file.path()).is_err());
    }
    let valid = fixtures::TempVorbis::new(&[first.as_slice(), second.as_slice()].concat());
    let mut shared = aede_audio::decode::PcmStreamDecoder::open_for_playback(valid.path()).unwrap();
    let mut samples = Vec::new();
    while let Some(block) = shared.next_chunk().unwrap() {
        samples.extend(block)
    }
    assert_eq!(samples.len(), 13201 * 2);
    let mut retired =
        aede_audio::decode::PcmStreamDecoder::open_for_playback(valid.path()).unwrap();
    assert!(
        retired
            .next_chunk_admitted(|| Err(aede_audio::decode::DecodeError("cancelled".into())))
            .is_err()
    );
    assert!(retired.next_chunk().is_err());
}
