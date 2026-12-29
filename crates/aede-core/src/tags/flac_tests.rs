use super::*;

fn with_comments(original: &[u8], comments: &[u8]) -> Vec<u8> {
    let mut bytes = original[..4].to_vec();
    let mut at = 4;
    let mut replaced = false;
    loop {
        let header = &original[at..at + 4];
        let length =
            usize::from(header[1]) << 16 | usize::from(header[2]) << 8 | usize::from(header[3]);
        let end = at + 4 + length;
        let body = if header[0] & 0x7f == BLOCK_VORBIS_COMMENT {
            replaced = true;
            comments
        } else {
            &original[at + 4..end]
        };
        bytes.push(header[0]);
        bytes.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        bytes.extend_from_slice(body);
        at = end;
        if header[0] & 0x80 != 0 {
            break;
        }
    }
    assert!(replaced);
    let audio_at = bytes.len();
    bytes.extend_from_slice(&original[at..]);
    assert_eq!(
        &bytes[audio_at..],
        &original[at..],
        "encoded FLAC frames are unchanged"
    );
    bytes
}

fn vorbis_block(entries: &[(&str, &str)]) -> Vec<u8> {
    let vendor = b"aede-test";
    let mut out = Vec::new();
    out.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    out.extend_from_slice(vendor);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (k, v) in entries {
        let entry = format!("{k}={v}");
        out.extend_from_slice(&(entry.len() as u32).to_le_bytes());
        out.extend_from_slice(entry.as_bytes());
    }
    out
}

