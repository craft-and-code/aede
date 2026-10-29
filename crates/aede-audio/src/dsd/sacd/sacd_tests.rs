use super::super::{Decoder, Profile, RawSource};
use super::*;
fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sacd")
        .join(name)
}
fn drain(source: &mut RawSource) -> Vec<u8> {
    let mut bytes = Vec::new();
    while let Some(block) = source.next_chunk(|| Ok(())).unwrap() {
        bytes.extend(block.bytes);
    }
    bytes
}
#[test]
fn native_raw_and_dst_images_retain_metadata_bits_tracks_and_shared_sector_boundaries() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dst");
    for name in [
        "raw-stereo.iso",
        "raw-stereo-16.iso",
        "dst-stereo.iso",
        "dual-area.iso",
    ] {
        let path = fixture(name);
        let image = Image::open(&path).unwrap();
        assert_eq!(image.title.as_deref(), Some("Generated SACD fixture"));
        assert_eq!(image.artist.as_deref(), Some("Generated artist"));
        for (area_index, area) in image.areas.iter().enumerate() {
            let source = if area.channels == 2 {
                "stereo64.dsd"
            } else {
                "surround6-64.dsd"
            };
            let raw: Vec<u8> = std::fs::read(root.join(source))
                .unwrap()
                .into_iter()
                .map(u8::reverse_bits)
                .collect();
            let expected = raw.repeat(2);
            let frame_bytes = 4704 * area.channels;
            assert_eq!(area.tracks.len(), 2);
            for (track_index, track) in area.tracks.iter().enumerate() {
                assert_eq!(
                    track.title,
                    Some(format!("Generated track {}", track_index + 1))
                );
                let mut source =
                    RawSource::from_sacd_track(File::open(&path).unwrap(), area_index, track_index)
                        .unwrap();
                let start = (track.start_frame - 150) as usize * frame_bytes;
                let end = start + track.frames as usize * frame_bytes;
                assert_eq!(
                    drain(&mut source),
                    expected[start..end],
                    "{name}, track {track_index}"
                );
                for offset in [0, 17, 4703, 4704, track.frames as usize * 4704] {
                    source.seek(offset as u64 * 8).unwrap();
                    assert_eq!(
                        drain(&mut source),
                        expected[start + offset * area.channels..end]
                    );
                }
            }
        }
        let mut source = RawSource::open(&path).unwrap();
        assert_eq!(source.info().container, "SACD");
        assert_eq!(source.info().samples, FRAME_SAMPLES * 6);
        let expected: Vec<u8> = std::fs::read(root.join("stereo64.dsd"))
            .unwrap()
            .into_iter()
            .map(u8::reverse_bits)
            .collect::<Vec<_>>()
            .repeat(2);
        assert_eq!(drain(&mut source), expected);
    }
}
#[test]
fn source_pcm_profiles_match_between_native_iso_and_dff_without_extraction() {
    for profile in [Profile::Measurement, Profile::Listening] {
        let decode = |name: &str| {
            let mut d = Decoder::open(&fixture(name), profile).unwrap();
            let mut pcm = Vec::new();
            while let Some(block) = d.next_chunk(|| Ok(())).unwrap() {
                pcm.extend(block);
            }
            pcm
        };
        assert_eq!(decode("raw-stereo.iso"), decode("dst-stereo.iso"));
    }
}

#[test]
fn shared_native_pcm_track_selection_keeps_source_duration_and_named_speakers() {
    use crate::decode::PcmStreamDecoder;
    let path = fixture("dual-area.iso");
    for profile in [Profile::Listening, Profile::Measurement] {
        for (area, channels, mask) in [(0, 2, 3), (1, 6, 0x60f)] {
            for (track, frames) in [(0, 2), (1, 4)] {
                let mut stream =
                    PcmStreamDecoder::open_sacd_track(&path, area, track, profile).unwrap();
                assert_eq!(
                    (stream.channels, stream.channel_mask),
                    (channels, Some(mask))
                );
                let mut count = 0;
                while let Some(block) = stream.next_chunk().unwrap() {
                    assert!(block.iter().all(|v| v.is_finite()));
                    count += block.len() / channels;
                }
                assert_eq!(
                    count,
                    frames
                        * if profile == Profile::Listening {
                            1176
                        } else {
                            4704
                        }
                );
            }
        }
    }
    for open in [PcmStreamDecoder::open, PcmStreamDecoder::open_for_playback] {
        let mut source = open(&path).unwrap();
        let mut count = 0;
        while let Some(block) = source.next_chunk().unwrap() {
            count += block.len() / source.channels;
        }
        assert_eq!(
            count,
            6 * if source.sample_rate == 88_200 {
                1176
            } else {
                4704
            }
        );
    }
    assert!(PcmStreamDecoder::open_sacd_track(&path, 2, 0, Profile::Listening).is_err());
    assert!(PcmStreamDecoder::open_sacd_track(&path, 0, 2, Profile::Listening).is_err());
}
#[test]
fn image_structure_failure_cancellation_and_late_truncation_remain_errors() {
    use super::super::test_fixtures::source;
    let original = std::fs::read(fixture("raw-stereo.iso")).unwrap();
    for (at, value) in [
        (510 * 2048, b'X'),
        (550 * 2048 + 69, 0),
        (550 * 2048 + 20, 0),
    ] {
        let mut bytes = original.clone();
        bytes[at] = value;
        let temp = source(&bytes);
        assert!(Image::open(&temp.0).is_err());
    }
    let temp = source(&original);
    let mut file = File::open(&temp.0).unwrap();
    file.seek(SeekFrom::Start(37)).unwrap();
    assert!(has_signature(&mut file).unwrap());
    assert_eq!(file.stream_position().unwrap(), 37);
    let mut raw = RawSource::open(&temp.0).unwrap();
    assert!(
        raw.next_chunk(|| Err(DsdError("cancelled".into())))
            .is_err()
    );
    assert!(raw.next_chunk(|| Ok(())).is_err());
    assert!(raw.seek(0).is_err());
    let mut raw = RawSource::open(&temp.0).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&temp.0)
        .unwrap()
        .set_len(701 * 2048)
        .unwrap();
    assert!(raw.next_chunk(|| Ok(())).is_err());
    assert!(raw.next_chunk(|| Ok(())).is_err());
}

