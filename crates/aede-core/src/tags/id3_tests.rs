use super::*;

fn text_frame(id: &str, encoding: u8, text: &[u8]) -> Vec<u8> {
    let mut payload = vec![encoding];
    payload.extend_from_slice(text);
    let mut frame = id.as_bytes().to_vec();
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&payload);
    frame
}

#[test]
fn latin1_and_utf8_text_frames() {
    let mut body = text_frame("TIT2", 0, b"So What");
    body.extend(text_frame("TPE1", 3, "Miles Davis".as_bytes()));
    body.extend(text_frame("TALB", 3, "Kind of Blue".as_bytes()));
    let mut tags = RawTags::default();
    parse_frames(&body, 3, false, &mut tags);
    assert_eq!(tags.first("title"), Some("So What"));
    assert_eq!(tags.first("artist"), Some("Miles Davis"));
    assert_eq!(tags.first("album"), Some("Kind of Blue"));
}

#[test]
fn utf16_frame_with_bom() {
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in "Björk".encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let body = text_frame("TPE1", 1, &utf16);
    let mut tags = RawTags::default();
    parse_frames(&body, 3, false, &mut tags);
    assert_eq!(tags.first("artist"), Some("Björk"));
}

#[test]
fn multiple_values_v24() {
    let mut body = text_frame("TPE1", 3, b"Miles Davis\0John Coltrane");
    body.extend(text_frame("TCON", 3, b"(Live)\0Jazz"));
    let mut tags = RawTags::default();
    parse_frames(&body, 4, false, &mut tags);
    assert_eq!(tags.all("artist"), ["Miles Davis", "John Coltrane"]);
    assert_eq!(tags.all("genre"), ["(Live)", "Jazz"]);
}

#[test]
fn id3_utf16_values_retain_the_frame_byte_order_when_only_the_first_has_a_bom() {
    let text = "Écho d’été 🎵";
    for big_endian in [false, true] {
        let bom = if big_endian {
            [0xfe, 0xff]
        } else {
            [0xff, 0xfe]
        };
        let mut content = b"fra".to_vec();
        content.extend_from_slice(&bom);
        for value in ["Version française", "\0", text] {
            for unit in value.encode_utf16() {
                content.extend_from_slice(&if big_endian {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                });
            }
        }
        let mut tags = RawTags::default();
        parse_frames(&text_frame("USLT", 1, &content), 4, false, &mut tags);
        assert_eq!(tags.first("lyrics"), Some(text));
    }
}

#[test]
fn unnamed_user_text_cannot_supply_an_artist_tag() {
    for (id, encoding) in [("TXX", 0), ("TXXX", 3)] {
        let mut tags = RawTags::default();
        tags.insert("artist", "Real artist");
        for frame in [
            b"\0artist\0Other artist".as_slice(),
            b" \t\0artist\0Other artist",
        ] {
            let mut payload = vec![encoding];
            payload.extend_from_slice(frame);
            handle_frame(id, &payload, &mut tags);
        }
        assert_eq!(tags.all("artist"), ["Real artist"], "{id}");
        assert!(!tags.fields.contains_key(""));
    }
}

#[test]
fn picture_frames_require_a_description_boundary_and_embedded_bytes() {
    let png = include_bytes!("../../tests/fixtures/images/rgba.png");
    for (id, format, encoding, description) in [
        ("PIC", b"PNG".as_slice(), 0, b"Front\0".as_slice()),
        ("APIC", b"image/png\0", 0, b"\0"),
        ("APIC", b"image/png\0", 1, b"\xff\xfeF\0\0\0"),
        ("APIC", b"image/png\0", 2, b"\0F\0\0"),
        ("APIC", b"image/png\0", 3, b"Front\0"),
    ] {
        let mut frame = vec![encoding];
        frame.extend_from_slice(format);
        frame.push(3);
        frame.extend_from_slice(description);
        let mut tags = RawTags::default();
        handle_frame(id, &frame, &mut tags);
        assert!(!tags.has_embedded_art, "{id} {encoding}: empty payload");
        frame.extend_from_slice(png);
        handle_frame(id, &frame, &mut tags);
        assert!(tags.has_embedded_art, "{id} {encoding}: embedded payload");
    }
    let mut tags = RawTags::default();
    for (id, frame) in [
        (
            "PIC",
            b"\0-->\x03\0https://example.invalid/cover.png".as_slice(),
        ),
        ("APIC", b"\0-->\0\x03\0https://example.invalid/cover.png"),
        ("APIC", b"\x03image/png"),
        ("APIC", b"\x03image/png\0\x03unterminated description"),
        ("APIC", b"\x02image/png\0\x03\0F\0"),
    ] {
        handle_frame(id, frame, &mut tags);
        assert!(!tags.has_embedded_art, "{id}: {frame:?}");
    }
}

