use super::test_support::Fixture;
use super::*;
use std::fs;
fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/tag-edit-fixtures/tag-edit-video.{name}")),
    )
    .unwrap()
}
#[test]
fn malformed_native_movie_metadata_never_panics_or_replaces_the_original() {
    let f = Fixture::new();
    for extension in ["mkv", "webm", "avi"] {
        let original = fixture(extension);
        let path = f.0.join(format!("truncated.{extension}"));
        for n in (0..128).chain([original.len() / 2, original.len() - 1]) {
            fs::write(&path, &original[..n]).unwrap();
            let result = std::panic::catch_unwind(|| video_snapshot(&path));
            assert!(result.is_ok(), "{extension} truncated to {n}");
            assert_eq!(fs::read(&path).unwrap(), original[..n]);
        }
    }
}
#[test]
fn native_movie_payload_changes_and_stale_revisions_are_refused() {
    let f = Fixture::new();
    for extension in ["mkv", "webm", "avi"] {
        let path = f.0.join(format!("concert.{extension}"));
        fs::write(&path, fixture(extension)).unwrap();
        let before = transaction::audio(&path).unwrap();
        let snapshot = read(&path).unwrap();
        let mut data = fs::read(&path).unwrap();
        // Independently recorded FFprobe packet offsets point inside encoded programme bytes.
        let facts: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/tag-edit-fixtures/tag-edit-video-packets.json"
        ))
        .unwrap();
        let at = (facts[extension]["packet_offset"].as_u64().unwrap()
            + facts[extension]["packet_bytes"].as_u64().unwrap() / 2) as usize;
        data[at] ^= 1;
        fs::write(&path, &data).unwrap();
        assert_ne!(transaction::audio(&path).unwrap(), before, "{extension}");
        assert!(
            Prepared::new(
                &path,
                &snapshot.revision,
                &Fields::from([("title".into(), vec!["Rejected".into()])])
            )
            .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}
#[test]
fn ebml_checksum_repair_matches_an_independent_ieee_crc32_reference() {
    let f = Fixture::new();
    let path = f.0.join("crc.bin");
    let file_seed = ebml::encode(0x18538067, &ebml::encode(0xbf, &[0; 4]).unwrap()).unwrap();
    fs::write(&path, &file_seed).unwrap();
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    // CRC repair walks valid children; the reference text is the raw payload of a Void element.
    let payload = ebml::encode(0xec, b"123456789").unwrap();
    let mut body = ebml::encode(0xbf, &[0; 4]).unwrap();
    body.extend(&payload);
    let root = ebml::encode(0x18538067, &body).unwrap();
    fs::write(&path, &root).unwrap();
    let parent = ebml::element(&mut file, 0, root.len() as u64).unwrap();
    ebml::crc(&mut file, &parent).unwrap();
    let bytes = fs::read(&path).unwrap();
    let expected = |data: &[u8]| {
        let mut crc = !0u32;
        for b in data {
            crc ^= u32::from(*b);
            for _ in 0..8 {
                crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
            }
        }
        !crc
    };
    assert_eq!(expected(b"123456789"), 0xcbf43926);
    assert_eq!(
        &bytes[parent.body as usize + 2..parent.body as usize + 6],
        &expected(&payload).to_le_bytes()
    );
}

