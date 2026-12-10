use super::*;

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
            |_| Err(io::Error::from(error).into()),
        );
        assert_eq!(files[0].tags.data_image.as_ref(), keep.then_some(&cached));
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, sheet.to_str().unwrap());
    }

    let mut files = [source];
    files[0].tags.data_image = Some(cached.clone());
    attach(&mut files, &[], &mut Vec::new(), &BTreeMap::new(), |_| {
        Some(&cached)
    });
    assert!(files[0].tags.data_image.is_none(), "the CUE was removed");
}