#[test]
fn recording_day_and_month_do_not_become_a_year() {
    for reverse in [false, true] {
        let frames = if reverse {
            [("TYER", b"1959".as_slice()), ("TDAT", b"2512".as_slice())]
        } else {
            [("TDAT", b"2512".as_slice()), ("TYER", b"1959".as_slice())]
        };
        let body: Vec<u8> = frames
            .iter()
            .flat_map(|(id, value)| text_frame(id, 0, value))
            .collect();
        let mut tags = RawTags::default();
        parse_tag_body(&body, 3, 0, &mut tags);
        assert_eq!(tags.all("date"), ["1959"]);
        assert_eq!(tags.first("recordingdaymonth"), Some("2512"));
    }

    let mut tags = RawTags::default();
    parse_tag_body(&text_frame("TDAT", 0, b"2512"), 3, 0, &mut tags);
    assert!(tags.all("date").is_empty());
    assert_eq!(tags.first("recordingdaymonth"), Some("2512"));

    // The corresponding ID3v2.2 frame has the same DDMM meaning.
    let mut tags = RawTags::default();
    parse_tag_body(
        b"TDA\0\0\x05\0\x32\x35\x31\x32TYE\0\0\x05\0\x31\x39\x35\x39",
        2,
        0,
        &mut tags,
    );
    assert_eq!(tags.all("date"), ["1959"]);
    assert_eq!(tags.first("recordingdaymonth"), Some("2512"));
}

#[test]
fn numeric_genres() {
    assert_eq!(expand_genre("(17)"), vec!["Rock"]);
    assert_eq!(expand_genre("(17)Rock"), vec!["Rock", "Rock"]);
    assert_eq!(expand_genre("32"), vec!["Classical"]);
    assert_eq!(expand_genre("Post-Rock"), vec!["Post-Rock"]);
    assert_eq!(expand_genre("(8)(32)"), vec!["Jazz", "Classical"]);
}

#[test]
fn txxx_musicbrainz() {
    let body = text_frame("TXXX", 3, b"MusicBrainz Album Id\0abc-123");
    let mut tags = RawTags::default();
    parse_frames(&body, 4, false, &mut tags);
    assert_eq!(tags.first("musicbrainz_albumid"), Some("abc-123"));
}

#[test]
fn release_track_identifiers_do_not_become_recording_identifiers() {
    const RECORDING: &str = "11111111-1111-4111-8111-111111111111";
    for description in ["MusicBrainz Release Track Id", "MUSICBRAINZ_RELEASETRACKID"] {
        for recording_first in [false, true] {
            let mut scanned = Vec::new();
            for (index, placement) in [
                "22222222-2222-4222-8222-222222222222",
                "33333333-3333-4333-8333-333333333333",
            ]
            .into_iter()
            .enumerate()
            {
                let release_frame =
                    text_frame("TXXX", 0, format!("{description}\0{placement}").as_bytes());
                let recording_frame = text_frame(
                    "TXXX",
                    0,
                    format!("MusicBrainz Track Id\0{RECORDING}").as_bytes(),
                );
                let body = if recording_first {
                    [recording_frame, release_frame].concat()
                } else {
                    [release_frame, recording_frame].concat()
                };
                let mut tags = RawTags::default();
                parse_frames(&body, 3, false, &mut tags);
                assert_eq!(tags.all("musicbrainz_recordingid"), [RECORDING]);
                assert_eq!(tags.all("musicbrainz_trackid"), [placement]);
                tags.insert("title", "Shared recording");
                tags.insert("artist", "Artist");
                tags.insert("album", format!("Edition {index}"));
                scanned.push(crate::model::ScannedFile {
                    path: format!("/fictional/Edition {index}/01.mp3"),
                    size: 1,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                });
                let mut placement_only = RawTags::default();
                parse_frames(
                    &text_frame("TXXX", 0, format!("{description}\0{placement}").as_bytes()),
                    3,
                    false,
                    &mut placement_only,
                );
                assert!(placement_only.all("musicbrainz_recordingid").is_empty());
            }
            let catalog = crate::model::build(scanned, Vec::new(), 1, &[]);
            assert_eq!(catalog.recordings.len(), 1);
            assert_eq!(catalog.recordings[0].mbid.as_deref(), Some(RECORDING));
            assert_eq!(catalog.recordings[0].track_ids.len(), 2);
            assert!(
                catalog
                    .tracks
                    .iter()
                    .all(|track| track.mbid.as_deref() == Some(RECORDING))
            );
        }
    }
}

