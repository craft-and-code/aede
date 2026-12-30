use super::test_support::Fixture;
use super::*;
use std::fs;

#[cfg(unix)]
#[test]
fn missing_record_during_final_admission_keeps_audio_unchanged() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let backup = fixture.0.join("backups");
    let original = fs::read(&path).unwrap();
    let revision = read(&path).unwrap().revision;
    let changes = Fields::from([("title".into(), vec!["Changed".into()])]);
    let prepared = Prepared::new(&path, &revision, &changes).unwrap();
    let mut checks = 0;
    let result = prepared.publish(&backup, || {
        checks += 1;
        if checks == 2 {
            let record = fs::read_dir(&backup)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| path.extension().is_some_and(|ext| ext == "json"))
                .unwrap();
            fs::remove_file(record).unwrap();
        }
        Ok(())
    });
    assert_eq!(checks, 2);
    assert!(result.is_err());
    assert_eq!(fs::read(path).unwrap(), original);
    assert_eq!(fs::read(backup.join(revision)).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn permission_revocation_after_staging_keeps_audio_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let path = fixture.path();
    let original = fs::read(&path).unwrap();
    let revision = read(&path).unwrap().revision;
    let changes = Fields::from([("title".into(), vec!["Changed".into()])]);
    let prepared = Prepared::new(&path, &revision, &changes).unwrap();
    let mut checks = 0;
    let result = prepared.publish(&fixture.0.join("backups"), || {
        checks += 1;
        if checks == 2 {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        }
        Ok(())
    });
    assert_eq!(checks, 2);
    assert!(result.is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(fs::metadata(&path).unwrap().permissions().readonly());
    assert_eq!(
        fs::read(fixture.0.join("backups").join(revision)).unwrap(),
        original
    );
}
#[test]
fn explicit_roundtrip_retains_audio_and_byte_exact_backup() {
    let f = Fixture::new();
    let path = f.path();
    let original = fs::read(&path).unwrap();
    let before = read(&path).unwrap();
    let fields = Fields::from([
        ("title".into(), vec!["Fixture song".into()]),
        ("track".into(), vec!["1/3".into()]),
        ("album_artist".into(), vec!["Fixture artist".into()]),
    ]);
    let stage = Prepared::new(&path, &before.revision, &fields).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    let after = stage.publish(&f.0.join("backups"), || Ok(())).unwrap();
    for (key, value) in fields {
        assert_eq!(after.fields.get(&key), Some(&value));
    }
    let receipt = fs::read_dir(f.0.join("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    let recovery: serde_json::Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    assert_eq!(recovery["original_path"], serde_json::json!(path));
    let id = recovery["operation_id"].as_str().unwrap();
    let backups = f.0.join("backups");
    assert_eq!(receipt, backups.join(format!("prepared-{id}.json")));
    assert_eq!(
        aede_file_edit::recovery::observe(&path, &backups, &before.revision, &after.revision)
            .unwrap(),
        aede_file_edit::recovery::Observed::Proposed
    );
    assert_eq!(recovery["original_sha256"], before.revision);
    assert_eq!(recovery["proposed_sha256"], after.revision);
    assert_eq!(
        fs::read(f.0.join("backups").join(before.revision)).unwrap(),
        original
    );
}
#[test]
fn stale_revision_and_cancelled_publication_leave_original_untouched() {
    let f = Fixture::new();
    let path = f.path();
    let before = read(&path).unwrap();
    let fields = Fields::from([("title".into(), vec!["New".into()])]);
    assert!(Prepared::new(&path, "stale", &fields).is_err());
    let stage = Prepared::new(&path, &before.revision, &fields).unwrap();
    assert!(
        stage
            .publish(&f.0.join("backups"), || Err("account changed".into()))
            .is_err()
    );
    assert_eq!(read(&path).unwrap().revision, before.revision);
}
#[test]
fn invalid_fields_and_number_pairs_do_not_touch_original() {
    let f = Fixture::new();
    let path = f.path();
    let before = read(&path).unwrap();
    for (key, value) in [
        ("track", "4/2"),
        ("disc", "0/1"),
        ("file_path", "elsewhere"),
        ("extra:NOT_A_SUPPORTED_KEY", "value"),
    ] {
        assert!(
            Prepared::new(
                &path,
                &before.revision,
                &Fields::from([(key.into(), vec![value.into()])])
            )
            .is_err()
        );
        assert_eq!(read(&path).unwrap().revision, before.revision);
    }
}

#[test]
fn music_container_edits_keep_every_encoded_packet_and_other_text_values() {
    for name in [
        "track.flac",
        "track.mp3",
        "track.m4a",
        "track.opus",
        "track.ogg",
    ] {
        let fixture = Fixture::new();
        let path = fixture.0.join(name);
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name),
            &path,
        )
        .unwrap();
        let before = read(&path).unwrap();
        let pictures = lofty::read_from_path(&path)
            .unwrap()
            .primary_tag()
            .map(|tag| tag.pictures().to_vec());
        let changed = Fields::from([("title".into(), vec!["Reviewed fixture title".into()])]);
        let prepared = Prepared::new(&path, &before.revision, &changed)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let after = prepared
            .publish(&fixture.0.join("backups"), || Ok(()))
            .unwrap();
        for (key, value) in &before.fields {
            if key != "title" {
                assert_eq!(after.fields.get(key), Some(value), "{name}: {key}");
            }
        }
        assert_eq!(
            lofty::read_from_path(&path)
                .unwrap()
                .primary_tag()
                .map(|tag| tag.pictures().to_vec()),
            pictures
        );
    }
}

#[test]
fn changes_after_preparation_and_symbolic_targets_are_refused() {
    let f = Fixture::new();
    let path = f.path();
    let before = read(&path).unwrap();
    let fields = Fields::from([("title".into(), vec!["Draft".into()])]);
    let prepared = Prepared::new(&path, &before.revision, &fields).unwrap();
    let mut externally_changed = std::fs::read(&path).unwrap();
    externally_changed[44] ^= 1;
    std::fs::write(&path, &externally_changed).unwrap();
    assert!(prepared.publish(&f.0.join("backups"), || Ok(())).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), externally_changed);
    #[cfg(unix)]
    {
        let link = f.0.join("link.wav");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read(&link).is_err());
    }
}

