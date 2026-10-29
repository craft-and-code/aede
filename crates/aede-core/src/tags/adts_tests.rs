#[test]
fn raw_aac_catalogue_properties_use_coded_frames_instead_of_first_frame_bitrate() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/format-parity");
    let reference = std::fs::read(root.join("surround-lc.aac.f32")).unwrap();
    let frames = reference.len() / (6 * 4);
    for name in ["surround-lc.aac", "surround-lc-mpeg2.aac"] {
        let path = root.join(name);
        let original = std::fs::read(&path).unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        for tags in [
            crate::tags::read(&path).unwrap(),
            crate::tags::read_from_file(&mut file).unwrap(),
        ] {
            assert_eq!(tags.properties.codec, "aac");
            assert_eq!(tags.properties.sample_rate, Some(48000));
            assert_eq!(tags.properties.channels, Some(6));
            assert_eq!(
                tags.properties.duration_ms,
                Some((frames as u64 * 1000) / 48000)
            );
            assert_eq!(tags.properties.bit_depth, None);
        }
        let mut actual = Vec::new();
        let (info, decoded) = flaccompagnon_core::decode::visit_pcm(
            &path,
            &mut |chunk| {
                actual.extend_from_slice(chunk);
                Ok(())
            },
            &|| false,
        )
        .unwrap();
        assert_eq!(decoded as usize, frames);
        assert_eq!(info.channels, 6);
        assert_eq!(actual.len() * 4, reference.len());
        for (a, b) in actual.iter().zip(reference.as_chunks::<4>().0) {
            assert!((a - f32::from_le_bytes(*b)).abs() < 0.000002);
        }
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
    let audio = std::fs::read(root.join("surround-lc.aac")).unwrap();
    let baseline = crate::tags::read(&root.join("surround-lc.aac")).unwrap();
    let title = b"Transport reference";
    let mut body = b"TIT2".to_vec();
    body.extend((title.len() as u32 + 1).to_be_bytes());
    body.extend([0, 0, 3]); // Flags and UTF-8 encoding.
    body.extend(title);
    body.resize(16384, 0);
    let mut tagged = b"ID3\x04\0\0\0\x01\0\0".to_vec();
    tagged.extend(body);
    tagged.extend(audio);
    tagged.extend(b"TAG");
    tagged.resize(tagged.len() + 125, 0);
    let source = crate::tags::test_support::BinaryFile::new("aac", &tagged);
    for tags in [source.read().unwrap(), source.read_from_file().unwrap()] {
        assert_eq!(tags.first("title"), Some("Transport reference"));
        assert_eq!(tags.properties.duration_ms, baseline.properties.duration_ms);
        assert_eq!(
            tags.properties.bitrate_kbps,
            baseline.properties.bitrate_kbps
        );
    }
    assert_eq!(std::fs::read(source.path()).unwrap(), tagged);
}
