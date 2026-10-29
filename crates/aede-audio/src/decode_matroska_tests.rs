use super::*;
use crate::{decode::PcmStreamDecoder, test_support::Wave};

#[path = "decode_matroska_test_fixtures.rs"]
mod fixtures;

#[test]
fn selected_track_content_transforms_are_refused_before_pcm() {
    let original = include_bytes!("../tests/fixtures/format-parity/stereo-pcm8.mka");
    let bytes = fixtures::rewritten(original, &mut |kind, mut body| {
        if kind == 0xae {
            body.extend(fixtures::header_stripping());
        }
        (kind, body)
    });
    let source = Wave::new(&[], 1);
    std::fs::write(&source.0, &bytes).unwrap();
    assert!(PcmStreamDecoder::open(&source.0).is_err());
    assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
}

#[test]
fn selected_track_codec_state_changes_are_refused_before_pcm() {
    let original = include_bytes!("../tests/fixtures/format-parity/stereo-opus.webm");
    let head = original.windows(8).position(|b| b == b"OpusHead").unwrap();
    let mut state = original[head..head + 19].to_vec();
    state[16..18].copy_from_slice(&256_i16.to_le_bytes()); // New +1 dB output gain.
    let mut changed = false;
    let bytes = fixtures::rewritten(original, &mut |kind, body| {
        if kind == 0xa3 && !changed {
            changed = true;
            let mut group = fixtures::element(0xa1, &body);
            group.extend(fixtures::element(0xa4, &state));
            (0xa0, group)
        } else {
            (kind, body)
        }
    });
    assert!(changed);
    let source = Wave::new(&[], 1);
    std::fs::write(&source.0, &bytes).unwrap();
    assert!(PcmStreamDecoder::open(&source.0).is_err());
    assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
}

#[test]
fn unselected_video_transforms_and_codec_state_do_not_reject_audio() {
    let original = include_bytes!("../tests/fixtures/format-parity/stereo-pcm8.mka");
    let bytes = fixtures::rewritten(original, &mut |kind, mut body| {
        if kind == 0x1654ae6b {
            body.extend(fixtures::extra_video_track());
        } else if kind == 0x1f43b675 {
            let mut group = fixtures::element(0xa1, &[0x82, 0, 0, 0, 0]);
            group.extend(fixtures::element(0xa4, &[0]));
            body.extend(fixtures::element(0xa0, &group));
        }
        (kind, body)
    });
    let source = Wave::new(&[], 1);
    std::fs::write(&source.0, &bytes).unwrap();
    let mut decoder = PcmStreamDecoder::open(&source.0).unwrap();
    let mut actual = Vec::new();
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        actual.extend(chunk);
    }
    let reference = include_bytes!("../tests/fixtures/format-parity/stereo-pcm8.mka.f32");
    assert_eq!(actual.len() * 4, reference.len());
    for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
        assert_eq!(*a, f32::from_le_bytes(*b));
    }
    assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
}

#[test]
fn opus_leading_block_padding_is_additional_to_codec_pre_skip() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    let mut decoder = PcmStreamDecoder::open(&root.join("stereo-opus-start-crop.webm")).unwrap();
    let expected = std::fs::read(root.join("stereo-opus-start-crop.webm.f32")).unwrap();
    let mut actual = Vec::new();
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        actual.extend(chunk);
    }
    assert_eq!(actual.len() * 4, expected.len());
    for (a, b) in actual.iter().zip(expected.as_chunks::<4>().0.iter()) {
        assert!((a - f32::from_le_bytes(*b)).abs() < 0.0002);
    }
}