#[test]
fn unsynchronisation() {
    assert_eq!(deunsynchronize(&[0xFF, 0x00, 0xE0]), vec![0xFF, 0xE0]);
    assert_eq!(deunsynchronize(&[0x01, 0x02]), vec![0x01, 0x02]);
}

#[test]
fn padding_stops_reading() {
    let mut body = text_frame("TIT2", 3, b"So What");
    body.extend(vec![0u8; 64]);
    let mut tags = RawTags::default();
    parse_frames(&body, 4, false, &mut tags);
    assert_eq!(tags.first("title"), Some("So What"));
}

#[test]
fn embedded_id3_extended_headers_do_not_hide_the_following_frames() {
    for (major, extended) in [
        (3, vec![0, 0, 0, 6, 0, 0, 0, 0, 0, 0]),
        (4, vec![0, 0, 0, 6, 1, 0]),
    ] {
        let mut body = extended;
        body.extend(text_frame("TIT2", 3, b"So What"));
        let mut block = vec![b'I', b'D', b'3', major, 0, 0x40, 0, 0, 0, body.len() as u8];
        block.extend(body);
        let mut tags = RawTags::default();
        read_id3v2_buffer(&block, &mut tags);
        assert_eq!(tags.first("title"), Some("So What"), "ID3v2.{major}");
    }
}

#[test]
fn v24_frame_unsynchronisation_preserves_the_original_text() {
    let mut body = text_frame("TIT2", 0, b"A\xff\x00\xe0B");
    body[9] = 0x02;
    body.extend(text_frame("TPE1", 3, b"Example Artist"));
    let mut tags = RawTags::default();
    parse_tag_body(&body, 4, 0, &mut tags);
    assert_eq!(tags.all("title"), ["AÿàB"]);
    assert_eq!(tags.first("artist"), Some("Example Artist"));
}

#[test]
fn v24_tag_unsynchronisation_preserves_following_frame_boundaries() {
    let mut body = text_frame("TIT2", 0, b"A\xff\x00\xe0B");
    body[9] = 0x02;
    let mut artist = text_frame("TPE1", 3, b"Example Artist");
    artist[9] = 0x02;
    body.extend(artist);
    let mut tags = RawTags::default();
    parse_tag_body(&body, 4, 0x80, &mut tags);
    assert_eq!(tags.first("artist"), Some("Example Artist"));
    assert_eq!(tags.all("title"), ["AÿàB"]);
}

#[test]
fn v23_tag_unsynchronisation_keeps_its_pre_transform_frame_sizes() {
    let mut body = text_frame("TIT2", 0, b"A\xff\xe0B");
    body.extend(text_frame("TPE1", 3, b"Example Artist"));
    let position = body.iter().position(|&byte| byte == 0xff).unwrap();
    body.insert(position + 1, 0);
    let mut tags = RawTags::default();
    parse_tag_body(&body, 3, 0x80, &mut tags);
    assert_eq!(tags.all("title"), ["AÿàB"]);
    assert_eq!(tags.first("artist"), Some("Example Artist"));
}

