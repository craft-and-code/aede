use super::*;

fn box_with(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn data_box(data_type: u32, payload: &[u8]) -> Vec<u8> {
    let mut inner = data_type.to_be_bytes().to_vec();
    inner.extend_from_slice(&0u32.to_be_bytes()); // locale
    inner.extend_from_slice(payload);
    box_with(b"data", &inner)
}

fn freeform(name: &str, value: &str) -> Vec<u8> {
    typed_freeform(name, 1, value.as_bytes())
}

fn typed_freeform(name: &str, data_type: u32, value: &[u8]) -> Vec<u8> {
    freeform_data(name, &data_box(data_type, value))
}

fn freeform_data(name: &str, data: &[u8]) -> Vec<u8> {
    let mut payload = box_with(b"mean", b"\0\0\0\0com.apple.iTunes");
    payload.extend(box_with(
        b"name",
        &[&b"\0\0\0\0"[..], name.as_bytes()].concat(),
    ));
    payload.extend_from_slice(data);
    box_with(b"----", &payload)
}

#[test]
fn text_atoms() {
    let mut ilst = box_with(b"\xa9nam", &data_box(1, b"So What"));
    ilst.extend(box_with(b"\xa9ART", &data_box(1, "Björk".as_bytes())));
    ilst.extend(box_with(b"\xa9alb", &data_box(1, b"Kind of Blue")));
    let mut tags = RawTags::default();
    read_ilst(&ilst, &mut tags);
    assert_eq!(tags.first("title"), Some("So What"));
    assert_eq!(tags.first("artist"), Some("Björk"));
    assert_eq!(tags.first("album"), Some("Kind of Blue"));
}

#[test]
fn track_number_and_total() {
    let payload = [0u8, 0, 0, 3, 0, 9, 0, 0];
    let ilst = box_with(b"trkn", &data_box(0, &payload));
    let mut tags = RawTags::default();
    read_ilst(&ilst, &mut tags);
    assert_eq!(tags.first("tracknumber"), Some("3"));
    assert_eq!(tags.first("tracktotal"), Some("9"));
}

#[test]
fn cover_art_detected() {
    let ilst = box_with(b"covr", &data_box(13, &[0xFF, 0xD8]));
    let mut tags = RawTags::default();
    read_ilst(&ilst, &mut tags);
    assert!(tags.has_embedded_art);
}

#[test]
fn freeform_atom_musicbrainz() {
    let mut payload = box_with(b"mean", b"\0\0\0\0com.apple.iTunes");
    payload.extend(box_with(b"name", b"\0\0\0\0MusicBrainz Album Id"));
    payload.extend(data_box(1, b"abc-123"));
    let ilst = box_with(b"----", &payload);
    let mut tags = RawTags::default();
    read_ilst(&ilst, &mut tags);
    assert_eq!(tags.first("musicbrainz_albumid"), Some("abc-123"));

    let mut tags = RawTags::default();
    let mut first = freeform("LABEL", "First");
    first.extend(freeform("LABEL", "Second"));
    first.extend(freeform("MusicBrainz Label Id", ""));
    first.extend(freeform("MusicBrainz Label Id", "second-id"));
    read_ilst(&first, &mut tags);
    assert_eq!(tags.all("label"), ["First", "Second"]);
    assert_eq!(tags.all("musicbrainz_labelid"), ["", "second-id"]);

    let mut tags = RawTags::default();
    let mut first = freeform("LABEL", "First");
    first.extend(freeform("MusicBrainz Label Id", "first-id"));
    first.extend(freeform("MusicBrainz Label Id", "orphan-id"));
    read_ilst(&first, &mut tags);
    let mut second = freeform("LABEL", "Second");
    second.extend(freeform("MusicBrainz Label Id", "second-id"));
    read_ilst(&second, &mut tags);
    assert_eq!(tags.all("label"), ["First", "", "Second"]);
    assert_eq!(
        tags.all("musicbrainz_labelid"),
        ["first-id", "orphan-id", "second-id"]
    );
}

#[test]
fn freeform_release_track_identity_does_not_replace_recording_identity() {
    const RECORDING: &str = "11111111-1111-4111-8111-111111111111";
    const PLACEMENT: &str = "22222222-2222-4222-8222-222222222222";
    for description in ["MUSICBRAINZ_RELEASETRACKID", "MusicBrainz Release Track Id"] {
        for recording_first in [false, true] {
            let mut entries = [
                (description, PLACEMENT),
                ("MusicBrainz Track Id", RECORDING),
            ];
            if recording_first {
                entries.reverse();
            }
            let ilst: Vec<u8> = entries
                .into_iter()
                .flat_map(|(name, value)| {
                    let mut payload = box_with(b"mean", b"\0\0\0\0com.apple.iTunes");
                    payload.extend(box_with(
                        b"name",
                        &[&b"\0\0\0\0"[..], name.as_bytes()].concat(),
                    ));
                    payload.extend(data_box(1, value.as_bytes()));
                    box_with(b"----", &payload)
                })
                .collect();
            let mut tags = RawTags::default();
            read_ilst(&ilst, &mut tags);
            assert_eq!(tags.all("musicbrainz_recordingid"), [RECORDING]);
            assert_eq!(tags.all("musicbrainz_trackid"), [PLACEMENT]);
        }
    }
}

#[test]
fn mvhd_version_0() {
    let mut payload = vec![0u8, 0, 0, 0]; // version 0 + flags
    payload.extend_from_slice(&0u32.to_be_bytes()); // creation
    payload.extend_from_slice(&0u32.to_be_bytes()); // modification
    payload.extend_from_slice(&1000u32.to_be_bytes()); // timescale
    payload.extend_from_slice(&2500u32.to_be_bytes()); // duration
    let mut tags = RawTags::default();
    read_mvhd(&payload, &mut tags);
    assert_eq!(tags.properties.duration_ms, Some(2500));
}

#[test]
fn movie_headers_with_undefined_durations_or_versions_keep_the_duration_unknown() {
    for (version, width, timescale, duration) in [
        (0, 4, 1_000u32, u64::from(u32::MAX)),
        (1, 8, 1_000, u64::MAX),
        (2, 4, 1_000, 30_000),
    ] {
        let mut header = vec![version, 0, 0, 0];
        header.extend(vec![0; width * 2]);
        header.extend(timescale.to_be_bytes());
        header.extend(&duration.to_be_bytes()[8 - width..]);
        let mut movie = box_with(b"mvhd", &header);
        movie.extend(track_with_handler(b"soun", b"mp4a", &[0; 28]));
        movie.extend(track_with_handler(b"vide", b"avc1", &[0; 78]));
        let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
        bytes.extend(box_with(b"moov", &movie));
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        let tags = fixture.read().unwrap();
        assert_eq!(tags.properties.duration_ms, None, "mvhd version {version}");
        assert_eq!(tags.properties.bitrate_kbps, None, "mvhd version {version}");
        let mut file = File::open(fixture.path()).unwrap();
        assert_eq!(
            video_duration(&mut file, bytes.len() as u64).unwrap(),
            None,
            "mvhd version {version}"
        );
    }
}

#[test]
fn long_mp4_durations_do_not_overflow_during_unit_conversion() {
    for (timescale, duration, expected) in [
        (1000u32, u64::MAX / 2, Some(u64::MAX / 2)),
        (1, u64::MAX / 2, None),
    ] {
        let mut payload = vec![1, 0, 0, 0];
        payload.extend_from_slice(&[0; 16]);
        payload.extend_from_slice(&timescale.to_be_bytes());
        payload.extend_from_slice(&duration.to_be_bytes());
        let mut tags = RawTags::default();
        read_mvhd(&payload, &mut tags);
        assert_eq!(tags.properties.duration_ms, expected);
    }
}

#[test]
fn invalid_extended_mp4_box_sizes_are_refused_without_a_panic() {
    for declared in [8u64, 12, u64::MAX] {
        let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(b"mvhd");
        bytes.extend_from_slice(&declared.to_be_bytes());
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        assert!(matches!(fixture.read(), Err(TagError::Malformed(_))));
    }
}

fn track_with_handler(handler: &[u8; 4], format: &[u8; 4], sample_entry: &[u8]) -> Vec<u8> {
    let mut description = vec![0, 0, 0, 0, 0, 0, 0, 1];
    description.extend(box_with(format, sample_entry));
    let table = box_with(b"stbl", &box_with(b"stsd", &description));
    let mut media = vec![0; 8];
    media.extend(handler);
    media.extend([0; 12]);
    media.push(0); // empty handler name
    let mut body = box_with(b"hdlr", &media);
    body.extend(box_with(b"minf", &table));
    box_with(b"trak", &box_with(b"mdia", &body))
}

#[test]
fn video_tracks_do_not_replace_the_audio_stream_properties() {
    let mut audio = vec![0; 28];
    audio[6..8].copy_from_slice(&1u16.to_be_bytes()); // data reference index
    audio[16..18].copy_from_slice(&2u16.to_be_bytes());
    audio[18..20].copy_from_slice(&24u16.to_be_bytes());
    audio[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
    let audio = track_with_handler(b"soun", b"alac", &audio);
    let mut video = vec![0; 78];
    video[6..8].copy_from_slice(&1u16.to_be_bytes());
    video[24..26].copy_from_slice(&16u16.to_be_bytes()); // width
    video[26..28].copy_from_slice(&16u16.to_be_bytes()); // height
    let video = track_with_handler(b"vide", b"avc1", &video);
    for tracks in [[&audio, &video], [&video, &audio]] {
        let mut movie = Vec::new();
        for track in tracks {
            movie.extend(track);
        }
        let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
        bytes.extend(box_with(b"moov", &movie));
        let fixture = super::super::test_support::BinaryFile::new("mp4", &bytes);
        let tags = fixture.read().unwrap();
        assert_eq!(tags.properties.codec, "alac");
        assert_eq!(tags.properties.sample_rate, Some(44_100));
        assert_eq!(tags.properties.bit_depth, Some(24));
        assert_eq!(tags.properties.channels, Some(2));
        assert!(tags.properties.lossless);
    }
}

#[test]
fn absent_and_unknown_mp4_audio_descriptions_are_not_classified_as_lossy() {
    for (audio_description, codec, lossless) in [
        (None, "", None),
        (Some(b"zzzz"), "zzzz", None),
        (Some(b"mp4a"), "aac", Some(false)),
        (Some(b"Opus"), "opus", Some(false)),
        (Some(b"alac"), "alac", Some(true)),
    ] {
        let mut movie = track_with_handler(b"vide", b"avc1", &[0; 78]);
        if let Some(format) = audio_description {
            movie.extend(track_with_handler(b"soun", format, &[0; 28]));
        }
        let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
        bytes.extend(box_with(b"moov", &movie));
        let fixture = super::super::test_support::BinaryFile::new("mp4", &bytes);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(tags.properties.container, "mp4");
            assert_eq!(tags.properties.codec, codec);
            assert_eq!(tags.properties.known_losslessness(), lossless, "{codec}");
            if lossless.is_none() {
                let mut properties = tags.properties;
                properties.bitrate_kbps = Some(320);
                assert_eq!(
                    crate::stats::quality_tier(&properties),
                    crate::stats::QualityTier::Unknown
                );
            }
        }
    }
}

#[test]
fn later_aac_tracks_cannot_inherit_pcm_precision_from_an_alac_track() {
    let bytes = include_bytes!("../../tests/fixtures/multi-audio.m4a.bin");
    let fixture = super::super::test_support::BinaryFile::new("m4a", bytes);
    for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "aac");
        assert!(!tags.properties.lossless);
        assert_eq!(tags.properties.channels, Some(1));
        assert_eq!(tags.properties.sample_rate, Some(44_100));
        assert_eq!(tags.properties.bit_depth, None);
    }
    assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
}