#[test]
fn unqualified_matroska_delay_and_leading_crops_are_refused() {
    use symphonia::core::{
        formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
    };
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for name in ["stereo-flac.mka", "stereo-vorbis.mka"] {
        for padding in [None, Some(-1_000_000)] {
            let mut file = File::open(root.join(name)).unwrap();
            let mut layout = validate(&mut file, 0).unwrap().unwrap();
            let format = crate::decode::source::probe()
                .format(
                    &Hint::new(),
                    MediaSourceStream::new(Box::new(file.try_clone().unwrap()), Default::default()),
                    &FormatOptions::default(),
                    &MetadataOptions::default(),
                )
                .unwrap()
                .format;
            let track = format.default_track().unwrap();
            let id = track.id;
            let params = crate::decode::codec_parameters(&track.codec_params).unwrap();
            if let Some(padding) = padding {
                layout.blocks.get_mut(&id).unwrap()[0].padding = padding;
            } else {
                layout.delays.insert(id, 1_000_000);
            }
            assert!(
                crate::decode::matroska_packets::configure(format, &mut file, layout, id, params)
                    .is_err(),
                "{name} {padding:?}"
            );
        }
    }
}

#[test]
fn vorbis_matroska_roles_and_samples_follow_the_identification_header() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    for (channels, mask) in [(3, 0x7), (4, 0x33), (8, 0x63f)] {
        let path = root.join(format!("vorbis-{channels}.mka"));
        let mut decoder = PcmStreamDecoder::open(&path).unwrap();
        assert_eq!(decoder.channels, channels);
        assert_eq!(decoder.channel_mask, Some(mask));
        let reference = std::fs::read(path.with_extension("mka.f32")).unwrap();
        let mut actual = Vec::new();
        while let Some(chunk) = decoder.next_chunk().unwrap() {
            actual.extend(chunk);
        }
        assert_eq!(actual.len() * 4, reference.len());
        let maximum = actual
            .iter()
            .zip(reference.as_chunks::<4>().0.iter())
            .map(|(a, b)| {
                let expected = f32::from_le_bytes(*b);
                (a - expected).abs()
            })
            .fold(0.0f32, f32::max);
        assert!(maximum < 0.000002, "{channels} speakers: {maximum}");
    }
}

#[test]
fn structural_truncation_is_refused_before_pcm_and_never_changes_the_source() {
    let original = include_bytes!("../tests/fixtures/format-parity/stereo-opus.webm");
    for end in [4, 15, original.len() - 1, original.len() - 100] {
        let file = Wave::new(&[], 1);
        std::fs::write(&file.0, &original[..end]).unwrap();
        assert!(PcmStreamDecoder::open(&file.0).is_err(), "{end}");
        assert_eq!(std::fs::read(&file.0).unwrap(), &original[..end]);
    }
}
#[test]
fn unknown_sized_sibling_clusters_are_boundaries_without_recursive_nesting() {
    // Small structural EBML stream; codec qualification uses real encoded media.
    let file = Wave::new(&[], 1);
    let mut bytes = vec![0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0xff];
    for _ in 0..32 {
        bytes.extend([0x1f, 0x43, 0xb6, 0x75, 0xff, 0xe7, 0x81, 0]);
    }
    std::fs::write(&file.0, &bytes).unwrap();
    let mut input = File::open(&file.0).unwrap();
    assert!(validate(&mut input, 0).unwrap().is_some());
    assert_eq!(input.stream_position().unwrap(), 0);
}

#[test]
fn opus_fully_discarded_final_packet_keeps_the_playable_prefix_and_clean_eof() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-parity");
    let path = root.join("stereo-opus-full-tail.webm");
    let original = std::fs::read(&path).unwrap();
    let reference = std::fs::read(root.join("stereo-opus-full-tail.webm.f32")).unwrap();
    assert_eq!(reference.len(), 9288 * 2 * 4);
    let mut decoder = PcmStreamDecoder::open(&path).unwrap();
    let mut actual = Vec::new();
    while let Some(chunk) = decoder.next_chunk().unwrap() {
        actual.extend(chunk);
    }
    assert!(decoder.next_chunk().unwrap().is_none());
    assert_eq!(actual.len() * 4, reference.len());
    for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
        assert!((a - f32::from_le_bytes(*b)).abs() < 0.0002);
    }
    assert_eq!(std::fs::read(path).unwrap(), original);
}