#[test]
fn native_flac_rejects_missing_streaminfo_and_unterminated_metadata() {
    let original = include_bytes!("../../tests/fixtures/track.flac");
    let streaminfo_end = 4 + 4 + 34;
    let mut unterminated = original[..streaminfo_end].to_vec();
    unterminated[4] &= 0x7f;
    let mut missing = b"fLaC\x81\0\0\0".to_vec();
    missing.extend_from_slice(&original[streaminfo_end..]);
    let mut short = b"fLaC\x80\0\0\x12".to_vec();
    short.extend_from_slice(&original[8..26]);
    let mut repeated = unterminated.clone();
    repeated.extend(b"\x80\0\0\x22");
    repeated.extend_from_slice(&original[8..streaminfo_end]);
    for (bytes, expected) in [
        (unterminated, "unterminated FLAC metadata"),
        (missing, "missing initial FLAC STREAMINFO"),
        (short, "invalid FLAC STREAMINFO length"),
        (repeated, "duplicate FLAC STREAMINFO"),
    ] {
        let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
        for result in [fixture.read(), fixture.read_from_file()] {
            assert!(
                matches!(&result, Err(TagError::Malformed(reason)) if *reason == expected),
                "{result:?}"
            );
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
}

#[test]
fn native_flac_picture_flags_require_a_complete_nonempty_payload() {
    let original = include_bytes!("../../tests/fixtures/track.flac");
    let picture_body = |mime: &[u8], payload: &[u8], declared: u32| {
        let description = b"Front";
        let mut body = 3u32.to_be_bytes().to_vec();
        body.extend_from_slice(&(mime.len() as u32).to_be_bytes());
        body.extend_from_slice(mime);
        body.extend_from_slice(&(description.len() as u32).to_be_bytes());
        body.extend_from_slice(description);
        for field in [1u32, 1, 32, 0, declared] {
            body.extend_from_slice(&field.to_be_bytes());
        }
        body.extend_from_slice(payload);
        body
    };
    let png = include_bytes!("../../tests/fixtures/images/rgba.png");
    let valid = picture_body(b"image/png", png, png.len() as u32);
    let empty = picture_body(b"image/png", b"", 0);
    let incomplete = picture_body(b"image/png", b"", 1);
    let uri = b"https://example.invalid/cover.png";
    let linked = picture_body(b"-->", uri, uri.len() as u32);
    for (blocks, expected) in [
        (vec![&[][..]], false),
        (vec![empty.as_slice()], false),
        (vec![incomplete.as_slice()], false),
        (vec![linked.as_slice()], false),
        (vec![linked.as_slice(), valid.as_slice()], true),
        (vec![empty.as_slice(), valid.as_slice()], true),
        (vec![valid.as_slice(), incomplete.as_slice()], true),
    ] {
        let streaminfo_end = 4 + 4 + 34;
        let mut bytes = original[..streaminfo_end].to_vec();
        for block in blocks {
            bytes.push(BLOCK_PICTURE);
            bytes.extend_from_slice(&(block.len() as u32).to_be_bytes()[1..]);
            bytes.extend_from_slice(block);
        }
        bytes.extend_from_slice(&original[streaminfo_end..]);
        let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.has_embedded_art, expected);
            assert_eq!(tags.first("title"), Some("So What"));
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
}

#[test]
fn vorbis_picture_comments_require_embedded_bytes() {
    use lofty::picture::{MimeType, Picture, PictureInformation};

    let encode = |mime, bytes: &[u8]| {
        let picture = Picture::unchecked(bytes.to_vec()).mime_type(mime).build();
        String::from_utf8(picture.as_flac_bytes(PictureInformation::default(), true)).unwrap()
    };
    let png = include_bytes!("../../tests/fixtures/images/rgba.png");
    let valid = encode(MimeType::Png, png);
    let linked = encode(
        MimeType::Unknown("-->".to_owned()),
        b"https://example.invalid/cover.png",
    );
    let empty = encode(MimeType::Png, b"");
    let key = "METADATA_BLOCK_PICTURE";
    for (fields, expected) in [
        (vec![(key, "")], false),
        (vec![(key, "not base64!")], false),
        (vec![(key, linked.as_str())], false),
        (vec![(key, empty.as_str())], false),
        (vec![(key, linked.as_str()), (key, valid.as_str())], true),
        (vec![(key, valid.as_str()), (key, "not base64!")], true),
    ] {
        let mut tags = RawTags::default();
        parse_vorbis_comment(&vorbis_block(&fields), &mut tags);
        assert_eq!(tags.has_embedded_art, expected);
        assert!(tags.first("metadata_block_picture").is_none());
    }
}

#[test]
fn vorbis_comments() {
    let block = vorbis_block(&[
        ("ARTIST", "Miles Davis"),
        ("ARTIST", "John Coltrane"),
        ("ALBUM", "Kind of Blue"),
        ("DATE", "1959"),
    ]);
    let mut tags = RawTags::default();
    parse_vorbis_comment(&block, &mut tags);
    assert_eq!(tags.all("artist"), ["Miles Davis", "John Coltrane"]);
    assert_eq!(tags.first("album"), Some("Kind of Blue"));
    assert_eq!(tags.first("date"), Some("1959"));
}

#[test]
fn truncated_vorbis_comments() {
    let mut block = vorbis_block(&[("ARTIST", "Miles Davis"), ("ALBUM", "Kind of Blue")]);
    block.truncate(block.len() - 5);
    let mut tags = RawTags::default();
    parse_vorbis_comment(&block, &mut tags); // must not panic
    assert_eq!(tags.first("artist"), Some("Miles Davis"));
}

#[test]
fn medley_work_tags_keep_empty_and_repeated_slots_through_cataloguing() {
    use crate::model::{ScannedFile, build};

    let original = include_bytes!("../../tests/fixtures/track.flac");
    let comments = vorbis_block(&[
        ("TITLE", "Medley"),
        ("MUSICBRAINZ_WORKID", "work-a"),
        ("MUSICBRAINZ_WORKID", ""),
        ("MUSICBRAINZ_WORKID", "work-b"),
        ("MUSICBRAINZ_WORKID", "work-b"),
        ("MUSICBRAINZ_WORKID", "work-c"),
        ("WORK", "Shared title"),
        ("WORK", "Unidentified work"),
        ("WORK", ""),
        ("WORK", "Shared title"),
        ("WORK", "Final work"),
    ]);
    let bytes = with_comments(original, &comments);
    let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
    for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
        assert_eq!(
            tags.all("musicbrainz_workid"),
            ["work-a", "", "work-b", "work-b", "work-c"]
        );
        assert_eq!(
            tags.all("grouping"),
            [
                "Shared title",
                "Unidentified work",
                "",
                "Shared title",
                "Final work"
            ]
        );
        let catalogue = build(
            vec![ScannedFile {
                path: fixture.path().to_str().unwrap().into(),
                size: bytes.len() as u64,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }],
            Vec::new(),
            1,
            &[],
        );
        let works: Vec<_> = catalogue
            .works
            .iter()
            .map(|w| (w.mbid.as_str(), w.title.as_str()))
            .collect();
        assert_eq!(
            works,
            [
                ("work-a", "Shared title"),
                ("work-b", "Shared title"),
                ("work-c", "Final work")
            ]
        );
        assert_eq!(catalogue.recordings[0].work_ids, [0, 1, 2]);
    }
    assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
}

#[test]
fn streaminfo_cd() {
    // 44100 Hz, 2 channels, 16 bits, 44100 samples = 1 second.
    let packed: u64 = (44_100u64 << 44) | (1u64 << 41) | (15u64 << 36) | 44_100;
    let mut body = vec![0u8; 10];
    body.extend_from_slice(&packed.to_be_bytes());
    let mut tags = RawTags::default();
    read_streaminfo(&body, &mut tags).unwrap();
    assert_eq!(tags.properties.sample_rate, Some(44_100));
    assert_eq!(tags.properties.channels, Some(2));
    assert_eq!(tags.properties.bit_depth, Some(16));
    assert_eq!(tags.properties.duration_ms, Some(1000));
}

#[test]
fn leading_id3_fields_follow_native_flac_comments() {
    let normal = super::super::test_support::BinaryFile::new(
        "flac",
        include_bytes!("../../tests/fixtures/track.flac"),
    );
    for tags in [normal.read().unwrap(), normal.read_from_file().unwrap()] {
        assert_eq!(tags.first("title"), Some("So What"));
        assert_eq!(tags.first("conductor"), None);
    }
    let syncsafe = |size: usize| {
        [
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]
    };
    let mut frames = Vec::new();
    for (key, value) in [
        ("TIT2", "Legacy title"),
        ("TPE1", "Legacy Artist"),
        ("TALB", "Legacy Album"),
        ("TPE3", "Legacy Conductor"),
        ("TCON", "Jazz"),
    ] {
        frames.extend_from_slice(key.as_bytes());
        frames.extend_from_slice(&syncsafe(value.len() + 1));
        frames.extend_from_slice(&[0, 0, 3]);
        frames.extend_from_slice(value.as_bytes());
    }
    let mut id3 = b"ID3\x04\0\0".to_vec();
    id3.extend_from_slice(&syncsafe(frames.len()));
    id3.extend_from_slice(&frames);

    for native_comments in [false, true] {
        let mut audio = include_bytes!("../../tests/fixtures/track.flac").to_vec();
        if !native_comments {
            let mut offset = 4;
            loop {
                let last = audio[offset] & 0x80 != 0;
                let length = u32::from_be_bytes([
                    0,
                    audio[offset + 1],
                    audio[offset + 2],
                    audio[offset + 3],
                ]) as usize;
                if audio[offset] & 0x7f == BLOCK_VORBIS_COMMENT {
                    audio[offset] = (audio[offset] & 0x80) | 1;
                    audio[offset + 4..offset + 4 + length].fill(0);
                }
                offset += 4 + length;
                if last {
                    break;
                }
            }
        }
        let mut bytes = id3.clone();
        bytes.extend_from_slice(&audio);
        let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
        let titles = match native_comments {
            true => vec!["So What", "Legacy title"],
            false => vec!["Legacy title"],
        };
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.all("title"), titles);
            assert_eq!(tags.first("conductor"), Some("Legacy Conductor"));
            assert_eq!(tags.all("genre"), ["Jazz"]);
            assert_eq!(tags.properties.codec, "flac");
            assert_eq!(tags.properties.sample_rate, Some(44_100));
            assert_eq!(tags.properties.bit_depth, Some(16));
            assert_eq!(tags.properties.duration_ms, Some(1000));
        }
    }
}