#[test]
fn extended_unknown_text_and_embedded_cover_survive_a_title_edit() {
    use lofty::{config::ParseOptions, file::AudioFile, flac::FlacFile};
    let fixture = Fixture::new();
    let path = fixture.0.join("covered.flac");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/track.flac"),
        &path,
    )
    .unwrap();
    let (_, mut tag) = open(&path).unwrap();
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[20, 40, 60]).unwrap();
    }
    let mut picture =
        lofty::picture::Picture::from_reader(&mut std::io::Cursor::new(bytes)).unwrap();
    picture.set_pic_type(lofty::picture::PictureType::CoverFront);
    tag.push_picture(picture.clone());
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    let mut native = FlacFile::read_from(
        &mut std::fs::File::open(&path).unwrap(),
        ParseOptions::default(),
    )
    .unwrap();
    native.vorbis_comments_mut().unwrap().insert(
        "CLIENT_PRIVATE_FIELD".into(),
        "Retain this unknown value".into(),
    );
    native.save_to_path(&path, WriteOptions::default()).unwrap();
    native
        .vorbis_comments_mut()
        .unwrap()
        .set_vendor("Unchanged container vendor".into());
    native
        .vorbis_comments_mut()
        .unwrap()
        .insert("ENCODER".into(), "Independent encoder tag".into());
    native
        .vorbis_comments_mut()
        .unwrap()
        .push("ARTIST".into(), "First additional artist".into());
    native
        .vorbis_comments_mut()
        .unwrap()
        .push("TITLE".into(), "Another old title".into());
    native
        .vorbis_comments_mut()
        .unwrap()
        .push("ARTIST".into(), "Second additional artist".into());
    native.save_to_path(&path, WriteOptions::default()).unwrap();
    let native = FlacFile::read_from(
        &mut std::fs::File::open(&path).unwrap(),
        ParseOptions::default(),
    )
    .unwrap();
    let original_comments = native.vorbis_comments().unwrap().clone();
    assert_eq!(
        original_comments.get("CLIENT_PRIVATE_FIELD"),
        Some("Retain this unknown value")
    );
    let before = read(&path).unwrap();
    let stage = Prepared::new(
        &path,
        &before.revision,
        &Fields::from([("title".into(), vec!["New title".into()])]),
    )
    .unwrap();
    stage
        .publish(&fixture.0.join("backups"), || Ok(()))
        .unwrap();
    let (_, after) = open(&path).unwrap();
    assert_eq!(after.pictures(), &[picture]);
    let native = FlacFile::read_from(
        &mut std::fs::File::open(&path).unwrap(),
        ParseOptions::default(),
    )
    .unwrap();
    assert_eq!(
        native
            .vorbis_comments()
            .unwrap()
            .get_all("ARTIST")
            .collect::<Vec<_>>(),
        original_comments.get_all("ARTIST").collect::<Vec<_>>()
    );
    assert_eq!(
        native.vorbis_comments().unwrap().get("ENCODER"),
        original_comments.get("ENCODER")
    );
    assert_eq!(
        native.vorbis_comments().unwrap().vendor(),
        original_comments.vendor()
    );
    assert_eq!(
        native
            .vorbis_comments()
            .unwrap()
            .get("CLIENT_PRIVATE_FIELD"),
        Some("Retain this unknown value")
    );
}