#[test]
fn grouped_frames_keep_the_text_encoding_and_following_frames() {
    for (major, flags) in [(3, 0x20), (4, 0x40), (4, 0x41), (4, 0x43)] {
        let mut text = vec![1, 0xff, 0xfe];
        for unit in "Jóga".encode_utf16() {
            text.extend_from_slice(&unit.to_le_bytes());
        }
        let mut payload = Vec::new();
        if flags & 1 != 0 {
            payload.extend_from_slice(&[0, 0, 0, text.len() as u8]);
        }
        payload.extend_from_slice(&text);
        let mut grouped = text_frame("TIT2", 0x80, &payload);
        grouped[9] = flags;
        if flags & 2 != 0 {
            let escaped = grouped.iter().position(|&byte| byte == 0xff).unwrap();
            grouped.insert(escaped + 1, 0);
            let encoded_size = (grouped.len() - 10) as u32;
            grouped[4..8].copy_from_slice(&encoded_size.to_be_bytes());
        }
        let mut body = text_frame("GRID", b'h', b"ttps://example.invalid/group\0\x80");
        body.extend(grouped);
        body.extend(text_frame("TPE1", 0, b"Example Artist"));
        let mut tags = RawTags::default();
        parse_tag_body(&body, major, 0, &mut tags);
        assert_eq!(tags.all("title"), ["Jóga"], "v2.{major} flags={flags:#x}");
        assert_eq!(tags.first("artist"), Some("Example Artist"));
    }

    let mut truncated = text_frame("TIT2", 0x80, b"");
    truncated[9] = 0x41;
    truncated.extend(text_frame("TPE1", 0, b"Example Artist"));
    let mut tags = RawTags::default();
    parse_tag_body(&truncated, 4, 0, &mut tags);
    assert!(tags.all("title").is_empty());
    assert_eq!(tags.first("artist"), Some("Example Artist"));
}

fn mp3_audio_without_tags() -> Vec<u8> {
    let original = include_bytes!("../../tests/fixtures/track.mp3");
    let start =
        10 + syncsafe(&original[6..10]) as usize + if original[5] & 0x10 != 0 { 10 } else { 0 };
    let mut audio = original[start..].to_vec();
    if audio.len() >= 128 && &audio[audio.len() - 128..audio.len() - 125] == b"TAG" {
        audio.truncate(audio.len() - 128);
    }
    audio
}