#[test]
fn m0_audit_vorbis_label_identity_positions_survive_empty_and_repeated_values() {
    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";
    let original = include_bytes!("../../tests/fixtures/track.flac");
    let mut failures = Vec::new();
    for (name, labels, ids, expected) in [
        (
            "ordinary",
            vec!["First", "Second"],
            vec![A, B],
            vec![("First", Some(A)), ("Second", Some(B))],
        ),
        (
            "empty first ID",
            vec!["First", "Second"],
            vec!["", B],
            vec![("First", None), ("Second", Some(B))],
        ),
        (
            "whitespace first ID",
            vec!["First", "Second"],
            vec![" \0 ", B],
            vec![("First", None), ("Second", Some(B))],
        ),
        (
            "repeated IDs",
            vec!["First", "Second", "Third"],
            vec![A, A, C],
            vec![("First", Some(A)), ("Second", Some(A)), ("Third", Some(C))],
        ),
        (
            "repeated names",
            vec!["First", "First", "Second"],
            vec![A, B, C],
            vec![("First", Some(A)), ("Second", Some(C))],
        ),
        (
            "empty first name",
            vec!["", "Second"],
            vec![A, B],
            vec![("Second", Some(B))],
        ),
        (
            "repeated name with missing ID",
            vec!["First", "First", "Second"],
            vec!["", A, C],
            vec![("First", Some(A)), ("Second", Some(C))],
        ),
        (
            "unpaired trailing name",
            vec!["First", "Second"],
            vec![A],
            vec![("First", Some(A)), ("Second", None)],
        ),
        (
            "names only",
            vec!["First", "Second"],
            Vec::new(),
            vec![("First", None), ("Second", None)],
        ),
        ("empty name only", vec![""], vec![A], Vec::new()),
        (
            "empty IDs only",
            vec!["First", "Second"],
            vec!["", ""],
            vec![("First", None), ("Second", None)],
        ),
    ] {
        for aliases in [false, true] {
            let mut fields = vec![
                ("TITLE", "Song"),
                ("ALBUM", "Album"),
                ("ARTIST", " Artist "),
                ("artist", "Artist"),
                ("ARTIST", " "),
                ("COMPOSER", " Composer "),
                ("composer", "Composer"),
                ("COMPOSER", ""),
                ("GENRE", " Rock "),
                ("genre", "Rock"),
                ("GENRE", ""),
            ];
            for (index, label) in labels.iter().enumerate() {
                let key = if aliases {
                    ["LABEL", "ORGANIZATION", "PUBLISHER"][index % 3]
                } else {
                    "LABEL"
                };
                fields.push((key, *label));
            }
            for (index, id) in ids.iter().enumerate() {
                let key = if aliases && index % 2 == 1 {
                    "MusicBrainz Label Id"
                } else {
                    "MUSICBRAINZ_LABELID"
                };
                fields.push((key, *id));
            }
            let bytes = with_comments(original, &vorbis_block(&fields));
            let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
            for (reader, tags) in [
                ("path", fixture.read().unwrap()),
                ("descriptor", fixture.read_from_file().unwrap()),
            ] {
                assert_eq!(tags.all("artist"), ["Artist"]);
                assert_eq!(tags.all("composer"), ["Composer"]);
                assert_eq!(tags.all("genre"), ["Rock"]);
                let catalog = crate::model::build(
                    vec![crate::model::ScannedFile {
                        path: fixture.path().to_str().unwrap().into(),
                        size: bytes.len() as u64,
                        mtime: 1,
                        tags,
                        folder_cover: None,
                        sidecar: None,
                        integrity: None,
                        fingerprint: None,
                    }],
                    Vec::new(),
                    1,
                    &[],
                );
                let actual: Vec<_> = catalog
                    .labels
                    .iter()
                    .map(|label| (label.name.as_str(), label.mbid.as_deref()))
                    .collect();
                if actual != expected {
                    failures.push(format!(
                        "{name} aliases={aliases}/{reader}: {actual:?} instead of {expected:?}"
                    ));
                }
                assert_eq!(catalog.releases[0].label_ids.len(), catalog.labels.len());
                let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
                let retained: Vec<_> = retained
                    .labels
                    .iter()
                    .map(|label| (label.name.as_str(), label.mbid.as_deref()))
                    .collect();
                assert_eq!(retained, actual);
            }
            assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_label_identity_positions_do_not_cross_native_and_id3_blocks() {
    fn syncsafe(size: usize) -> [u8; 4] {
        [
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]
    }
    fn frame(frames: &mut Vec<u8>, name: &str, payload: &[u8]) {
        frames.extend_from_slice(name.as_bytes());
        frames.extend_from_slice(&syncsafe(payload.len()));
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(payload);
    }
    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";
    let original = include_bytes!("../../tests/fixtures/track.flac");
    let mut failures = Vec::new();
    for (name, native_names, native_ids, legacy_names, legacy_ids, expected) in [
        (
            "native name without ID cannot borrow a repeated legacy ID",
            vec!["First", "Second"],
            vec![A],
            vec!["First"],
            vec![A],
            vec![("First", Some(A)), ("Second", None)],
        ),
        (
            "legacy name cannot borrow an unpaired native ID",
            vec!["First"],
            vec![A, B],
            vec!["Second"],
            vec![C],
            vec![("First", Some(A)), ("Second", Some(C))],
        ),
    ] {
        let mut fields = vec![("TITLE", "Song"), ("ALBUM", "Album"), ("ARTIST", "Artist")];
        fields.extend(native_names.into_iter().map(|value| ("LABEL", value)));
        fields.extend(
            native_ids
                .into_iter()
                .map(|value| ("MUSICBRAINZ_LABELID", value)),
        );
        let native = with_comments(original, &vorbis_block(&fields));
        let mut frames = Vec::new();
        for value in legacy_names {
            let mut payload = vec![3];
            payload.extend_from_slice(value.as_bytes());
            frame(&mut frames, "TPUB", &payload);
        }
        for value in legacy_ids {
            let mut payload = b"\x03MusicBrainz Label Id\0".to_vec();
            payload.extend_from_slice(value.as_bytes());
            frame(&mut frames, "TXXX", &payload);
        }
        let mut bytes = b"ID3\x04\0\0".to_vec();
        bytes.extend_from_slice(&syncsafe(frames.len()));
        bytes.extend_from_slice(&frames);
        bytes.extend_from_slice(&native);
        let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
        for (reader, tags) in [
            ("path", fixture.read().unwrap()),
            ("descriptor", fixture.read_from_file().unwrap()),
        ] {
            assert_eq!(tags.first("title"), Some("Song"));
            assert_eq!(tags.properties.codec, "flac");
            assert_eq!(tags.properties.duration_ms, Some(1000));
            let catalog = crate::model::build(
                vec![crate::model::ScannedFile {
                    path: fixture.path().to_str().unwrap().into(),
                    size: bytes.len() as u64,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }],
                Vec::new(),
                1,
                &[],
            );
            let actual: Vec<_> = catalog
                .labels
                .iter()
                .map(|label| (label.name.as_str(), label.mbid.as_deref()))
                .collect();
            if actual != expected {
                failures.push(format!(
                    "{name}/{reader}: {actual:?} instead of {expected:?}"
                ));
            }
            assert_eq!(catalog.releases[0].label_ids.len(), catalog.labels.len());
            let retained = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
            let retained: Vec<_> = retained
                .labels
                .iter()
                .map(|label| (label.name.as_str(), label.mbid.as_deref()))
                .collect();
            assert_eq!(retained, actual);
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_album_artist_identity_stays_ambiguous_after_placeholder_filtering() {
    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER_ID: &str = "22222222-2222-4222-8222-222222222222";
    let original = include_bytes!("../../tests/fixtures/track.flac");
    let mut failures = Vec::new();
    for key in ["ALBUMARTISTS", "ALBUMARTIST"] {
        for (case, names, ids, expected, compilation) in [
            (
                "one real name",
                vec!["Example Curator"],
                vec![ID],
                Some(ID),
                false,
            ),
            (
                "placeholder only",
                vec!["Various Artists"],
                vec![ID],
                None,
                true,
            ),
            (
                "placeholder first",
                vec!["Various Artists", "Example Curator"],
                vec![ID],
                None,
                true,
            ),
            (
                "placeholder last",
                vec!["Example Curator", "Various Artists"],
                vec![ID],
                None,
                true,
            ),
            (
                "other placeholder spelling",
                vec!["VA", "Example Curator"],
                vec![ID],
                None,
                true,
            ),
            (
                "two real names",
                vec!["Example Curator", "Other Curator"],
                vec![ID],
                None,
                false,
            ),
            (
                "two identifiers",
                vec!["Example Curator"],
                vec![ID, OTHER_ID],
                None,
                false,
            ),
            (
                "no identifier",
                vec!["Example Curator"],
                vec![],
                None,
                false,
            ),
        ] {
            let mut fields = vec![
                ("TITLE", "Song"),
                ("ARTIST", "Example Performer"),
                ("ALBUM", "Edition"),
                ("DATE", "2000"),
            ];
            fields.extend(names.iter().map(|name| (key, *name)));
            fields.extend(ids.iter().map(|id| ("MUSICBRAINZ_ALBUMARTISTID", *id)));
            let bytes = with_comments(original, &vorbis_block(&fields));
            let fixture = super::super::test_support::BinaryFile::new("flac", &bytes);
            for (reader, tags) in [
                ("path", fixture.read().unwrap()),
                ("descriptor", fixture.read_from_file().unwrap()),
            ] {
                assert_eq!(tags.first("title"), Some("Song"));
                assert_eq!(tags.properties.codec, "flac");
                let catalog = crate::model::build(
                    vec![crate::model::ScannedFile {
                        path: fixture.path().to_str().unwrap().into(),
                        size: bytes.len() as u64,
                        mtime: 1,
                        tags,
                        folder_cover: None,
                        sidecar: None,
                        integrity: None,
                        fingerprint: None,
                    }],
                    Vec::new(),
                    1,
                    &[],
                );
                assert!(catalog.find_artist("Various Artists").is_none());
                assert!(catalog.find_artist("VA").is_none());
                assert_eq!(catalog.releases[0].is_compilation, compilation);
                assert_eq!(catalog.find_artist("Example Performer").unwrap().mbid, None);
                if compilation {
                    assert_eq!(catalog.releases[0].album_artist_id, None);
                }
                let actual = catalog
                    .find_artist("Example Curator")
                    .and_then(|artist| artist.mbid.as_deref());
                if actual != expected {
                    failures.push(format!("{key}/{case}/{reader}: curator acquired {actual:?}, expected {expected:?}; removing a placeholder cannot prove which artist one identifier names"));
                }
                let sqlite = fixture.path().with_file_name("catalog.sqlite3");
                crate::store::save_catalog_only(&catalog, &sqlite).unwrap();
                let indexed = crate::store::load_catalog_only(&sqlite).unwrap().unwrap();
                assert_eq!(
                    indexed
                        .find_artist("Example Curator")
                        .map(|artist| &artist.mbid),
                    catalog
                        .find_artist("Example Curator")
                        .map(|artist| &artist.mbid)
                );
                assert_eq!(indexed.releases[0].is_compilation, compilation);
                let restored = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
                assert_eq!(
                    restored
                        .find_artist("Example Curator")
                        .map(|artist| &artist.mbid),
                    catalog
                        .find_artist("Example Curator")
                        .map(|artist| &artist.mbid)
                );
            }
            assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