#[test]
fn a_multichannel_only_image_selects_its_named_programme_without_stereo_duplication() {
    let mut bytes = std::fs::read(fixture("dual-area.iso")).unwrap();
    let master = &mut bytes[510 * 2048..511 * 2048];
    let area = master[72..80].to_vec();
    master[64..72].copy_from_slice(&area);
    master[72..80].fill(0);
    let temp = super::super::test_fixtures::source(&bytes);
    let image = Image::open(&temp.0).unwrap();
    assert_eq!(image.areas.len(), 1);
    let mut reader = RawSource::open(&temp.0).unwrap();
    assert_eq!(
        (reader.info().channels, reader.info().channel_mask),
        (6, 0x60f)
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dst/surround6-64.dsd");
    let expected: Vec<_> = std::fs::read(root)
        .unwrap()
        .into_iter()
        .map(u8::reverse_bits)
        .collect::<Vec<_>>()
        .repeat(2);
    assert_eq!(drain(&mut reader), expected);
}

#[test]
fn auxiliary_toc_payload_is_not_reinterpreted_as_another_track_list() {
    let original = std::fs::read(fixture("raw-stereo.iso")).unwrap();
    let mut bytes = original.clone();
    bytes[555 * 2048..555 * 2048 + 8].copy_from_slice(b"SACDTRL1");
    let temp = super::super::test_fixtures::source(&bytes);
    assert!(
        Image::open(&temp.0).is_ok(),
        "the second ISRC sector is opaque auxiliary payload"
    );
    let mut bytes = original;
    bytes[510 * 2048 + 84..510 * 2048 + 86].copy_from_slice(&5u16.to_be_bytes());
    bytes[550 * 2048 + 10..550 * 2048 + 12].copy_from_slice(&5u16.to_be_bytes());
    let temp = super::super::test_fixtures::source(&bytes);
    assert!(
        Image::open(&temp.0).is_err(),
        "two-sector auxiliary metadata must fit its TOC"
    );
}

#[test]
fn checked_track_selection_revalidates_toc_and_preserves_original_dop_bits() {
    for name in ["raw-stereo.iso", "dst-stereo.iso", "dual-area.iso"] {
        let path = fixture(name);
        let image = Image::open(&path).unwrap();
        let area = image.default_area();
        let track = &image.areas[area].tracks[1];
        let selection = Selection {
            area,
            track: 1,
            first_frame: track.start_frame,
            frames: track.frames,
        };
        let expected =
            drain(&mut RawSource::from_sacd_track(File::open(&path).unwrap(), area, 1).unwrap());
        let actual = drain(
            &mut RawSource::from_sacd_selection(File::open(&path).unwrap(), selection).unwrap(),
        );
        assert_eq!(actual, expected);
        let mut reader =
            crate::dop::Reader::from_sacd_selection(File::open(&path).unwrap(), selection).unwrap();
        let mut payload = Vec::new();
        while let Some(block) = reader.next_chunk(|| Ok(())).unwrap() {
            payload.extend(block.payload.into_iter().map(|word| word.0));
        }
        let expected_words: Vec<_> = expected
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|b| {
                [
                    u16::from_be_bytes([b[0].reverse_bits(), b[2].reverse_bits()]),
                    u16::from_be_bytes([b[1].reverse_bits(), b[3].reverse_bits()]),
                ]
            })
            .collect();
        assert_eq!(payload, expected_words);
        assert_eq!(reader.info().samples, 37632 * u64::from(selection.frames));
        reader.seek(reader.frames() - 17).unwrap();
        let tail = reader.next_chunk(|| Ok(())).unwrap().unwrap();
        assert_eq!(tail.payload.len(), 17 * 2);
        assert_eq!(
            tail.payload.iter().map(|v| v.0).collect::<Vec<_>>(),
            expected_words[expected_words.len() - 34..]
        );
        assert!(reader.next_chunk(|| Ok(())).unwrap().is_none());
        for invalid in [
            Selection {
                first_frame: selection.first_frame + 1,
                ..selection
            },
            Selection {
                frames: selection.frames + 1,
                ..selection
            },
            Selection {
                area: 9,
                ..selection
            },
            Selection {
                track: 99,
                ..selection
            },
        ] {
            assert!(RawSource::from_sacd_selection(File::open(&path).unwrap(), invalid).is_err());
            assert!(
                crate::decode::PcmStreamDecoder::open_sacd_selection(
                    &path,
                    invalid,
                    Profile::Listening
                )
                .is_err()
            );
            assert!(
                crate::dop::Reader::from_sacd_selection(File::open(&path).unwrap(), invalid)
                    .is_err()
            );
        }
    }
}