#[test]
fn m0_audit_id3v1_text_keeps_latin1_names_utf8_compatibility_and_primary_tag_precedence() {
    let audio = mp3_audio_without_tags();
    let mut failures = Vec::new();
    for (encoding, title, artist, album) in [
        (
            "Latin-1",
            b"S\xf3ng".as_slice(),
            b"Bj\xf6rk".as_slice(),
            b"D\xe9but".as_slice(),
        ),
        (
            "UTF-8 compatibility",
            "Sóng".as_bytes(),
            "Björk".as_bytes(),
            "Début".as_bytes(),
        ),
    ] {
        for primary_title in [false, true] {
            let mut bytes = Vec::new();
            if primary_title {
                let body = text_frame("TIT2", 3, b"Preferred title");
                assert!(body.len() < 128);
                bytes.extend_from_slice(&[b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, body.len() as u8]);
                bytes.extend(body);
            }
            bytes.extend_from_slice(&audio);
            let mut tag = [0; 128];
            tag[..3].copy_from_slice(b"TAG");
            for (at, field) in [(3, title), (33, artist), (63, album)] {
                tag[at..at + field.len()].copy_from_slice(field);
            }
            tag[93..97].copy_from_slice(b"1993");
            tag[126] = 7; // v1.1 track number; preceding comment byte is zero.
            tag[127] = 17; // Rock
            bytes.extend(tag);
            let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
            let expected_title = if primary_title {
                "Preferred title"
            } else {
                "Sóng"
            };
            for (reader, tags) in [
                ("path", fixture.read().unwrap()),
                ("descriptor", fixture.read_from_file().unwrap()),
            ] {
                if tags.first("title") != Some(expected_title)
                    || tags.first("artist") != Some("Björk")
                    || tags.first("album") != Some("Début")
                {
                    failures.push(format!(
                        "{encoding} primary={primary_title}/{reader}: {:?}",
                        tags.fields
                    ));
                }
                assert_eq!(tags.first("date"), Some("1993"));
                assert_eq!(tags.first("tracknumber"), Some("7"));
                assert_eq!(tags.first("genre"), Some("Rock"));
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
                assert_eq!(catalog.tracks[0].track_no, Some(7));
                if catalog.artists[0].name != "Björk"
                    || catalog.releases[0].title != "Début"
                    || catalog.tracks[0].title != expected_title
                {
                    failures.push(format!("{encoding} primary={primary_title}/{reader}: names changed in the catalogue"));
                }
            }
            assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn legacy_comments_are_searchable_without_confusing_the_id3v11_track_number() {
    let audio = mp3_audio_without_tags();
    for (comment, track, primary, expected) in [
        (
            b"First pressing, notes included".as_slice(),
            None,
            false,
            "First pressing, notes included",
        ),
        (
            b"Pressage d'\xe9poque".as_slice(),
            Some(7),
            false,
            "Pressage d'époque",
        ),
        (b"Old pressing".as_slice(), Some(7), true, "Newer note"),
    ] {
        let mut bytes = Vec::new();
        if primary {
            let body = text_frame("COMM", 3, b"eng\0Newer note");
            bytes.extend_from_slice(&[b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, body.len() as u8]);
            bytes.extend(body);
        }
        bytes.extend_from_slice(&audio);
        let mut footer = [0; 128];
        footer[..3].copy_from_slice(b"TAG");
        footer[97..97 + comment.len()].copy_from_slice(comment);
        if let Some(track) = track {
            footer[126] = track;
        }
        bytes.extend(footer);
        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);

        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.first("comment"), Some(expected));
            assert_eq!(tags.all("comment").len(), 1);
            assert_eq!(tags.first("tracknumber"), track.map(|_| "7"));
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
                vec![],
                1,
                &[],
            );
            assert_eq!(catalog.matching_comments(expected), [(0, expected)]);
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
}

#[test]
fn id3v1_supplies_a_track_position_when_id3v2_only_declares_the_total() {
    let audio = mp3_audio_without_tags();
    let mut footer = [0; 128];
    footer[..3].copy_from_slice(b"TAG");
    footer[126] = 7;

    for (primary, expected) in [("/12", 7), ("0/12", 0), ("3/12", 3)] {
        let body = text_frame("TRCK", 0, primary.as_bytes());
        let mut bytes = vec![b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, body.len() as u8];
        bytes.extend(body);
        bytes.extend_from_slice(&audio);
        bytes.extend_from_slice(&footer);
        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);

        let tags = fixture.read().unwrap();
        assert_eq!(tags.first("tracknumber"), Some(primary));
        assert_eq!(
            crate::text::first_track_number(tags.all("tracknumber")),
            Some(expected)
        );
        assert_eq!(
            tags.all("tracknumber").len(),
            if expected == 7 { 2 } else { 1 }
        );
    }
}