fn append_tags(path: &Path, tag: &[u8]) {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let length = file.metadata().unwrap().len();
    let header = ebml::element(&mut file, 0, length).unwrap();
    let segment = ebml::element(&mut file, header.end, length).unwrap();
    let tags = ebml::encode(0x1254c367, tag).unwrap();
    video_binary::write(&mut file, length, &tags).unwrap();
    video_binary::write(
        &mut file,
        segment.body - segment.width as u64,
        &ebml::size(length + tags.len() as u64 - segment.body, segment.width).unwrap(),
    )
    .unwrap();
}
fn text_tag(name: &str, value: &str) -> Vec<u8> {
    let mut simple = ebml::encode(0x45a3, name.as_bytes()).unwrap();
    simple.extend(ebml::encode(0x4487, value.as_bytes()).unwrap());
    ebml::encode(0x67c8, &simple).unwrap()
}
fn live_tags(path: &Path) -> Vec<u8> {
    let mut file = fs::File::open(path).unwrap();
    let size = file.metadata().unwrap().len();
    let header = ebml::element(&mut file, 0, size).unwrap();
    let segment = ebml::element(&mut file, header.end, size).unwrap();
    ebml::children(&mut file, segment.body, segment.end)
        .unwrap()
        .iter()
        .filter(|e| e.id == 0x1254c367)
        .flat_map(|e| ebml::raw(&mut file, e).unwrap())
        .collect()
}
#[test]
fn matroska_keeps_scoped_binary_nested_and_unrelated_tags_in_the_live_metadata() {
    let f = Fixture::new();
    let path = f.0.join("rich.mkv");
    fs::write(&path, fixture("mkv")).unwrap();
    let mut scoped = ebml::encode(0x63c0, &ebml::encode(0x63c5, &[1]).unwrap()).unwrap();
    scoped.extend(text_tag("TITLE", "Track-specific title"));
    let scoped = ebml::encode(0x7373, &scoped).unwrap();
    let mut global = ebml::encode(0x63c0, &[]).unwrap();
    global.extend(text_tag("UNLISTED_NOTE", "Keep this exact text"));
    let mut binary = ebml::encode(0x45a3, b"PRIVATE_BINARY").unwrap();
    binary.extend(ebml::encode(0x4485, &[0, 255, 3, 4]).unwrap());
    let binary = ebml::encode(0x67c8, &binary).unwrap();
    global.extend(&binary);
    let mut nested = ebml::encode(0x45a3, b"ARTIST_DETAILS").unwrap();
    nested.extend(ebml::encode(0x4487, b"Details").unwrap());
    nested.extend(text_tag("ROLE", "Original"));
    let nested = ebml::encode(0x67c8, &nested).unwrap();
    global.extend(&nested);
    let mut tags = scoped.clone();
    tags.extend(ebml::encode(0x7373, &global).unwrap());
    append_tags(&path, &tags);
    let before = read(&path).unwrap();
    Prepared::new(
        &path,
        &before.revision,
        &Fields::from([("title".into(), vec!["Reviewed".into()])]),
    )
    .unwrap()
    .publish(&f.0.join("backup"), || Ok(()))
    .unwrap();
    let live = live_tags(&path);
    for preserved in [&scoped, &binary, &nested] {
        assert!(live.windows(preserved.len()).any(|w| w == preserved));
    }
    assert_eq!(
        read(&path).unwrap().fields["extra:UNLISTED_NOTE"],
        vec!["Keep this exact text"]
    );
}
#[test]
fn nested_text_cannot_be_flattened_by_an_ordinary_field_edit() {
    let f = Fixture::new();
    let path = f.0.join("nested.mkv");
    fs::write(&path, fixture("mkv")).unwrap();
    let mut simple = ebml::encode(0x45a3, b"TITLE").unwrap();
    simple.extend(ebml::encode(0x4487, b"Nested title").unwrap());
    simple.extend(text_tag("SUBTITLE", "Keep attribute"));
    let mut body = ebml::encode(0x63c0, &[]).unwrap();
    body.extend(ebml::encode(0x67c8, &simple).unwrap());
    append_tags(&path, &ebml::encode(0x7373, &body).unwrap());
    let original = fs::read(&path).unwrap();
    let before = read(&path).unwrap();
    assert!(
        Prepared::new(
            &path,
            &before.revision,
            &Fields::from([("title".into(), vec!["Refused".into()])])
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}
#[test]
fn unknown_length_segments_and_clusters_keep_encoded_bytes_during_tag_edits() {
    let f = Fixture::new();
    let path = f.0.join("stream.webm");
    fs::write(&path, fixture("webm")).unwrap();
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let size = file.metadata().unwrap().len();
    let header = ebml::element(&mut file, 0, size).unwrap();
    let segment = ebml::element(&mut file, header.end, size).unwrap();
    let cluster = ebml::children(&mut file, segment.body, segment.end)
        .unwrap()
        .into_iter()
        .find(|e| e.id == 0x1f43b675)
        .unwrap();
    for e in [&segment, &cluster] {
        let mut unknown = vec![255; e.width];
        unknown[0] = ((1_u16 << (9 - e.width)) - 1) as u8;
        video_binary::write(&mut file, e.body - e.width as u64, &unknown).unwrap();
    }
    drop(file);
    let before = transaction::audio(&path).unwrap();
    let snapshot = read(&path).unwrap();
    Prepared::new(
        &path,
        &snapshot.revision,
        &Fields::from([("title".into(), vec!["Streaming layout".into()])]),
    )
    .unwrap()
    .publish(&f.0.join("backups"), || Ok(()))
    .unwrap();
    assert_eq!(transaction::audio(&path).unwrap(), before);
    assert_eq!(
        read(&path).unwrap().fields["title"],
        vec!["Streaming layout"]
    );
}

#[test]
fn scoped_number_and_total_parts_round_trip_as_pairs_without_stale_totals() {
    let f = Fixture::new();
    let path = f.0.join("numbers.mkv");
    fs::write(&path, fixture("mkv")).unwrap();
    let mut tags = Vec::new();
    for (level, n, total) in [(30, 2, 12), (40, 3, 4)] {
        let mut target = ebml::encode(0x68ca, &[level]).unwrap();
        target.extend(ebml::encode(0x63c5, &[]).unwrap()); // Empty unsigned zero means all tracks.
        let mut tag = ebml::encode(0x63c0, &target).unwrap();
        tag.extend(text_tag("PART_NUMBER", &n.to_string()));
        tag.extend(text_tag("TOTAL_PARTS", &total.to_string()));
        tags.extend(ebml::encode(0x7373, &tag).unwrap());
    }
    append_tags(&path, &tags);
    let before = read(&path).unwrap();
    assert_eq!(before.fields["track"], vec!["2/12"]);
    assert_eq!(before.fields["disc"], vec!["3/4"]);
    Prepared::new(
        &path,
        &before.revision,
        &Fields::from([
            ("track".into(), vec!["100/100".into()]),
            ("disc".into(), vec!["1/1".into()]),
        ]),
    )
    .unwrap()
    .publish(&f.0.join("backup"), || Ok(()))
    .unwrap();
    let after = read(&path).unwrap();
    assert_eq!(after.fields["track"], vec!["100/100"]);
    assert_eq!(after.fields["disc"], vec!["1/1"]);
    assert!(
        !live_tags(&path)
            .windows(b"TOTAL_PARTS".len())
            .any(|w| w == b"TOTAL_PARTS")
    );
}