#[test]
fn ogg_edits_preserve_unknown_comments_vendor_and_all_untouched_value_order() {
    use lofty::{
        config::ParseOptions,
        file::AudioFile,
        ogg::{OpusFile, VorbisFile},
    };
    macro_rules! check {
        ($ty:ty,$name:literal) => {{
            let fixture = Fixture::new();
            let path = fixture.0.join($name);
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures")
                    .join($name),
                &path,
            )
            .unwrap();
            let mut file = <$ty>::read_from(
                &mut std::fs::File::open(&path).unwrap(),
                ParseOptions::default(),
            )
            .unwrap();
            let comments = file.vorbis_comments_mut();
            comments.set_vendor("Fixture container vendor".into());
            comments.insert(
                "CLIENT_UNKNOWN_COMMENT".into(),
                "Preserve raw unknown text".into(),
            );
            comments.insert("ENCODER".into(), "Independent encoder".into());
            comments.push("ARTIST".into(), "First extra artist".into());
            comments.push("TITLE".into(), "Additional old title".into());
            comments.push("ARTIST".into(), "Second extra artist".into());
            file.save_to_path(&path, WriteOptions::default()).unwrap();
            let before = <$ty>::read_from(
                &mut std::fs::File::open(&path).unwrap(),
                ParseOptions::default(),
            )
            .unwrap();
            let unchanged = |tag: &lofty::ogg::tag::VorbisComments| {
                tag.items()
                    .filter(|(name, _)| !name.eq_ignore_ascii_case("TITLE"))
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect::<Vec<_>>()
            };
            let snapshot = read(&path).unwrap();
            Prepared::new(
                &path,
                &snapshot.revision,
                &Fields::from([("title".into(), vec!["Reviewed title".into()])]),
            )
            .unwrap()
            .publish(&fixture.0.join("backups"), || Ok(()))
            .unwrap();
            let after = <$ty>::read_from(
                &mut std::fs::File::open(&path).unwrap(),
                ParseOptions::default(),
            )
            .unwrap();
            assert_eq!(
                unchanged(after.vorbis_comments()),
                unchanged(before.vorbis_comments())
            );
            assert_eq!(
                after.vorbis_comments().vendor(),
                before.vorbis_comments().vendor()
            );
        }};
    }
    check!(OpusFile, "track.opus");
    check!(VorbisFile, "track.ogg");
}