#[test]
fn m0_audit_id3_described_text_never_promotes_descriptors_to_comments_or_lyrics() {
    fn encoded(text: &str, encoding: u8, big_endian: bool) -> Vec<u8> {
        if matches!(encoding, 0 | 3) {
            return text.as_bytes().to_vec(); // This matrix uses ASCII body/descriptor text.
        }
        let mut bytes = if encoding == 1 {
            if big_endian {
                vec![0xfe, 0xff]
            } else {
                vec![0xff, 0xfe]
            }
        } else {
            Vec::new()
        };
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&if big_endian {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            });
        }
        bytes
    }
    let audio = mp3_audio_without_tags();
    let mut failures = Vec::new();
    for major in [3, 4] {
        for (encoding, big_endian) in [(0, false), (1, false), (1, true), (2, true), (3, false)] {
            if major == 3 && encoding > 1 {
                continue;
            }
            for descriptor in ["", "Translation"] {
                // None deliberately omits the required descriptor terminator.
                for text in [None, Some(""), Some("Line one\nLine two")] {
                    for (id, key) in [("COMM", "comment"), ("USLT", "lyrics")] {
                        let mut content = b"eng".to_vec();
                        content.extend(encoded(descriptor, encoding, big_endian));
                        if let Some(text) = text {
                            content.extend(if matches!(encoding, 1 | 2) {
                                vec![0, 0]
                            } else {
                                vec![0]
                            });
                            content.extend(encoded(text, encoding, big_endian));
                        }
                        let body = text_frame(id, encoding, &content);
                        assert!(body.len() < 128);
                        let mut bytes =
                            vec![b'I', b'D', b'3', major, 0, 0, 0, 0, 0, body.len() as u8];
                        bytes.extend(body);
                        bytes.extend_from_slice(&audio);
                        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
                        let expected = text.filter(|text| !text.is_empty());
                        for (reader, tags) in [
                            ("path", fixture.read().unwrap()),
                            ("descriptor", fixture.read_from_file().unwrap()),
                        ] {
                            if tags.first(key) != expected {
                                failures.push(format!("v{major} encoding={encoding} BE={big_endian} {id} descriptor={descriptor:?} body={text:?}/{reader}: {:?}", tags.first(key)));
                            }
                        }
                        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_id3_genre_escapes_keep_literal_local_genres() {
    let audio = mp3_audio_without_tags();
    let mut failures = Vec::new();
    for (value, expected) in [
        (
            "((I can figure out any genre)",
            vec!["(I can figure out any genre)"],
        ),
        ("(55)((I think...)", vec!["Dream", "(I think...)"]),
        ("(17)", vec!["Rock"]),
        ("(RX)(CR)", vec!["Remix", "Cover"]),
        ("(Live)", vec!["(Live)"]),
        ("(Local Scene) Metal", vec!["(Local Scene) Metal"]),
        ("(17)(Live)", vec!["Rock", "(Live)"]),
        ("Post-Rock", vec!["Post-Rock"]),
        ("(17)Rock", vec!["Rock"]),
        ("(8)(32)", vec!["Jazz", "Classical"]),
    ] {
        let mut body = text_frame("TIT2", 0, b"Title");
        body.extend(text_frame("TPE1", 0, b"Artist"));
        body.extend(text_frame("TALB", 0, b"Album"));
        body.extend(text_frame("TCON", 0, value.as_bytes()));
        assert!(body.len() < 128);
        let mut bytes = vec![b'I', b'D', b'3', 3, 0, 0, 0, 0, 0, body.len() as u8];
        bytes.extend(body);
        bytes.extend_from_slice(&audio);
        let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
        for (reader, tags) in [
            ("path", fixture.read().unwrap()),
            ("descriptor", fixture.read_from_file().unwrap()),
        ] {
            if tags.all("genre") != expected {
                failures.push(format!(
                    "{value:?}/{reader}: {:?} rather than {expected:?}",
                    tags.all("genre")
                ));
            }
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
            let actual: std::collections::BTreeSet<_> = catalog
                .genres
                .iter()
                .map(|genre| genre.name.as_str())
                .collect();
            let expected: std::collections::BTreeSet<_> = expected.iter().copied().collect();
            if actual != expected {
                failures.push(format!(
                    "{value:?}/{reader}: catalogue genres {actual:?} rather than {expected:?}"
                ));
            }
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_id3_label_lists_keep_slots_before_general_text_cleanup() {
    fn encoded(values: &[&str], encoding: u8, big_endian: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                bytes.extend(if matches!(encoding, 1 | 2) {
                    vec![0, 0]
                } else {
                    vec![0]
                });
            }
            if encoding == 1 {
                bytes.extend(if big_endian {
                    [0xfe, 0xff]
                } else {
                    [0xff, 0xfe]
                });
            }
            if matches!(encoding, 0 | 3) {
                bytes.extend_from_slice(value.as_bytes());
            } else {
                for unit in value.encode_utf16() {
                    bytes.extend(if big_endian {
                        unit.to_be_bytes()
                    } else {
                        unit.to_le_bytes()
                    });
                }
            }
        }
        bytes
    }
    fn syncsafe_size(size: usize) -> [u8; 4] {
        [
            ((size >> 21) & 127) as u8,
            ((size >> 14) & 127) as u8,
            ((size >> 7) & 127) as u8,
            (size & 127) as u8,
        ]
    }
    fn frame(id: &str, values: &[&str], encoding: u8, big_endian: bool) -> Vec<u8> {
        let mut bytes = text_frame(id, encoding, &encoded(values, encoding, big_endian));
        let size = bytes.len() - 10;
        bytes[4..8].copy_from_slice(&syncsafe_size(size));
        bytes
    }
    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";
    let original = include_bytes!("../../tests/fixtures/track.mp3");
    let start =
        10 + syncsafe(&original[6..10]) as usize + if original[5] & 0x10 != 0 { 10 } else { 0 };
    let mut audio = original[start..].to_vec();
    if audio.len() >= 128 && &audio[audio.len() - 128..audio.len() - 125] == b"TAG" {
        audio.truncate(audio.len() - 128);
    }
    let mut failures = Vec::new();
    for (encoding, big_endian) in [(0, false), (1, false), (1, true), (2, true), (3, false)] {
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
                "empty first name",
                vec!["", "Second"],
                vec![A, B],
                vec![("Second", Some(B))],
            ),
            (
                "repeated names",
                vec!["First", "First", "Second"],
                vec![A, B, C],
                vec![("First", Some(A)), ("Second", Some(C))],
            ),
            (
                "repeated IDs",
                vec!["First", "Second", "Third"],
                vec![A, A, C],
                vec![("First", Some(A)), ("Second", Some(A)), ("Third", Some(C))],
            ),
        ] {
            let mut body = frame("TIT2", &["Song"], encoding, big_endian);
            body.extend(frame("TALB", &["Album"], encoding, big_endian));
            body.extend(frame("TPE1", &["Artist"], encoding, big_endian));
            body.extend(frame("TPUB", &labels, encoding, big_endian));
            let mut description = vec!["MusicBrainz Label Id"];
            description.extend(ids);
            body.extend(frame("TXXX", &description, encoding, big_endian));
            body.extend(frame(
                "TXXX",
                &["Note", "", " Visible "],
                encoding,
                big_endian,
            ));
            body.extend(frame("TXXX", &["", "Ignored text"], encoding, big_endian));
            body.extend(frame(
                "TXXX",
                &["", "artist", "Also ignored"],
                encoding,
                big_endian,
            ));
            let mut bytes = b"ID3\x04\0\0".to_vec();
            bytes.extend(syncsafe_size(body.len()));
            bytes.extend(body);
            bytes.extend_from_slice(&audio);
            let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
            for (reader, tags) in [
                ("path", fixture.read().unwrap()),
                ("descriptor", fixture.read_from_file().unwrap()),
            ] {
                assert_eq!(tags.all("artist"), ["Artist"]);
                assert_eq!(tags.all("note"), ["Visible"]);
                assert!(
                    !tags.fields.contains_key(""),
                    "other TXXX semantics stay unchanged"
                );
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
                    failures.push(format!("{name} enc={encoding} BE={big_endian}/{reader}: {actual:?} rather than {expected:?}"));
                }
            }
            assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_ufid_owner_namespaces_do_not_invent_or_replace_recording_identities() {
    fn frame(major: u8, id: &str, payload: &[u8]) -> Vec<u8> {
        let mut bytes = id.as_bytes().to_vec();
        let size = payload.len() as u32;
        if major == 2 {
            bytes.extend_from_slice(&size.to_be_bytes()[1..]);
        } else {
            bytes.extend_from_slice(&if major == 4 {
                [
                    ((size >> 21) & 0x7f) as u8,
                    ((size >> 14) & 0x7f) as u8,
                    ((size >> 7) & 0x7f) as u8,
                    (size & 0x7f) as u8,
                ]
            } else {
                size.to_be_bytes()
            });
            bytes.extend_from_slice(&[0, 0]);
        }
        bytes.extend_from_slice(payload);
        bytes
    }
    fn identified_frame(major: u8, owner: &str, identity: &str) -> Vec<u8> {
        let mut payload = owner.as_bytes().to_vec();
        payload.push(0);
        payload.extend_from_slice(identity.as_bytes());
        frame(major, if major == 2 { "UFI" } else { "UFID" }, &payload)
    }
    const RECORDINGS: [&str; 2] = [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
    ];
    const PRIVATE: &str = "99999999-9999-4999-8999-999999999999";
    let audio = mp3_audio_without_tags();
    let mut failures = Vec::new();
    for major in [2, 3, 4] {
        let mut cases = Vec::new();
        for owner in [
            "http://musicbrainz.org",
            "https://musicbrainz.org",
            "http://musicbrainz.org/",
            "https://musicbrainz.org/",
            "HTTP://MUSICBRAINZ.ORG",
        ] {
            cases.push((owner, None, true));
        }
        for owner in [
            "https://example.org/musicbrainz",
            "http://musicbrainz.org.example.org",
            "https://example.org/?database=musicbrainz",
        ] {
            for real_first in [None, Some(false), Some(true)] {
                cases.push((owner, real_first, false));
            }
        }
        for (owner, real_first, legitimate) in cases {
            let mut scanned = Vec::new();
            for (index, recording) in RECORDINGS.iter().enumerate() {
                let expected = (legitimate || real_first.is_some()).then_some(*recording);
                let mut body = Vec::new();
                for (id, value) in [
                    (
                        if major == 2 { "TT2" } else { "TIT2" },
                        format!("Song {index}"),
                    ),
                    (if major == 2 { "TP1" } else { "TPE1" }, "Artist".into()),
                    (if major == 2 { "TAL" } else { "TALB" }, "Album".into()),
                ] {
                    let mut payload = vec![0];
                    payload.extend_from_slice(value.as_bytes());
                    body.extend(frame(major, id, &payload));
                }
                if real_first == Some(true) {
                    body.extend(identified_frame(major, "http://musicbrainz.org", recording));
                }
                body.extend(identified_frame(
                    major,
                    owner,
                    if legitimate { recording } else { PRIVATE },
                ));
                if real_first == Some(false) {
                    body.extend(identified_frame(major, "http://musicbrainz.org", recording));
                }
                let size = body.len();
                let mut bytes = vec![
                    b'I',
                    b'D',
                    b'3',
                    major,
                    0,
                    0,
                    ((size >> 21) & 0x7f) as u8,
                    ((size >> 14) & 0x7f) as u8,
                    ((size >> 7) & 0x7f) as u8,
                    (size & 0x7f) as u8,
                ];
                bytes.extend(body);
                let audio_at = bytes.len();
                bytes.extend_from_slice(&audio);
                let fixture = super::super::test_support::BinaryFile::new("mp3", &bytes);
                for (reader, tags) in [
                    ("path", fixture.read().unwrap()),
                    ("descriptor", fixture.read_from_file().unwrap()),
                ] {
                    let actual: Vec<_> = tags
                        .all("musicbrainz_recordingid")
                        .iter()
                        .map(String::as_str)
                        .collect();
                    let wanted: Vec<_> = expected.into_iter().collect();
                    if actual != wanted {
                        failures.push(format!("v{major} {owner} real_first={real_first:?}/{reader}: {actual:?} instead of {wanted:?}"));
                    }
                    assert_eq!(tags.first("title"), Some(format!("Song {index}").as_str()));
                    assert_eq!(tags.first("artist"), Some("Artist"));
                    assert_eq!(tags.properties.codec, "mp3");
                    if reader == "path" {
                        scanned.push(crate::model::ScannedFile {
                            path: fixture.path().to_str().unwrap().into(),
                            size: bytes.len() as u64,
                            mtime: 1,
                            tags,
                            folder_cover: None,
                            sidecar: None,
                            integrity: None,
                            fingerprint: None,
                        });
                    }
                }
                let retained = std::fs::read(fixture.path()).unwrap();
                assert_eq!(retained, bytes);
                assert_eq!(&retained[audio_at..], audio.as_slice());
            }
            let catalog = crate::model::build(scanned, Vec::new(), 1, &[]);
            let wanted: Vec<_> = RECORDINGS
                .iter()
                .map(|id| (legitimate || real_first.is_some()).then_some(*id))
                .collect();
            let actual: Vec<_> = catalog
                .tracks
                .iter()
                .map(|track| track.mbid.as_deref())
                .collect();
            if catalog.recordings.len() != 2 || actual != wanted {
                failures.push(format!("v{major} {owner} real_first={real_first:?}: catalogue recording count {} and track identities {actual:?} instead of 2 and {wanted:?}", catalog.recordings.len()));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
