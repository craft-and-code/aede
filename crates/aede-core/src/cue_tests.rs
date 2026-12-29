use super::*;

#[test]
fn malformed_metadata_is_diagnosed_only_for_single_ape_sheets() {
    let text = "TITLE \"\"\nFILE \"programme.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n";
    assert!(parse(text).unwrap().is_none());

    let ape = text.replace("programme.wav", "programme.ape");
    assert_eq!(parse(&ape).err(), Some("invalid CUE title or performer"));

    let multi = format!("{ape}FILE \"second.ape\" WAVE\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n");
    assert!(parse(&multi).unwrap().is_none());
}

#[test]
fn cue_does_not_index_a_source_that_changed_within_the_same_second() {
    let directory = crate::store_lock::test_support::Directory::new("cue_audio_stamp");
    let path = directory.path().join("programme.ape");
    let sheet = directory.path().join("disc.cue");
    let audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&path, audio).unwrap();
    let physical = fs::metadata(&path).unwrap();
    let fraction = crate::scan::cache_modification_fraction(&physical).unwrap();
    let source = ScannedFile {
        path: path.to_str().unwrap().into(),
        size: audio.len() as u64,
        mtime: crate::clock::mtime_seconds(&physical),
        tags: crate::tags::read(&path).unwrap(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let sheet_contents = || {
        parse("FILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n")
            .unwrap()
            .unwrap()
    };
    assert!(metadata(&sheet, sheet_contents(), &source, Some(fraction)).is_ok());
    assert!(
        metadata(
            &sheet,
            sheet_contents(),
            &source,
            Some((fraction + 1) % 1_000_000_000),
        )
        .is_err()
    );
}

#[test]
fn cue_releases_keep_the_position_of_inherited_label_ids() {
    let directory = crate::store_lock::test_support::Directory::new("cue_label_ids");
    let path = directory.path().join("programme.ape");
    let audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&path, audio).unwrap();
    let mut tags = crate::tags::read(&path).unwrap();
    let label_mbid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    tags.insert("label", "Unidentified Records");
    tags.insert("label", "Named Records");
    tags.insert("musicbrainz_labelid", "");
    tags.insert("musicbrainz_labelid", label_mbid);
    let mut source = ScannedFile {
        path: path.to_str().unwrap().into(),
        size: audio.len() as u64,
        mtime: crate::clock::mtime_seconds(&fs::metadata(&path).unwrap()),
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let sheet = parse(
        "TITLE \"Edition\"\nFILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n",
    )
    .unwrap()
    .unwrap();
    source.tags.data_image =
        Some(metadata(&directory.path().join("disc.cue"), sheet, &source, None).unwrap());
    let catalog = crate::model::build(vec![source], Vec::new(), 0, &[]);
    let labels: Vec<_> = catalog.releases[0]
        .label_ids
        .iter()
        .map(|&id| catalog.label(id).unwrap())
        .map(|label| (label.name.as_str(), label.mbid.as_deref()))
        .collect();

    assert_eq!(
        labels,
        [
            ("Unidentified Records", None),
            ("Named Records", Some(label_mbid))
        ]
    );
}

#[test]
fn cue_inherits_plural_ape_credits_unless_the_sheet_names_the_performer() {
    let directory = crate::store_lock::test_support::Directory::new("cue_performer_credits");
    let path = directory.path().join("programme.ape");
    let audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&path, audio).unwrap();
    let physical = fs::metadata(&path).unwrap();

    for plural in ["albumartists", "artists"] {
        let mut tags = crate::tags::read(&path).unwrap();
        for key in ["albumartists", "albumartist", "artists", "artist"] {
            tags.fields.remove(key);
        }
        tags.insert(plural, "First Artist");
        tags.insert(plural, "Second Artist");
        let source = ScannedFile {
            path: path.to_str().unwrap().into(),
            size: audio.len() as u64,
            mtime: crate::clock::mtime_seconds(&physical),
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        };
        for (album, track, expected_album, expected_track) in [
            (
                "",
                "",
                vec!["First Artist", "Second Artist"],
                vec!["First Artist", "Second Artist"],
            ),
            (
                "",
                "PERFORMER Soloist\n",
                vec!["First Artist", "Second Artist"],
                vec!["Soloist"],
            ),
            ("PERFORMER Quartet\n", "", vec!["Quartet"], vec!["Quartet"]),
        ] {
            let sheet = parse(&format!(
                "{album}TITLE Edition\nFILE programme.ape WAVE\nTRACK 01 AUDIO\n{track}INDEX 01 00:00:00\n"
            ))
            .unwrap()
            .unwrap();
            let mut scanned = source.clone();
            scanned.tags.data_image =
                Some(metadata(&directory.path().join("disc.cue"), sheet, &source, None).unwrap());
            let catalog = crate::model::build(vec![scanned], Vec::new(), 0, &[]);
            let names = |kind, id, role: &str| {
                catalog
                    .credits_on(kind, id)
                    .into_iter()
                    .filter(|(_, actual)| *actual == role)
                    .map(|(artist, _)| artist.name.as_str())
                    .collect::<Vec<_>>()
            };
            use crate::model::EntityKind;
            assert_eq!(
                names(EntityKind::Release, catalog.releases[0].id, "album"),
                expected_album
            );
            assert_eq!(
                names(EntityKind::Track, catalog.tracks[0].id, "main"),
                expected_track
            );
        }
    }
}

