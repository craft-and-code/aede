use super::*;

#[test]
fn a_changed_sacd_image_refuses_publication_of_original_audio() {
    use std::io::Write;

    let directory = crate::store_lock::test_support::Directory::new("sacd-export-source-changed");
    let source = directory.path().join("source.iso");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
    std::fs::copy(fixture, &source).unwrap();
    let destination = directory.path().join("track.dff");
    std::fs::write(&destination, b"existing derivative").unwrap();
    let selection = Selection {
        area: 0,
        track: 0,
        first_frame: 150,
        frames: 2,
    };
    let temporary = super::super::TemporaryOutput::new(&destination).unwrap();
    let error = export_sacd_with_sync(&source, selection, temporary.path(), |output| {
        output.sync_all()?;
        let mut writer = OpenOptions::new().append(true).open(&source)?;
        writer.write_all(b"changed")?;
        Ok(())
    })
    .unwrap_err();
    assert!(error.contains("source changed"), "{error}");
    drop(temporary);
    assert_eq!(std::fs::read(&destination).unwrap(), b"existing derivative");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
}