#[test]
fn later_aac_tracks_cannot_inherit_the_previous_alac_bitrate() {
    let bytes = include_bytes!("../../tests/fixtures/multi-audio.m4a.bin");
    let fixture = super::super::test_support::BinaryFile::new("m4a", bytes);
    for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "aac");
        // AAC has no parsed bitrate here: retain the ordinary file-size/time
        // fallback rather than an ALAC cookie describing a different stream.
        let milliseconds = tags.properties.duration_ms.unwrap();
        assert_eq!(
            tags.properties.bitrate_kbps,
            Some((bytes.len() as u64 * 8 / milliseconds) as u32)
        );
    }
}

#[test]
fn ac3_describes_a_film_only_when_it_is_the_sound_that_plays() {
    let sound = |format: &[u8; 4], channels: u16| {
        let mut entry = vec![0; 28];
        entry[16..18].copy_from_slice(&channels.to_be_bytes());
        entry[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
        track_with_handler(b"soun", format, &entry)
    };
    for (first, second, codec, channels) in [
        (b"ac-3", b"ac-3", "ac3", 2),
        (b"ec-3", b"ac-3", "eac3", 2),
        (b"mp4a", b"ac-3", "aac", 2),
        (b"alac", b"ec-3", "alac", 2),
        (b"ac-3", b"mp4a", "aac", 6),
        (b"zzzz", b"ac-3", "ac3", 6),
    ] {
        let movie = [sound(first, 2), sound(second, 6)].concat();
        let mut bytes = box_with(b"ftyp", b"M4V \0\0\0\0");
        bytes.extend(box_with(b"moov", &movie));
        let fixture = super::super::test_support::BinaryFile::new("mp4", &bytes);
        let properties = fixture.read().unwrap().properties;
        assert_eq!(properties.codec, codec);
        assert_eq!(properties.channels, Some(channels), "{codec}");
    }
}

#[test]
fn short_audio_entries_cannot_borrow_sample_fields_from_bytes_outside_their_boundary() {
    let mut audio = vec![0; 28];
    audio[16..18].copy_from_slice(&2u16.to_be_bytes());
    audio[18..20].copy_from_slice(&24u16.to_be_bytes());
    audio[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
    for size in [0u32, 4, 8, 16, 24, 32, 36, 4096] {
        let mut description = vec![0, 0, 0, 0, 0, 0, 0, 1];
        description.extend(size.to_be_bytes());
        description.extend(b"alac");
        description.extend(&audio);
        let table = box_with(b"stbl", &box_with(b"stsd", &description));
        let mut handler = vec![0; 8];
        handler.extend(b"soun");
        handler.extend([0; 12]);
        let mut media = box_with(b"hdlr", &handler);
        media.extend(box_with(b"minf", &table));
        let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
        bytes.extend(box_with(
            b"moov",
            &box_with(b"trak", &box_with(b"mdia", &media)),
        ));
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        let tags = fixture.read().unwrap();
        assert_eq!(
            tags.properties.channels,
            (size >= 32).then_some(2),
            "entry size {size}"
        );
        assert_eq!(
            tags.properties.sample_rate,
            (size >= 36).then_some(48_000),
            "entry size {size}"
        );
        assert_eq!(
            tags.properties.bit_depth,
            (size >= 32).then_some(24),
            "entry size {size}"
        );
    }
}

#[test]
fn later_unknown_audio_descriptions_do_not_inherit_known_stream_properties() {
    let mut known = vec![0; 28];
    known[16..18].copy_from_slice(&2u16.to_be_bytes());
    known[18..20].copy_from_slice(&24u16.to_be_bytes());
    known[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
    let mut movie = track_with_handler(b"soun", b"alac", &known);
    movie.extend(track_with_handler(b"soun", b"zzzz", &[0; 28]));
    let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
    bytes.extend(box_with(b"moov", &movie));
    let fixture = super::super::test_support::BinaryFile::new("mp4", &bytes);
    let tags = fixture.read().unwrap();
    assert_eq!(tags.properties.codec, "zzzz");
    assert!(!tags.properties.lossless);
    assert_eq!(tags.properties.bit_depth, None);
    assert_eq!(tags.properties.channels, None);
    assert_eq!(tags.properties.sample_rate, None);
}

#[test]
fn alac_configuration_only_supplies_properties_to_an_alac_description() {
    let mut cookie = vec![0; 28];
    cookie[9] = 24;
    cookie[13] = 6;
    cookie[20..24].copy_from_slice(&900_000u32.to_be_bytes());
    cookie[24..28].copy_from_slice(&96_000u32.to_be_bytes());
    for format in [*b"mp4a", *b"Opus", *b"zzzz", *b"alac"] {
        let mut audio = vec![0; 28];
        audio[16..18].copy_from_slice(&2u16.to_be_bytes());
        audio[18..20].copy_from_slice(&16u16.to_be_bytes());
        audio[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
        audio.extend(box_with(b"alac", &cookie));
        let mut description = vec![0, 0, 0, 0, 0, 0, 0, 1];
        description.extend(box_with(&format, &audio));
        let mut tags = RawTags::default();
        read_stsd(&description, &mut tags);
        let alac = format == *b"alac";
        assert_eq!(tags.properties.bit_depth, alac.then_some(24), "{format:?}");
        assert_eq!(tags.properties.channels, Some(if alac { 6 } else { 2 }));
        assert_eq!(
            tags.properties.sample_rate,
            Some(if alac { 96_000 } else { 44_100 })
        );
        assert_eq!(tags.properties.bitrate_kbps, alac.then_some(900));
        assert_eq!(tags.properties.lossless, alac);
    }
}

#[test]
fn aac_rates_beyond_the_sample_entry_width_follow_the_decoder_config() {
    let bytes = include_bytes!("../../tests/fixtures/aac96.m4a.bin");
    let fixture = super::super::test_support::BinaryFile::new("m4a", bytes);
    for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "aac");
        assert_eq!(tags.properties.sample_rate, Some(96_000));
        assert_eq!(tags.properties.channels, Some(1));
        assert!(!tags.properties.lossless);
        assert_eq!(tags.first("title"), Some("Blue in Green"));
    }
    assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
}

fn aac_esds(config: &[u8], flags: u8, padded_size: bool, object: u8) -> Vec<u8> {
    fn descriptor(kind: u8, body: &[u8], padded: bool) -> Vec<u8> {
        assert!(body.len() < 128);
        let mut out = vec![kind];
        if padded {
            out.extend([0x80, 0x80, 0x80]);
        }
        out.push(body.len() as u8);
        out.extend(body);
        out
    }
    let mut decoder = vec![object, 0x15];
    decoder.extend([0; 11]);
    decoder.extend(descriptor(5, config, padded_size));
    let mut elementary = vec![0, 1, flags];
    if flags & 0x80 != 0 {
        elementary.extend([0, 2]);
    }
    if flags & 0x40 != 0 {
        elementary.extend([3, b'a', b'b', b'c']);
    }
    if flags & 0x20 != 0 {
        elementary.extend([0, 3]);
    }
    elementary.extend(descriptor(4, &decoder, padded_size));
    let mut esds = vec![0; 4];
    esds.extend(descriptor(3, &elementary, padded_size));
    esds
}

fn aac_description(esds: &[u8]) -> Vec<u8> {
    let mut entry = vec![0; 28];
    entry[6..8].copy_from_slice(&1u16.to_be_bytes());
    entry[16..18].copy_from_slice(&1u16.to_be_bytes());
    entry[18..20].copy_from_slice(&16u16.to_be_bytes());
    entry[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
    entry.extend(box_with(b"esds", esds));
    let mut out = vec![0, 0, 0, 0, 0, 0, 0, 1];
    out.extend(box_with(b"mp4a", &entry));
    out
}

fn config_bits(fields: &[(u32, u8)]) -> Vec<u8> {
    let mut out = Vec::<u8>::new();
    let mut at = 0usize;
    for &(value, width) in fields {
        for bit in (0..width).rev() {
            if at.is_multiple_of(8) {
                out.push(0);
            }
            out[at / 8] |= (((value >> bit) & 1) as u8) << (7 - at % 8);
            at += 1;
        }
    }
    out
}

#[test]
fn aac_frequency_descriptors_stay_bounded_and_keep_ordinary_output_rates() {
    let explicit = config_bits(&[(2, 5), (15, 4), (88_200, 24), (1, 4)]);
    let sbr = config_bits(&[(5, 5), (6, 4), (1, 4), (0, 4), (2, 5)]);
    let ps = config_bits(&[(29, 5), (6, 4), (1, 4), (0, 4), (2, 5)]);
    for (config, expected) in [
        (vec![0x10, 0x08], 96_000),
        (vec![0x10, 0x88], 88_200),
        (explicit, 88_200),
        (sbr, 96_000),
        (ps, 96_000),
        (vec![0x13, 0x08], 48_000), // HE-AAC core 24k must not replace output 48k.
        (vec![0x10], 48_000),
        (vec![0x16, 0x88], 48_000), // Reserved frequency index 13.
    ] {
        for flags in [0, 0xe0] {
            for padded in [false, true] {
                let esds = aac_esds(&config, flags, padded, 0x40);
                let mut tags = RawTags::default();
                read_stsd(&aac_description(&esds), &mut tags);
                assert_eq!(tags.properties.sample_rate, Some(expected));
                assert_eq!(tags.properties.channels, Some(1));
            }
        }
    }
    let esds = aac_esds(&[0x10, 0x08], 0xe0, true, 0x40);
    for end in 0..esds.len() {
        let mut tags = RawTags::default();
        read_stsd(&aac_description(&esds[..end]), &mut tags);
        assert_eq!(tags.properties.sample_rate, Some(48_000));
    }
    for invalid in [
        aac_esds(&[0x10, 0x08], 0, false, 0x69), // MPEG audio, not AAC.
        vec![0, 0, 0, 0, 3, 0x80, 0x80, 0x80, 0x80, 0],
    ] {
        let mut tags = RawTags::default();
        read_stsd(&aac_description(&invalid), &mut tags);
        assert_eq!(tags.properties.sample_rate, Some(48_000));
    }
    let mut description = aac_description(&[]);
    // A valid-looking ESDS outside the first sample entry is not its config.
    description.extend(box_with(b"esds", &aac_esds(&[0x10, 0x08], 0, false, 0x40)));
    let mut tags = RawTags::default();
    read_stsd(&description, &mut tags);
    assert_eq!(tags.properties.sample_rate, Some(48_000));
}

#[test]
fn lc_mono_catalogue_uses_codec_channels_instead_of_mp4_stereo_placeholder() {
    let bytes = include_bytes!("../../../aede-audio/tests/fixtures/native-aac/mono441.m4a");
    let fixture = super::super::test_support::BinaryFile::new("m4a", bytes);
    for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
        assert_eq!(tags.properties.codec, "aac");
        assert_eq!(tags.properties.sample_rate, Some(44_100));
        assert_eq!(tags.properties.channels, Some(1));
        assert_eq!(tags.properties.bit_depth, None);
    }
    assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
}

#[test]
fn explicit_lc_channels_replace_the_generic_stereo_sample_entry() {
    let mut description = aac_description(&aac_esds(&[0x11, 0x88], 0, false, 0x40));
    // The audio entry header is deliberately generic stereo, ASC is mono/48k.
    description[32..34].copy_from_slice(&2u16.to_be_bytes());
    let mut tags = RawTags::default();
    read_stsd(&description, &mut tags);
    assert_eq!(tags.properties.channels, Some(1));
    assert_eq!(tags.properties.sample_rate, Some(48000));
}

#[test]
fn m0_audit_mp4_sound_description_versions_do_not_promote_compatibility_constants_to_audio_properties()
 {
    // QuickTime SoundDescription v2 names these fields always3/always16/
    // always65536. They are not the v0/v1 channel count, precision and clock.
    // The pinned ISO-MP4 demuxer likewise reads v2's extended fields separately.
    let mut failures = Vec::new();
    for format in [*b"mp4a", *b"alac"] {
        for (version, extent) in [(0_u16, 28), (1, 44), (2, 64), (2, 28), (2, 63), (3, 64)] {
            let known = version <= 1;
            let mut entry = vec![0; if known { 28 } else { 64 }];
            entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
            entry[8..10].copy_from_slice(&version.to_be_bytes());
            if known {
                entry[16..18].copy_from_slice(&2_u16.to_be_bytes());
                entry[18..20].copy_from_slice(&24_u16.to_be_bytes());
                entry[24..28].copy_from_slice(&(48_000_u32 << 16).to_be_bytes());
                if version == 1 {
                    entry.extend_from_slice(&[0; 16]);
                }
            } else {
                entry[16..18].copy_from_slice(&3_u16.to_be_bytes());
                entry[18..20].copy_from_slice(&16_u16.to_be_bytes());
                entry[20..22].copy_from_slice(&(-2_i16).to_be_bytes());
                entry[24..28].copy_from_slice(&65_536_u32.to_be_bytes());
                entry[28..32].copy_from_slice(&72_u32.to_be_bytes());
                entry[32..40].copy_from_slice(&96_000_f64.to_be_bytes());
                entry[40..44].copy_from_slice(&6_u32.to_be_bytes());
                entry[44..48].copy_from_slice(&0x7f00_0000_u32.to_be_bytes());
                // The remaining const fields are zero for this compressed entry.
            }
            entry.truncate(extent);
            let mut bytes = box_with(b"ftyp", b"M4A \0\0\0\0");
            bytes.extend(box_with(
                b"moov",
                &track_with_handler(b"soun", &format, &entry),
            ));
            let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
            let mut file = File::open(fixture.path()).unwrap();
            for (reader, result) in [
                ("path", fixture.read()),
                ("descriptor", fixture.read_from_file()),
                ("native", read(&mut file, bytes.len() as u64)),
            ] {
                let tags = match result {
                    Ok(tags) => tags,
                    Err(_) if !known => continue,
                    Err(error) => panic!("{format:?} v{version}/{extent}/{reader}: {error}"),
                };
                let properties = &tags.properties;
                if known {
                    assert_eq!(properties.sample_rate, Some(48_000));
                    assert_eq!(properties.channels, Some(2));
                    assert_eq!(properties.bit_depth, (format == *b"alac").then_some(24));
                } else {
                    // This is a conservative admission check, not a request for
                    // a new v2 profile. Refusal or unknown fields are sufficient.
                    let complete = version == 2 && extent == 64;
                    let bad_rate = properties
                        .sample_rate
                        .is_some_and(|rate| !complete || rate != 96_000);
                    let bad_channels = properties
                        .channels
                        .is_some_and(|channels| !complete || channels != 6);
                    if bad_rate || bad_channels || properties.bit_depth.is_some() {
                        failures.push(format!(
                            "{format:?} v{version}/{extent}/{reader}: rate={:?} channels={:?} bits={:?}",
                            properties.sample_rate, properties.channels, properties.bit_depth
                        ));
                    }
                }
            }
            assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn replace_ilst(bytes: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        assert!(size >= 8 && at + size <= bytes.len());
        let kind: &[u8; 4] = bytes[at + 4..at + 8].try_into().unwrap();
        let body = &bytes[at + 8..at + size];
        match kind {
            b"ilst" => out.extend(box_with(kind, replacement)),
            b"moov" | b"udta" => out.extend(box_with(kind, &replace_ilst(body, replacement))),
            b"meta" => {
                let mut content = body[..4].to_vec();
                content.extend(replace_ilst(&body[4..], replacement));
                out.extend(box_with(kind, &content));
            }
            _ => out.extend_from_slice(&bytes[at..at + size]),
        }
        at += size;
    }
    out
}

fn media_end(original: &[u8]) -> usize {
    let mut at = 0;
    let mut media_end = 0;
    while at < original.len() {
        let size = u32::from_be_bytes(original[at..at + 4].try_into().unwrap()) as usize;
        if &original[at + 4..at + 8] == b"mdat" {
            media_end = at + size;
        }
        if &original[at + 4..at + 8] == b"moov" {
            assert_eq!(
                at, media_end,
                "fixture metadata follows its unchanged audio"
            );
            assert_eq!(at + size, original.len());
        }
        at += size;
    }
    assert!(media_end > 0);
    media_end
}

#[test]
fn m0_audit_mp4_utf16_text_preserves_unicode_graph_identity_and_lyrics() {
    fn encoded(text: &str, data_type: u32) -> Vec<u8> {
        if data_type == 2 {
            text.encode_utf16().flat_map(u16::to_be_bytes).collect()
        } else {
            text.as_bytes().to_vec()
        }
    }
    const TITLE: &str = "Jóga 🐦";
    const ARTIST: &str = "Älice 歌";
    const ALBUM: &str = "Édition 🌒";
    const LYRICS: &str = "[00:01.25]文字 🐦\n[00:02]End";
    const PRODUCER: &str = "Créateur 🐦";
    let original = include_bytes!("../../tests/fixtures/track.m4a");
    let media_end = media_end(original);
    let mut failures = Vec::new();
    for (case, data_type, expected_title, expected_lyrics, expected_producer) in [
        (
            "UTF-8 control",
            1,
            Some(TITLE),
            Some(LYRICS),
            Some(PRODUCER),
        ),
        ("UTF-16BE", 2, Some(TITLE), Some(LYRICS), Some(PRODUCER)),
        ("empty text", 2, None, None, None),
        (
            "odd final byte",
            2,
            Some(TITLE),
            Some(LYRICS),
            Some(PRODUCER),
        ),
        (
            "unpaired surrogate",
            2,
            Some("Unpaired � value"),
            Some(LYRICS),
            Some(PRODUCER),
        ),
    ] {
        let mut title = encoded(expected_title.unwrap_or(""), data_type);
        if case == "odd final byte" {
            title.push(0x41);
        } else if case == "unpaired surrogate" {
            let mut malformed = encoded("Unpaired ", 2);
            malformed.extend_from_slice(&0xd800u16.to_be_bytes());
            malformed.extend(encoded(" value", 2));
            title = malformed;
        }
        let mut ilst = box_with(b"\xa9nam", &data_box(data_type, &title));
        for (kind, value) in [
            (b"\xa9ART", ARTIST),
            (b"\xa9alb", ALBUM),
            (b"\xa9day", "2001"),
            (b"\xa9lyr", expected_lyrics.unwrap_or("")),
        ] {
            ilst.extend(box_with(
                kind,
                &data_box(data_type, &encoded(value, data_type)),
            ));
        }
        let mut freeform_body = box_with(b"mean", b"\0\0\0\0com.apple.iTunes");
        freeform_body.extend(box_with(b"name", b"\0\0\0\0PRODUCER"));
        freeform_body.extend(data_box(
            data_type,
            &encoded(expected_producer.unwrap_or(""), data_type),
        ));
        ilst.extend(box_with(b"----", &freeform_body));
        ilst.extend(box_with(b"tmpo", &data_box(21, &[0, 120])));
        ilst.extend(box_with(b"trkn", &data_box(0, &[0, 0, 0, 3, 0, 9, 0, 0])));
        let bytes = replace_ilst(original, &ilst);
        assert_eq!(&bytes[..media_end], &original[..media_end]);
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        for (reader, tags) in [
            ("path", fixture.read().unwrap()),
            ("descriptor", fixture.read_from_file().unwrap()),
        ] {
            for (key, wanted) in [
                ("title", expected_title),
                ("artist", Some(ARTIST)),
                ("album", Some(ALBUM)),
                ("date", Some("2001")),
                ("lyrics", expected_lyrics),
                ("producer", expected_producer),
            ] {
                if tags.first(key) != wanted {
                    failures.push(format!(
                        "{case}/{reader}: {key} {:?} instead of {wanted:?}",
                        tags.first(key)
                    ));
                }
            }
            assert_eq!(tags.first("bpm"), Some("120"));
            assert_eq!(tags.first("tracknumber"), Some("3"));
            assert_eq!(tags.first("tracktotal"), Some("9"));
            assert_eq!(tags.properties.codec, "alac");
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
            let track = &catalog.tracks[0];
            assert_eq!(track.track_no, Some(3));
            if expected_title.is_some_and(|title| track.title != title)
                || catalog.releases[0].title != ALBUM
                || catalog.releases[0].year != Some(2001)
                || catalog.find_artist(ARTIST).is_none()
                || expected_producer.is_some_and(|name| catalog.find_artist(name).is_none())
            {
                failures.push(format!(
                    "{case}/{reader}: selected text changed graph names/date"
                ));
            }
            let words = catalog.lyrics_of_track(track.id);
            let expected_lines = expected_lyrics.map(crate::lyrics::parse);
            if words.as_ref().map(|words| &words.lines) != expected_lines.as_ref() {
                failures.push(format!("{case}/{reader}: lyrics timing/words changed"));
            }
            let json = crate::store::to_json(&catalog);
            assert_eq!(
                crate::store::to_json(&crate::store::from_json(&json).unwrap()),
                json
            );
            let sqlite = fixture.path().with_file_name("catalog.sqlite3");
            crate::store::save_catalog_only(&catalog, &sqlite).unwrap();
            let indexed = crate::store::load_catalog_only(&sqlite).unwrap().unwrap();
            assert_eq!(crate::store::to_json(&indexed), json);
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_mp4_signed_and_unsigned_integer_atoms_keep_their_declared_value() {
    let mut failures = Vec::new();
    for (bytes, signed, unsigned) in [
        (&[0x00][..], "0", "0"),
        (&[0x7f][..], "127", "127"),
        (&[0x80][..], "-128", "128"),
        (&[0xff][..], "-1", "255"),
        (&[0x00, 0x78][..], "120", "120"),
        (&[0x7f, 0xff][..], "32767", "32767"),
        (&[0x80, 0x00][..], "-32768", "32768"),
        (&[0xff, 0xff][..], "-1", "65535"),
        (&[0x7f, 0xff, 0xff][..], "8388607", "8388607"),
        (&[0x80, 0x00, 0x00][..], "-8388608", "8388608"),
        (&[0xff, 0xff, 0xff][..], "-1", "16777215"),
        (&[0x7f, 0xff, 0xff, 0xff][..], "2147483647", "2147483647"),
        (&[0x80, 0x00, 0x00, 0x00][..], "-2147483648", "2147483648"),
        (&[0xff, 0xff, 0xff, 0xff][..], "-1", "4294967295"),
    ] {
        for (data_type, expected) in [(21, signed), (22, unsigned)] {
            for free in [false, true] {
                let item = if free {
                    typed_freeform("BPM", data_type, bytes)
                } else {
                    box_with(b"tmpo", &data_box(data_type, bytes))
                };
                let mut tags = RawTags::default();
                read_ilst(&item, &mut tags);
                if tags.first("bpm") != Some(expected) {
                    failures.push(format!(
                        "type={data_type} free={free} {bytes:02x?}: {:?}, expected {expected}",
                        tags.first("bpm")
                    ));
                }
            }
        }
    }
    for length in [0, 5, 6, 7, 8, 9, 16] {
        for data_type in [21, 22] {
            for free in [false, true] {
                let value = vec![1; length];
                let item = if free {
                    typed_freeform("BPM", data_type, &value)
                } else {
                    box_with(b"tmpo", &data_box(data_type, &value))
                };
                let mut ilst = item;
                ilst.extend(box_with(b"\xa9nam", &data_box(1, b"Retained title")));
                let mut tags = RawTags::default();
                read_ilst(&ilst, &mut tags);
                if tags.first("bpm").is_some() {
                    failures.push(format!("type={data_type} free={free} length={length}: malformed integer invented {:?}", tags.first("bpm")));
                }
                assert_eq!(tags.first("title"), Some("Retained title"));
            }
        }
    }
    let mut positional = typed_freeform("LABEL", 21, &[]);
    positional.extend(freeform("MusicBrainz Label Id", "missing-name-id"));
    positional.extend(freeform("LABEL", "Retained label"));
    positional.extend(freeform("MusicBrainz Label Id", "retained-id"));
    let mut tags = RawTags::default();
    read_ilst(&positional, &mut tags);
    assert_eq!(tags.all("label"), ["", "Retained label"]);
    assert_eq!(
        tags.all("musicbrainz_labelid"),
        ["missing-name-id", "retained-id"]
    );
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn mp4_compilation_flags_use_the_complete_integer() {
    let original = include_bytes!("../../tests/fixtures/track.m4a");
    for (data_type, value, expected) in [
        (0, &[1][..], true),
        (21, &[1][..], true),
        (21, &[0, 1][..], true),
        (22, &[0, 0, 0, 1][..], true),
        (22, &[0, 0, 0, 0][..], false),
        (21, &[1, 0, 0, 0, 0][..], false),
        (22, &[][..], false),
    ] {
        let mut ilst = box_with(b"\xa9nam", &data_box(1, b"Compilation track"));
        ilst.extend(box_with(b"\xa9alb", &data_box(1, b"Compilation witness")));
        ilst.extend(box_with(b"\xa9ART", &data_box(1, b"Example Artist")));
        ilst.extend(box_with(b"cpil", &data_box(data_type, value)));
        let bytes = replace_ilst(original, &ilst);
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        for tags in [fixture.read().unwrap(), fixture.read_from_file().unwrap()] {
            assert_eq!(
                tags.first("compilation"),
                expected.then_some("1"),
                "{data_type} {value:02x?}"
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
            assert_eq!(catalog.releases[0].is_compilation, expected);
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
}

#[test]
fn m0_audit_mp4_numeric_metadata_survives_real_audio_graph_and_store_round_trips() {
    let original = include_bytes!("../../tests/fixtures/track.m4a");
    let media_end = media_end(original);
    let mut failures = Vec::new();
    for (data_type, bpm, expected) in [
        (21, vec![0xff], Some("-1")),
        (22, vec![0x80], Some("128")),
        (21, vec![0, 120], Some("120")),
        (22, vec![0, 0, 0, 0], Some("0")),
        (21, vec![], None),
        (22, vec![1; 9], None),
    ] {
        let mut ilst = box_with(b"\xa9nam", &data_box(1, b"Numeric tags"));
        ilst.extend(box_with(b"\xa9ART", &data_box(1, b"Example Artist")));
        ilst.extend(box_with(b"\xa9alb", &data_box(1, b"Example Edition")));
        ilst.extend(box_with(b"tmpo", &data_box(data_type, &bpm)));
        ilst.extend(typed_freeform("DATE", 22, &[0x07, 0xd1]));
        let bytes = replace_ilst(original, &ilst);
        assert_eq!(
            &bytes[..media_end],
            &original[..media_end],
            "all encoded media and offsets remain original"
        );
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        for (reader, tags) in [
            ("path", fixture.read().unwrap()),
            ("descriptor", fixture.read_from_file().unwrap()),
        ] {
            if tags.first("bpm") != expected || tags.first("date") != Some("2001") {
                failures.push(format!(
                    "type={data_type}/{reader}: bpm={:?} date={:?}, expected {expected:?}/2001",
                    tags.first("bpm"),
                    tags.first("date")
                ));
            }
            assert_eq!(tags.properties.codec, "alac");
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
            if catalog.releases[0].year != Some(2001) {
                failures.push(format!(
                    "type={data_type}/{reader}: numeric DATE disappeared from catalogue"
                ));
            }
            assert_eq!(catalog.tracks[0].title, "Numeric tags");
            let json = crate::store::to_json(&catalog);
            assert_eq!(
                crate::store::to_json(&crate::store::from_json(&json).unwrap()),
                json
            );
            let sqlite = fixture.path().with_file_name("catalog.sqlite3");
            crate::store::save_catalog_only(&catalog, &sqlite).unwrap();
            assert_eq!(
                crate::store::to_json(&crate::store::load_catalog_only(&sqlite).unwrap().unwrap()),
                json
            );
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn m0_audit_mp4_metadata_atoms_never_admit_truncated_payloads() {
    let mut failures = Vec::new();
    for (kind, name, key, data_type, value) in [
        (*b"\xa9day", "DATE", "date", 22, &[0x07, 0xd1][..]),
        (*b"tmpo", "BPM", "bpm", 21, &[0, 120][..]),
        (*b"\xa9nam", "TITLE", "title", 1, &b"Fragment"[..]),
        (*b"\xa9lyr", "LYRICS", "lyrics", 2, &[0, b'A'][..]),
    ] {
        let complete = data_box(data_type, value);
        for declared in [
            complete.len() as u32 + 1,
            complete.len() as u32 + 2,
            u32::MAX,
        ] {
            for free in [false, true] {
                let mut broken = complete.clone();
                broken[..4].copy_from_slice(&declared.to_be_bytes());
                let item = if free {
                    freeform_data(name, &broken)
                } else {
                    box_with(&kind, &broken)
                };
                let mut ilst = box_with(b"\xa9ART", &data_box(1, b"Before artist"));
                ilst.extend(item);
                ilst.extend(box_with(b"\xa9alb", &data_box(1, b"After edition")));
                let mut tags = RawTags::default();
                read_ilst(&ilst, &mut tags);
                if tags.first(key).is_some() {
                    failures.push(format!(
                        "free={free} declared={declared} {key}: truncated value invented {:?}",
                        tags.first(key)
                    ));
                }
                assert_eq!(tags.first("artist"), Some("Before artist"));
                assert_eq!(tags.first("album"), Some("After edition"));
            }
        }
        let complete_item = box_with(&kind, &complete);
        for declared in [complete_item.len() as u32 + 1, u32::MAX] {
            let mut broken = complete_item.clone();
            broken[..4].copy_from_slice(&declared.to_be_bytes());
            let mut ilst = box_with(b"\xa9ART", &data_box(1, b"Before artist"));
            ilst.extend(broken);
            let mut tags = RawTags::default();
            read_ilst(&ilst, &mut tags);
            if tags.first(key).is_some() {
                failures.push(format!(
                    "outer declared={declared} {key}: out-of-parent item invented {:?}",
                    tags.first(key)
                ));
            }
            assert_eq!(tags.first("artist"), Some("Before artist"));
        }
        for free in [false, true] {
            let item = if free {
                typed_freeform(name, data_type, value)
            } else {
                complete_item.clone()
            };
            let mut tags = RawTags::default();
            read_ilst(&item, &mut tags);
            assert!(tags.first(key).is_some(), "complete metadata lost: {key}");
        }
    }
    for kind in [b"free", b"skip", b"junk"] {
        let mut values = box_with(kind, &[]);
        values.extend(data_box(22, &[0x07, 0xd1]));
        let mut tags = RawTags::default();
        read_ilst(&box_with(b"\xa9day", &values), &mut tags);
        if tags.first("date") != Some("2001") {
            failures.push(format!(
                "complete value after short unknown child lost: {kind:?}"
            ));
        }
    }
    // One bad trailing data child must not erase a preceding complete value.
    let mut values = data_box(1, b"Complete title");
    let mut broken = data_box(1, b"Unfinished title");
    let declared = broken.len() as u32 + 1;
    broken[..4].copy_from_slice(&declared.to_be_bytes());
    values.extend(&broken);
    let mut tags = RawTags::default();
    read_ilst(&box_with(b"\xa9nam", &values), &mut tags);
    if tags.all("title") != ["Complete title"] {
        failures.push(format!(
            "partial child altered a preceding value: {:?}",
            tags.all("title")
        ));
    }
    let mut label_values = data_box(1, b"Complete label");
    label_values.extend(&broken);
    let mut labels = freeform_data("LABEL", &label_values);
    labels.extend(freeform("MusicBrainz Label Id", "complete-id"));
    let mut tags = RawTags::default();
    read_ilst(&labels, &mut tags);
    if tags.all("label") != ["Complete label"] {
        failures.push(format!(
            "partial child altered a preceding free-form label: {:?}",
            tags.all("label")
        ));
    }
    assert_eq!(tags.all("musicbrainz_labelid"), ["complete-id"]);
    // A recognized but unusable label still owns its position beside its ID.
    for data in [broken, box_with(b"data", &[])] {
        let mut ilst = freeform_data("LABEL", &data);
        ilst.extend(freeform("MusicBrainz Label Id", "missing-name-id"));
        ilst.extend(freeform("LABEL", "Known label"));
        ilst.extend(freeform("MusicBrainz Label Id", "known-id"));
        let mut tags = RawTags::default();
        read_ilst(&ilst, &mut tags);
        if tags.all("label") != ["", "Known label"] {
            failures.push(format!(
                "invalid label child shifted positions: {:?}",
                tags.all("label")
            ));
        }
        assert_eq!(
            tags.all("musicbrainz_labelid"),
            ["missing-name-id", "known-id"]
        );
    }
    let mut covr = box_with(b"covr", &[]);
    covr[..4].copy_from_slice(&9u32.to_be_bytes());
    let mut tags = RawTags::default();
    read_ilst(&covr, &mut tags);
    if tags.has_embedded_art {
        failures.push("truncated outer item invented cover presence".into());
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn m0_audit_mp4_nested_extent_failures_do_not_invent_graph_dates() {
    let original = include_bytes!("../../tests/fixtures/track.m4a");
    let media_end = media_end(original);
    let mut failures = Vec::new();
    for case in [
        "ordinary child",
        "free-form child",
        "outer item",
        "complete control",
        "empty cover",
        "complete cover",
    ] {
        let mut value = data_box(22, &[0x07, 0xd1]);
        if case.ends_with("child") {
            value[..4].copy_from_slice(&20u32.to_be_bytes());
        }
        let mut item = if case == "empty cover" {
            box_with(b"covr", &data_box(13, &[]))
        } else if case == "complete cover" {
            box_with(
                b"covr",
                &data_box(
                    13,
                    include_bytes!("../../tests/fixtures/images/baseline.jpg"),
                ),
            )
        } else if case == "free-form child" {
            freeform_data("DATE", &value)
        } else {
            box_with(b"\xa9day", &value)
        };
        if case == "outer item" {
            let size = item.len() as u32 + 1;
            item[..4].copy_from_slice(&size.to_be_bytes());
        }
        let mut ilst = box_with(b"\xa9nam", &data_box(1, b"Retained title"));
        ilst.extend(box_with(b"\xa9ART", &data_box(1, b"Example Artist")));
        ilst.extend(box_with(b"\xa9alb", &data_box(1, b"Example Edition")));
        ilst.extend(box_with(b"\xa9lyr", &data_box(1, b"Retained lyrics")));
        ilst.extend(item);
        let bytes = replace_ilst(original, &ilst);
        assert_eq!(&bytes[..media_end], &original[..media_end]);
        let fixture = super::super::test_support::BinaryFile::new("m4a", &bytes);
        for (reader, tags) in [
            ("path", fixture.read().unwrap()),
            ("descriptor", fixture.read_from_file().unwrap()),
        ] {
            let expected = (case == "complete control").then_some("2001");
            if tags.first("date") != expected {
                failures.push(format!(
                    "{case}/{reader}: truncated DATE admitted as {:?}",
                    tags.first("date")
                ));
            }
            let expected_art = case == "complete cover";
            if tags.has_embedded_art != expected_art {
                failures.push(format!(
                    "{case}/{reader}: absent picture persisted as embedded art"
                ));
            }
            assert_eq!(tags.first("title"), Some("Retained title"));
            assert_eq!(tags.first("lyrics"), Some("Retained lyrics"));
            assert_eq!(tags.properties.codec, "alac");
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
            if catalog.releases[0].year != expected.map(|_| 2001) {
                failures.push(format!(
                    "{case}/{reader}: truncated metadata invented a catalogue year"
                ));
            }
            if catalog.files[0].has_embedded_art != expected_art {
                failures.push(format!(
                    "{case}/{reader}: catalogue retained a phantom picture"
                ));
            }
            assert_eq!(catalog.tracks[0].title, "Retained title");
            let json = crate::store::to_json(&catalog);
            assert_eq!(
                crate::store::to_json(&crate::store::from_json(&json).unwrap()),
                json
            );
            let sqlite = fixture.path().with_file_name("catalog.sqlite3");
            crate::store::save_catalog_only(&catalog, &sqlite).unwrap();
            assert_eq!(
                crate::store::to_json(&crate::store::load_catalog_only(&sqlite).unwrap().unwrap()),
                json
            );
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_mp4_artwork_presence_requires_complete_nonempty_data() {
    let mut failures = Vec::new();
    let mut partial = data_box(13, &[0xff, 0xd8]);
    let declared = partial.len() as u32 + 1;
    partial[..4].copy_from_slice(&declared.to_be_bytes());
    for (case, item) in [
        ("empty covr", box_with(b"covr", &[])),
        ("empty JPEG", box_with(b"covr", &data_box(13, &[]))),
        ("empty PNG", box_with(b"covr", &data_box(14, &[]))),
        ("truncated child", box_with(b"covr", &partial)),
        (
            "empty generic image",
            box_with(b"\xa9nam", &data_box(13, &[])),
        ),
    ] {
        let mut tags = RawTags::default();
        read_ilst(&item, &mut tags);
        if tags.has_embedded_art {
            failures.push(format!("{case}: absent picture reported as embedded art"));
        }
        // A later unusable entry must not clear an already present picture.
        let mut sequence = box_with(b"covr", &data_box(13, &[0xff, 0xd8]));
        sequence.extend(&item);
        let mut tags = RawTags::default();
        read_ilst(&sequence, &mut tags);
        assert!(tags.has_embedded_art, "valid preceding cover lost: {case}");
    }
    let mut padded = box_with(b"free", &[]);
    padded.extend(data_box(
        13,
        include_bytes!("../../tests/fixtures/images/baseline.jpg"),
    ));
    let mut tags = RawTags::default();
    read_ilst(&box_with(b"covr", &padded), &mut tags);
    assert!(
        tags.has_embedded_art,
        "complete cover following padding must remain present"
    );
    for (kind, image) in [
        (
            13,
            &include_bytes!("../../tests/fixtures/images/baseline.jpg")[..],
        ),
        (
            14,
            &include_bytes!("../../tests/fixtures/images/rgba.png")[..],
        ),
    ] {
        let mut tags = RawTags::default();
        read_ilst(&box_with(b"covr", &data_box(kind, image)), &mut tags);
        assert!(
            tags.has_embedded_art,
            "nonempty declared image data is still a presence hint"
        );
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}