#[test]
fn movie_tag_edits_keep_audio_video_timing_and_complete_media_payloads() {
    let fixture = Fixture::new();
    let path = fixture.0.join("concert.mp4");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/tag-edit-fixtures/tag-edit-video.mp4"),
        &path,
    )
    .unwrap();
    let before = fs::read(&path).unwrap();
    let (snapshot, reason) = video_snapshot(&path).unwrap();
    assert!(reason.is_none(), "{:?}", reason);
    let duration =
        crate::tags::mp4::video_duration(&mut fs::File::open(&path).unwrap(), before.len() as u64)
            .unwrap();
    assert!(duration.is_some());
    let staged = Prepared::new(
        &path,
        &snapshot.revision,
        &Fields::from([
            ("title".into(), vec!["Reviewed concert".into()]),
            ("album".into(), vec!["Concert album".into()]),
        ]),
    )
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    let after = staged
        .publish(&fixture.0.join("backup"), || Ok(()))
        .unwrap();
    assert_eq!(after.fields["title"], vec!["Reviewed concert"]);
    assert_eq!(
        crate::tags::mp4::video_duration(
            &mut fs::File::open(&path).unwrap(),
            fs::metadata(&path).unwrap().len()
        )
        .unwrap(),
        duration
    );
    let good = mp4::digest(&path).unwrap();
    let mut modified = fs::read(&path).unwrap();
    let at = modified
        .windows(4)
        .position(|bytes| bytes == b"mdat")
        .unwrap()
        + 12;
    modified[at] ^= 1;
    fs::write(&path, &modified).unwrap();
    assert_ne!(mp4::digest(&path).unwrap(), good);
}
#[test]
fn unsupported_movies_stay_visible_but_have_no_invented_original_tags() {
    let fixture = Fixture::new();
    let path = fixture.0.join("concert.webm");
    fs::write(&path, b"\x1a\x45\xdf\xa3video fixture").unwrap();
    let (snapshot, reason) = video_snapshot(&path).unwrap();
    assert!(reason.is_some());
    assert!(snapshot.fields.is_empty());
    assert!(
        Prepared::new(
            &path,
            &snapshot.revision,
            &Fields::from([("title".into(), vec!["Changed".into()])])
        )
        .is_err()
    );
}

#[test]
fn movie_tags_follow_the_container_header_instead_of_an_extension_allowlist() {
    let fixture = Fixture::new();
    for extension in ["mov", "qt", "f4v", "3g2"] {
        let path = fixture.0.join(format!("concert.{extension}"));
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/tag-edit-fixtures/tag-edit-video.mp4"),
            &path,
        )
        .unwrap();
        let (snapshot, refusal) = video_snapshot(&path).unwrap();
        assert!(refusal.is_none(), "{extension}: {refusal:?}");
        let before = mp4::digest(&path).unwrap();
        let staged = Prepared::new(
            &path,
            &snapshot.revision,
            &Fields::from([("title".into(), vec!["Reviewed movie".into()])]),
        )
        .unwrap();
        staged
            .publish(&fixture.0.join("backup"), || Ok(()))
            .unwrap();
        assert_eq!(read(&path).unwrap().fields["title"], vec!["Reviewed movie"]);
        assert_eq!(mp4::digest(&path).unwrap(), before);
    }
}