#[test]
fn cue_decade_uses_the_original_ape_date_when_the_sheet_has_no_usable_date() {
    let directory = crate::store_lock::test_support::Directory::new("cue_decade");
    let path = directory.path().join("programme.ape");
    let audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&path, audio).unwrap();
    let mut tags = crate::tags::read(&path).unwrap();
    tags.fields.insert("date".into(), vec!["2003".into()]);
    tags.fields
        .insert("originaldate".into(), vec!["1985".into()]);
    let source = ScannedFile {
        path: path.to_str().unwrap().into(),
        size: audio.len() as u64,
        mtime: crate::clock::mtime_seconds(&fs::metadata(&path).unwrap()),
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    for (date, expected_year, expected_bucket) in [
        ("", 1985, "1980"),
        ("REM DATE 2003\n", 2003, "2000"),
        ("REM DATE 1991\n", 1991, "1990"),
        ("REM DATE unknown\n", 1985, "1980"),
    ] {
        let text = format!(
            "{date}TITLE \"Edition\"\nFILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n"
        );
        let sheet = parse(&text).unwrap().unwrap();
        let mut scanned = source.clone();
        scanned.tags.data_image =
            Some(metadata(&directory.path().join("disc.cue"), sheet, &source, None).unwrap());
        let catalog = crate::model::build(vec![scanned], Vec::new(), 0, &[]);
        assert_eq!(catalog.releases[0].year, Some(expected_year), "{date:?}");
        let stats = crate::stats::compute(&catalog);
        assert_eq!(stats.by_decade[0].label, expected_bucket, "{date:?}");
        assert_eq!(stats.by_decade[0].count, 1);
        assert_eq!(stats.year_ratio, 1.0);
    }
}

#[test]
fn temporarily_unreadable_cue_preserves_only_the_unchanged_sources_previous_tracks() {
    let directory = crate::store_lock::test_support::Directory::new("unreadable_cue");
    let path = directory.path().join("programme.ape");
    let sheet = directory.path().join("disc.cue");
    let audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&path, audio).unwrap();
    let source = ScannedFile {
        path: path.to_str().unwrap().into(),
        size: audio.len() as u64,
        mtime: crate::clock::mtime_seconds(&fs::metadata(&path).unwrap()),
        tags: crate::tags::read(&path).unwrap(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let text = "FILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n";
    let cached = metadata(&sheet, parse(text).unwrap().unwrap(), &source, None).unwrap();

    for (error, unchanged, keep) in [
        (io::ErrorKind::PermissionDenied, true, true),
        (io::ErrorKind::Interrupted, true, true),
        (io::ErrorKind::PermissionDenied, false, false),
        (io::ErrorKind::InvalidData, true, false),
    ] {
        let mut files = [source.clone()];
        let mut failures = Vec::new();
        attach_with_reader(
            &mut files,
            std::slice::from_ref(&sheet),
            &mut failures,
            &BTreeMap::new(),
            |_| unchanged.then_some(&cached),
            |_| true,
            |_| Err(io::Error::from(error).into()),
        );
        assert_eq!(files[0].tags.data_image.as_ref(), keep.then_some(&cached));
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, sheet.to_str().unwrap());
    }

    let mut files = [source];
    files[0].tags.data_image = Some(cached.clone());
    attach(
        &mut files,
        &[],
        &mut Vec::new(),
        &BTreeMap::new(),
        false,
        |_| Some(&cached),
        |_| false,
    );
    assert!(files[0].tags.data_image.is_none(), "the CUE was removed");
}

#[test]
fn cue_revalidation_keeps_cached_tracks_if_the_same_source_becomes_unavailable() {
    let directory = crate::store_lock::test_support::Directory::new("cue_audio_unavailable");
    let audio_path = directory.path().join("programme.ape");
    let original_sheet = directory.path().join("disc.cue");
    let audio = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    fs::write(&audio_path, audio).unwrap();
    let inspected = fs::metadata(&audio_path).unwrap();
    let source = ScannedFile {
        path: audio_path.to_str().unwrap().into(),
        size: audio.len() as u64,
        mtime: crate::clock::mtime_seconds(&inspected),
        tags: crate::tags::read(&audio_path).unwrap(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let text = "FILE \"programme.ape\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n";
    let cached = metadata(
        &original_sheet,
        parse(text).unwrap().unwrap(),
        &source,
        None,
    )
    .unwrap();

    for (sheet, previous_matches, keep) in [
        ("disc.cue", true, true),
        ("disc.cue", false, false),
        ("replacement.cue", true, false),
    ] {
        fs::write(&audio_path, audio).unwrap();
        let sheet = directory.path().join(sheet);
        let mut files = [source.clone()];
        let mut failures = Vec::new();
        attach_with_reader(
            &mut files,
            std::slice::from_ref(&sheet),
            &mut failures,
            &BTreeMap::new(),
            |_| previous_matches.then_some(&cached),
            |_| false,
            |_| {
                fs::remove_file(&audio_path).unwrap();
                Ok(parse(text).unwrap())
            },
        );
        assert_eq!(files[0].tags.data_image.as_ref(), keep.then_some(&cached));
        assert_eq!(failures.len(), 1);
        assert_eq!(Path::new(&failures[0].0), sheet);
    }
}