#[test]
#[ignore = "explicit disposable tag-import throughput measurement"]
fn measure_large_tag_import() {
    let fixture = Fixture::new();
    let mut wav = fs::read(fixture.path()).unwrap();
    wav.resize(8 * 1024 * 1024 + 44, 0);
    let size = wav.len() as u32;
    wav[4..8].copy_from_slice(&(size - 8).to_le_bytes());
    wav[40..44].copy_from_slice(&(size - 44).to_le_bytes());
    let paths: Vec<_> = (0..16)
        .map(|n| fixture.0.join(format!("album-track-{n}.wav")))
        .collect();
    for path in &paths {
        fs::write(path, &wav).unwrap();
    }
    let mut times = Vec::new();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        for path in &paths {
            assert_eq!(read(path).unwrap().revision.len(), 64);
        }
        times.push(start.elapsed().as_millis());
    }
    times.sort();
    eprintln!(
        "tag-import: 16 files / 128 MiB, median {} ms, runs {times:?}",
        times[1]
    );
}

#[test]
fn matroska_webm_and_avi_edit_text_without_touching_any_stream() {
    let fixture = Fixture::new();
    for extension in ["mkv", "webm", "avi", "multichannel.mkv"] {
        let path = fixture.0.join(format!("concert.{extension}"));
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                "tests/tag-edit-fixtures/tag-edit-video.{extension}"
            )),
            &path,
        )
        .unwrap();
        let original = fs::read(&path).unwrap();
        let (snapshot, reason) = video_snapshot(&path).unwrap();
        assert!(reason.is_none(), "{extension}: {reason:?}");
        assert_eq!(snapshot.fields["title"], vec!["Synthetic movie"]);
        let changes = Fields::from([
            (
                "title".into(),
                vec!["Un titre révisé beaucoup plus long que le titre d’origine".into()],
            ),
            ("album_artist".into(), vec!["Artiste de l’album".into()]),
            (
                "composer".into(),
                vec!["Composer One".into(), "Composer Two".into()],
            ),
            ("track".into(), vec!["100/100".into()]),
            ("disc".into(), vec!["2/3".into()]),
            ("genre".into(), vec!["Rock".into()]),
        ]);
        let before = transaction::audio(&path).unwrap();
        let staged = Prepared::new(&path, &snapshot.revision, &changes).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        let saved = staged
            .publish(&fixture.0.join("backups"), || Ok(()))
            .unwrap();
        for (key, value) in changes {
            assert_eq!(saved.fields[&key], value, "{extension}: {key}");
        }
        if let Some(directory) = std::env::var_os("AEDE_TAG_MEDIA_ARTIFACT_DIR") {
            let directory = Path::new(&directory);
            fs::create_dir_all(directory).unwrap();
            fs::write(directory.join(format!("original.{extension}")), &original).unwrap();
            fs::copy(&path, directory.join(format!("edited.{extension}"))).unwrap();
        }
        if extension != "avi" {
            let scanned = crate::tags::read(&path).unwrap();
            assert_eq!(
                scanned.first("title"),
                saved.fields["title"].first().map(String::as_str),
                "{extension} scan after tag write"
            );
            if extension == "multichannel.mkv" {
                assert_eq!(scanned.properties.channels, Some(6));
                assert_eq!(scanned.properties.sample_rate, Some(96000));
                assert_eq!(scanned.properties.bit_depth, Some(24));
            }
        }
        assert_eq!(saved.fields["comment"], snapshot.fields["comment"]);
        assert_eq!(transaction::audio(&path).unwrap(), before);
        assert_eq!(
            fs::read(fixture.0.join("backups").join(snapshot.revision)).unwrap(),
            original
        );
        Prepared::new(
            &path,
            &saved.revision,
            &Fields::from([("title".into(), vec![]), ("track".into(), vec![])]),
        )
        .unwrap()
        .publish(&fixture.0.join("backups"), || Ok(()))
        .unwrap();
        let erased = read(&path).unwrap();
        assert!(erased.fields["title"].is_empty());
        assert!(erased.fields["track"].is_empty());
        assert_eq!(transaction::audio(&path).unwrap(), before);
    }
}
